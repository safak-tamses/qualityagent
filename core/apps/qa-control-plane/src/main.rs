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

mod db;
mod oidc;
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
use std::sync::Arc;
use store::{Principal, Rollout, Store};

const CONSOLE: &str = include_str!("console.html");

#[derive(Parser)]
#[command(name = "qualityagent-control-plane", version, about = "QualityAgent control plane")]
struct Cli {
    /// SQLite dosyası ya da PostgreSQL bağlantı adresi (`postgres://user@host/db`).
    #[arg(long, env = "QUALITYAGENT_CP_DB", default_value = "qualityagent-cp.db", global = true)]
    db: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// HTTP sunucusu (TLS'i önündeki ters vekil sonlandırır).
    Serve {
        #[arg(long, env = "QUALITYAGENT_CP_LISTEN", default_value = "127.0.0.1:8787")]
        listen: String,
        /// Oturum, karar ve olay kayıtlarının saklanma süresi (gün); günde bir uygulanır. 0 = süresiz.
        #[arg(long, env = "QUALITYAGENT_CP_RETENTION_DAYS", default_value_t = 0)]
        retention_days: u32,
    },
    /// Saklama süresi dolan oturum, karar ve olay kayıtlarını bir kez siler (bütün kiracılar).
    Prune {
        #[arg(long)]
        days: u32,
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

/// Depo çağrıları bloklayıcıdır (SQLite, eşzamanlı PostgreSQL istemcisi): ayrı iş parçacığında.
async fn blocking<T: Send + 'static>(st: &AppState, f: impl FnOnce(&Store) -> Result<T> + Send + 'static) -> ApiResult<T> {
    let st = st.clone();
    tokio::task::spawn_blocking(move || f(&st))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(ApiError::from)
}

fn admin(p: &Principal) -> ApiResult<()> {
    if p.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "this needs an admin token".into())) }
}

async fn auth(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let token =
        req.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Bearer ")).map(str::to_owned);
    let found = match token {
        Some(t) if oidc::looks_like_jwt(&t) => Some(blocking(&st, move |s| s.authenticate_sso(&t)).await),
        Some(t) => Some(blocking(&st, move |s| s.authenticate(&t)).await),
        None => None,
    };
    match found {
        Some(Ok(Some(p))) => {
            req.extensions_mut().insert(p);
            next.run(req).await
        }
        Some(Err(e)) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.1).into_response(),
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
        .route("/sso", get(sso_get).put(sso_put).delete(sso_delete))
        .layer(axum::middleware::from_fn_with_state(st.clone(), auth))
        .layer(DefaultBodyLimit::max(32 << 20));
    Router::new()
        .route("/", get(|| async { Html(CONSOLE) }))
        .route("/v1/sso/login", get(sso_login))
        .route("/v1/health", get(|| async { Json(json!({"status": "ok", "version": env!("CARGO_PKG_VERSION")})) }))
        .nest("/v1", api)
        .with_state(st)
}

async fn me(Extension(p): Extension<Principal>) -> Json<Value> {
    Json(json!({"tenant": p.tenant, "team": p.team, "admin": p.is_admin()}))
}

async fn ingest(State(st): State<AppState>, Extension(p): Extension<Principal>, Json(doc): Json<Value>) -> ApiResult<Json<Value>> {
    let (s, d) = blocking(&st, move |x| x.ingest(&p, &doc)).await?;
    Ok(Json(json!({"sessions": s, "decisions": d})))
}

#[derive(Deserialize)]
struct PolicyQuery {
    #[serde(default)]
    repo: String,
}

async fn policy(State(st): State<AppState>, Extension(p): Extension<Principal>, Query(q): Query<PolicyQuery>) -> ApiResult<Response> {
    let Some((v, text)) = blocking(&st, move |x| x.effective_policy(&p, &q.repo)).await? else {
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
    let since = qa_domain::Timestamp::from_datetime(time::OffsetDateTime::now_utc() - time::Duration::days(q.days.clamp(1, 3650))).0;
    Ok(Json(blocking(&st, move |x| x.dashboard(&p, &since)).await?))
}

async fn teams(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(blocking(&st, move |x| x.teams(&p.tenant)).await?)))
}

async fn team_token(
    State(st): State<AppState>,
    Extension(p): Extension<Principal>,
    UrlPath(team): UrlPath<String>,
) -> ApiResult<Json<Value>> {
    admin(&p)?;
    let t = team.clone();
    let token = blocking(&st, move |x| x.team_token(&p, &t)).await?;
    Ok(Json(json!({"team": team, "token": token})))
}

async fn revoke(State(st): State<AppState>, Extension(p): Extension<Principal>, UrlPath(team): UrlPath<String>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!({"revoked": blocking(&st, move |x| x.revoke_team_tokens(&p, &team)).await?})))
}

async fn policies(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(blocking(&st, move |x| x.policy_versions(&p.tenant)).await?)))
}

async fn put_policy(State(st): State<AppState>, Extension(p): Extension<Principal>, body: String) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!({"version": blocking(&st, move |x| x.put_policy(&p, &body)).await?})))
}

async fn rollout(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Rollout>> {
    admin(&p)?;
    Ok(Json(blocking(&st, move |x| x.rollout(&p.tenant)).await?))
}

async fn set_rollout(State(st): State<AppState>, Extension(p): Extension<Principal>, Json(r): Json<Rollout>) -> ApiResult<Json<Rollout>> {
    admin(&p)?;
    let r2 = r.clone();
    blocking(&st, move |x| x.set_rollout(&p, &r2)).await?;
    Ok(Json(r))
}

async fn agents(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<BTreeMap<String, Option<String>>>> {
    Ok(Json(blocking(&st, move |x| x.agents(&p.tenant)).await?))
}

async fn set_agents(
    State(st): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(a): Json<BTreeMap<String, Option<String>>>,
) -> ApiResult<Json<Value>> {
    admin(&p)?;
    let n = a.len();
    blocking(&st, move |x| x.set_agents(&p, &a)).await?;
    Ok(Json(json!({"agents": n})))
}

async fn sso_get(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(blocking(&st, move |x| x.sso(&p.tenant)).await?)))
}

async fn sso_put(
    State(st): State<AppState>,
    Extension(p): Extension<Principal>,
    Json(cfg): Json<oidc::SsoConfig>,
) -> ApiResult<Json<Value>> {
    admin(&p)?;
    cfg.validate().map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    let out = json!(cfg);
    blocking(&st, move |x| x.set_sso(&p, Some(&cfg))).await?;
    Ok(Json(out))
}

async fn sso_delete(State(st): State<AppState>, Extension(p): Extension<Principal>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    blocking(&st, move |x| x.set_sso(&p, None)).await?;
    Ok(Json(json!({"removed": true})))
}

#[derive(Deserialize)]
struct SsoLoginQuery {
    tenant: String,
}

/// Herkese açık: konsolun SSO girişi için issuer ve client id (secret içermez).
async fn sso_login(State(st): State<AppState>, Query(q): Query<SsoLoginQuery>) -> ApiResult<Json<Value>> {
    match blocking(&st, move |x| x.sso_login_info(&q.tenant)).await? {
        Some(v) => Ok(Json(v)),
        None => Err(ApiError(StatusCode::NOT_FOUND, "no SSO for this tenant".into())),
    }
}

#[derive(Deserialize)]
struct AuditQuery {
    /// SIEM toplayıcıları için: bu sıra numarasından sonraki kayıtlar, eskiden yeniye (en çok 1000).
    since: Option<i64>,
}

async fn audit(State(st): State<AppState>, Extension(p): Extension<Principal>, Query(q): Query<AuditQuery>) -> ApiResult<Json<Value>> {
    admin(&p)?;
    Ok(Json(json!(
        blocking(&st, move |x| match q.since {
            Some(seq) => x.audit_since(&p.tenant, seq, 1000),
            None => x.audit_log(&p.tenant, 200),
        })
        .await?
    )))
}

fn cutoff(days: u32) -> String {
    qa_domain::Timestamp::from_datetime(time::OffsetDateTime::now_utc() - time::Duration::days(i64::from(days))).0
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cli = Cli::parse();
    // PostgreSQL istemcisi eşzamanlıdır: depo async bağlam dışında açılır.
    let st = Arc::new(Store::open(&cli.db)?);
    let shown = if cli.db.starts_with("postgres") { "PostgreSQL".to_owned() } else { cli.db.clone() };
    match cli.cmd {
        Cmd::Serve { listen, retention_days } => {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(async move {
                if retention_days > 0 {
                    let st = st.clone();
                    tokio::spawn(async move {
                        loop {
                            let st = st.clone();
                            match tokio::task::spawn_blocking(move || st.prune(&cutoff(retention_days), None)).await {
                                Ok(Ok(n)) if n > 0 => tracing::info!(rows = n, days = retention_days, "retention: old records removed"),
                                Ok(Err(e)) => tracing::warn!(error = %e, "retention could not be applied"),
                                _ => {}
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(24 * 3600)).await;
                        }
                    });
                }
                let l = tokio::net::TcpListener::bind(&listen).await?;
                tracing::info!("control plane listening on http://{listen} (database {shown}, {})", st.backend());
                axum::serve(l, app(st))
                    .with_graceful_shutdown(async {
                        tokio::signal::ctrl_c().await.ok();
                    })
                    .await?;
                anyhow::Ok(())
            })?;
        }
        Cmd::Prune { days } => {
            anyhow::ensure!(days > 0, "--days must be at least 1");
            println!("removed {} row(s) older than {days} days", st.prune(&cutoff(days), None)?);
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
