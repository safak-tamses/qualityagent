//! `qualityagent-control-plane`: çok takımlı ve çok depolu QualityAgent yönetimi (platform Faz 7).
//!
//! - Kiracı (kurum) başına yönetici token'ı, takım başına takım token'ları (yalnızca SHA-256 saklanır).
//! - Takımlar `qualityagent cp push` ile kanıt belgelerini gönderir; dashboard trendleri bunlardan
//!   hesaplanır (yakalama ve otomatik düzeltme oranı, düzeltme turu, en sık kurallar, haftalık kararlar).
//! - Policy sürümleri ve kademeli rollout (canary takımlar, depo yüzdesi); daemon
//!   `qualityagent cp pull-policy` ile kendi sürümünü alır.
//! - Özel agent kaydı: onaylı adapter listesi, servis edilen policy'ye kilitli `allowedAgents`
//!   olarak eklenir.
//! - Yönetici işlemleri control plane'in kendi audit kaydına yazılır.

mod store;

use anyhow::Result;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use store::{Principal, Rollout, Store};

const CONSOLE: &str = include_str!("console.html");

#[derive(Parser)]
#[command(name = "qualityagent-control-plane", version, about = "QualityAgent control plane")]
struct Cli {
    /// SQLite veritabanı.
    #[arg(long, env = "QUALITYAGENT_CP_DB", default_value = "qualityagent-cp.db", global = true)]
    db: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// HTTP sunucusu (TLS'i önündeki ters vekil sonlandırır).
    Serve {
        #[arg(long, env = "QUALITYAGENT_CP_LISTEN", default_value = "127.0.0.1:8787")]
        listen: String,
    },
    /// Kiracı oluşturur ve yönetici token'ını yazar (bir kez gösterilir).
    CreateTenant { name: String },
    /// Var olan kiracı için yeni yönetici token'ı.
    AdminToken { tenant: String },
}

type AppState = Arc<Store>;

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        ApiError(StatusCode::BAD_REQUEST, e.to_string())
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn admin(p: &Principal) -> ApiResult<()> {
    if p.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "this needs an admin token".into())) }
}

async fn auth(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let token =
        req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::to_owned);
    match token.map(|t| st.authenticate(&t)) {
        Some(Ok(Some(p))) => {
            req.extensions_mut().insert(p);
            next.run(req).await
        }
        Some(Err(e)) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
        _ => ApiError(StatusCode::UNAUTHORIZED, "missing or invalid bearer token".into()).into_response(),
    }
}

pub fn app(st: AppState) -> Router {
    let api = Router::new()
        .route("/me", get(me))
        .route("/evidence", post(ingest))
        .route("/policy", get(policy))
        .route("/dashboard", get(dashboard))
        .route("/teams", get(teams))
        .route("/teams/{team}/tokens", post(team_token).delete(revoke))
        .route("/policies", get(policies).post(put_policy))
        .route("/rollout", get(rollout).put(set_rollout))
        .route("/agents", get(agents).put(set_agents))
        .route("/audit", get(audit))
        .layer(axum::middleware::from_fn_with_state(st.clone(), auth))
        .layer(DefaultBodyLimit::max(32 << 20));
    Router::new()
        .route("/", get(|| async { Html(CONSOLE) }))
        .route("/v1/health", get(|| async { Json(json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")})) }))
        .nest("/v1", api)
        .with_state(st)
}

async fn me(Extension(p): Extension<Principal>) -> Json<Value> {
    Json(json!({"tenant": p.tenant, "team": p.team, "admin": p.is_admin()}))
}

async fn ingest(State(st): State<AppState>, Extension(p): Extension<Principal>, Json(doc): Json<Value>) -> ApiResult<Json<Value>> {
    let (s, d) = st.ingest(&p, &doc)?;
    Ok(Json(json!({"sessions": s, "decisions": d})))
}

#[derive(Deserialize)]
struct PolicyQuery {
    #[serde(default)]
    repo: String,
}

async fn policy(State(st): State<AppState>, Extension(p): Extension<Principal>, Query(q): Query<PolicyQuery>) -> ApiResult<Response> {
    let Some((v, text)) = st.effective_policy(&p, &q.repo)? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "no policy has been rolled out".into()));
    };
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/yaml"));
    h.insert("x-policy-version", HeaderValue::from(v));
    if let Ok(d) = HeaderValue::from_str(&store::sha256(&text)) {
        h.insert("x-policy-sha256", d);
    }
    Ok((h, text).into_response())
}

#[derive(Deserialize)]
struct DashQuery {
    #[serde(default = "thirty")]
    days: i64,
}

fn thirty() -> i64 {
    30
}

async fn dashboard(State(st): State<AppState>, Extension(p): Extension<Principal>, Query(q): Query<DashQuery>) -> ApiResult<Json<Value>> {
    let since = (time::OffsetDateTime::now_utc() - time::Duration::days(q.days.clamp(1, 3650)))
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(st.dashboard(&p, &since)?))
}

async fn teams(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(st.teams(&p.tenant)?)))
}

async fn team_token(
    State(st): State<AppState>,
    Extension(p): Extension<Principal>,
    UrlPath(team): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!({"team": team, "token": st.team_token(&p, &team)?})))
}

async fn revoke(State(st): State<AppState>, Extension(p): Extension<Principal>, UrlPath(team): UrlPath<String>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!({"revoked": st.revoke_team_tokens(&p, &team)?})))
}

async fn policies(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(st.policy_versions(&p.tenant)?)))
}

async fn put_policy(State(st): State<AppState>, Extension(p): Extension<Principal>, body: String) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!({"version": st.put_policy(&p, &body)?})))
}

async fn rollout(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Rollout>> {
    admin(&p)?;
    Ok(Json(st.rollout(&p.tenant)?))
}

async fn set_rollout(State(st): State<AppState>, Extension(p): Extension<Principal>, Json(r): Json<Rollout>) -> ApiResult<Json<Rollout>> {
    admin(&p)?;
    st.set_rollout(&p, &r)?;
    Ok(Json(r))
}

async fn agents(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<BTreeMap<String, Option<String>>>> {
    Ok(Json(st.agents(&p.tenant)?))
}

async fn set_agents(
    State(st): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(a): Json<BTreeMap<String, Option<String>>>,
) -> ApiResult<Json<Value>> {
    admin(&p)?;
    st.set_agents(&p, &a)?;
    Ok(Json(json!({"agents": a.len()})))
}

async fn audit(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(st.audit_log(&p.tenant, 200)?)))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    let st = Arc::new(Store::open(&cli.db)?);
    match cli.cmd {
        Cmd::Serve { listen } => {
            let l = tokio::net::TcpListener::bind(&listen).await?;
            tracing::info!("control plane listening on http://{listen} (database {})", cli.db.display());
            axum::serve(l, app(st))
                .with_graceful_shutdown(async {
                    tokio::signal::ctrl_c().await.ok();
                })
                .await?;
        }
        Cmd::CreateTenant { name } => {
            let (id, token) = st.create_tenant(&name)?;
            println!("tenant {name} ({id})\nadmin token (shown once): {token}");
        }
        Cmd::AdminToken { tenant } => {
            let id = st.tenant_by_name(&tenant)?.ok_or_else(|| anyhow::anyhow!("no tenant named {tenant}"))?;
            println!("admin token (shown once): {}", st.admin_token(&id)?);
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
