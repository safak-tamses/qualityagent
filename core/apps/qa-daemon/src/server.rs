//! Yerel Core HTTP API (MVP §14): yalnızca 127.0.0.1, her istek Bearer token ile.

use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use qa_domain::{EventEnvelope, SessionId};
use qa_ipc::*;
use qa_orchestrator::{Orchestrator, OrchestratorError, Trigger};
use std::sync::Arc;

#[derive(Clone)]
pub struct AppState {
    pub orch: Arc<Orchestrator>,
    /// Managed Runtime LLM istemcisi (yapılandırılmamışsa `None`).
    pub runtime_llm: Option<Arc<dyn qa_agent_runtime::LlmClient>>,
    pub runs: Arc<std::sync::Mutex<std::collections::HashMap<String, serde_json::Value>>>,
    pub token: Arc<String>,
    pub shutdown: Arc<tokio::sync::Notify>,
}

pub struct ApiFailure(StatusCode, String, &'static str);

impl IntoResponse for ApiFailure {
    fn into_response(self) -> Response {
        (self.0, Json(ApiError { error: self.1, code: Some(self.2.into()) })).into_response()
    }
}

impl From<OrchestratorError> for ApiFailure {
    fn from(e: OrchestratorError) -> Self {
        let (s, c) = match &e {
            OrchestratorError::NotFound(_) => (StatusCode::NOT_FOUND, "not-found"),
            OrchestratorError::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
            OrchestratorError::Promotion(_) => (StatusCode::CONFLICT, "conflict"),
            OrchestratorError::Config(_) | OrchestratorError::Policy(_) => (StatusCode::BAD_REQUEST, "invalid-config"),
            OrchestratorError::Transition(_) => (StatusCode::CONFLICT, "invalid-state"),
            OrchestratorError::Git(_) => (StatusCode::UNPROCESSABLE_ENTITY, "git"),
            _ => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        };
        ApiFailure(s, e.to_string(), c)
    }
}

type ApiResult<T> = Result<Json<T>, ApiFailure>;

async fn auth(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .is_some_and(|t| token_eq(t, &st.token));
    if !ok {
        return ApiFailure(StatusCode::UNAUTHORIZED, "missing or invalid token".into(), "unauthorized").into_response();
    }
    next.run(req).await
}

pub fn router(st: AppState) -> Router {
    let api = Router::new()
        .route("/capabilities", get(capabilities))
        .route("/metrics", get(metrics))
        .route("/sessions", post(create_session).get(list_sessions))
        .route("/sessions/{id}", get(get_session))
        .route("/sessions/{id}/events", post(session_event).get(session_events))
        .route("/sessions/{id}/validate", post(validate))
        .route("/sessions/{id}/promote", post(promote))
        .route("/sessions/{id}/cancel", post(cancel))
        .route("/sessions/{id}/cleanup", post(cleanup))
        .route("/adapter-events", post(adapter_event))
        .route("/runtime/runs", post(start_run))
        .route("/runtime/runs/{id}", get(get_run))
        .route("/ide/open-requests", get(ide_open_requests))
        .route("/ide/sync", post(ide_sync))
        .route("/ide/sync-acks", post(ide_sync_acks))
        .route("/shutdown", post(shutdown))
        .route_layer(middleware::from_fn_with_state(st.clone(), auth));
    Router::new().route(&format!("{API_PREFIX}/health"), get(health)).nest(API_PREFIX, api).with_state(st)
}

async fn health() -> Json<serde_json::Value> {
    Json(serde_json::json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")}))
}

/// SonarQube for IDE'nin henüz tanımadığı, IDE eklentisinin arka planda açması gereken dosyalar
/// (mutlak yollar). Eklenti yalnızca kendi workspace'indeki yolları açar.
async fn ide_open_requests() -> Json<serde_json::Value> {
    let paths: Vec<String> = qa_provider_sonar::IDE_OPEN_REQUESTS.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned().collect();
    Json(serde_json::json!({ "paths": paths }))
}

#[derive(serde::Deserialize)]
struct IdeSyncPoll {
    client: String,
    #[serde(default)]
    roots: Vec<String>,
}

/// IDE eklentisi yoklaması: workspace köklerini bildirir, buffer'ı diskle karşılaştırılması gereken
/// dosyaları (mutlak yol + disk sha256) alır. Bkz. `qa_provider_sonar::buffer_sync`.
async fn ide_sync(Json(p): Json<IdeSyncPoll>) -> Json<serde_json::Value> {
    let requests = qa_provider_sonar::buffer_sync::poll(&p.client, &p.roots);
    Json(serde_json::json!({ "requests": requests }))
}

#[derive(serde::Deserialize)]
struct IdeSyncAcks {
    acks: Vec<qa_provider_sonar::buffer_sync::SyncAck>,
}

async fn ide_sync_acks(Json(a): Json<IdeSyncAcks>) -> Json<serde_json::Value> {
    for x in &a.acks {
        qa_provider_sonar::buffer_sync::ack(x);
    }
    Json(serde_json::json!({ "ok": true }))
}

async fn capabilities(State(st): State<AppState>) -> Json<CapabilitiesResponse> {
    Json(st.orch.capabilities().await)
}

async fn create_session(State(st): State<AppState>, Json(req): Json<CreateSessionRequest>) -> ApiResult<SessionView> {
    let o = st.orch.clone();
    Ok(Json(tokio::task::spawn_blocking(move || o.create_session(&req)).await.map_err(join)??))
}

#[derive(serde::Deserialize)]
struct ListQuery {
    limit: Option<u32>,
}

async fn list_sessions(State(st): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Vec<qa_domain::QualitySession>> {
    Ok(Json(st.orch.list(q.limit.unwrap_or(50))?))
}

#[derive(serde::Deserialize)]
struct MetricsQuery {
    /// Son N gün; verilmezse bütün kayıtlar.
    days: Option<u32>,
}

async fn metrics(State(st): State<AppState>, Query(q): Query<MetricsQuery>) -> ApiResult<qa_domain::Metrics> {
    let since = q.days.map(crate::metrics::since_days);
    Ok(Json(st.orch.store().metrics(since.as_deref()).map_err(OrchestratorError::from)?))
}

async fn get_session(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<SessionView> {
    Ok(Json(st.orch.view(&SessionId::from(id.as_str()))?))
}

async fn session_events(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<Vec<EventEnvelope>> {
    Ok(Json(st.orch.store().events_for(&SessionId::from(id.as_str())).map_err(OrchestratorError::from)?))
}

/// Oturuma doğrudan platform event'i (IDE eklentisi: dirty buffer, kullanıcı düzenlemesi).
async fn session_event(State(st): State<AppState>, Path(id): Path<String>, Json(mut ev): Json<EventEnvelope>) -> ApiResult<EventResponse> {
    let sid = SessionId::from(id.as_str());
    let v = st.orch.view(&sid)?;
    ev.session_id = Some(sid);
    let req = AdapterEventRequest {
        adapter: v.session.agent.adapter.clone(),
        external_session_id: v.session.agent.external_session_id.map(|e| e.0),
        cwd: v.session.candidate_root.clone(),
        event: ev,
        stop_hook_active: false,
    };
    Ok(Json(st.orch.handle_event(req).await?))
}

async fn adapter_event(State(st): State<AppState>, Json(req): Json<AdapterEventRequest>) -> ApiResult<EventResponse> {
    Ok(Json(st.orch.handle_event(req).await?))
}

async fn validate(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<EventResponse> {
    Ok(Json(st.orch.validate(&SessionId::from(id.as_str()), Trigger::Manual).await?))
}

async fn promote(State(st): State<AppState>, Path(id): Path<String>, body: Option<Json<PromoteRequest>>) -> ApiResult<PromoteResponse> {
    let req = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(st.orch.promote(&SessionId::from(id.as_str()), &req).await?))
}

async fn cancel(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<SessionView> {
    Ok(Json(st.orch.cancel(&SessionId::from(id.as_str()))?))
}

async fn cleanup(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<serde_json::Value> {
    st.orch.cleanup(&SessionId::from(id.as_str()))?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// Managed Runtime: oturumu açar, agent döngüsünü arka planda yürütür.
async fn start_run(State(st): State<AppState>, Json(req): Json<qa_agent_runtime::RunRequest>) -> ApiResult<SessionView> {
    let Some(llm) = st.runtime_llm.clone() else {
        return Err(ApiFailure(
            StatusCode::BAD_REQUEST,
            "managed runtime is not configured (--runtime-llm / llmGateway.upstream)".into(),
            "not-configured",
        ));
    };
    let o = st.orch.clone();
    let r2 = req.clone();
    let session = tokio::task::spawn_blocking(move || qa_agent_runtime::start(&o, &r2))
        .await
        .map_err(join)?
        .map_err(|e| ApiFailure(StatusCode::UNPROCESSABLE_ENTITY, e.to_string(), "runtime"))?;
    let sid = session.id.clone();
    let id = sid.to_string();
    st.runs.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), serde_json::json!({"running": true}));
    let (orch, runs) = (st.orch.clone(), st.runs.clone());
    tokio::spawn(async move {
        let res = qa_agent_runtime::drive(&orch, llm.as_ref(), session, &req).await;
        let v = match res {
            Ok(r) => serde_json::json!({"running": false, "report": r}),
            Err(e) => serde_json::json!({"running": false, "error": e.to_string()}),
        };
        runs.lock().unwrap_or_else(|p| p.into_inner()).insert(id, v);
    });
    Ok(Json(st.orch.view(&sid)?))
}

async fn get_run(State(st): State<AppState>, Path(id): Path<String>) -> ApiResult<serde_json::Value> {
    st.runs
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&id)
        .cloned()
        .map(Json)
        .ok_or_else(|| ApiFailure(StatusCode::NOT_FOUND, format!("no run {id}"), "not-found"))
}

async fn shutdown(State(st): State<AppState>) -> Json<serde_json::Value> {
    st.shutdown.notify_waiters();
    Json(serde_json::json!({"ok": true}))
}

fn join(e: tokio::task::JoinError) -> ApiFailure {
    ApiFailure(StatusCode::INTERNAL_SERVER_ERROR, e.to_string(), "internal")
}

/// Gateway'in Core'a in-process erişimi.
pub struct OrchestratorGate(pub Arc<Orchestrator>);

#[async_trait::async_trait]
impl qa_llm_gateway::GateClient for OrchestratorGate {
    async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String> {
        self.0.handle_event(req).await.map_err(|e| e.to_string())
    }
}
