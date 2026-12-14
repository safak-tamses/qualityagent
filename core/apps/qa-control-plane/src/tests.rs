use super::*;
use axum::body::Body;
use http_body_util::BodyExt;
use tower::ServiceExt;

async fn call(app: &Router, method: &str, path: &str, token: Option<&str>, body: Option<String>) -> (StatusCode, HeaderMap, String) {
    let mut b = axum::http::Request::builder().method(method).uri(path);
    if let Some(t) = token {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(s) => b
            .header("content-type", if s.starts_with('{') || s.starts_with('[') { "application/json" } else { "text/plain" })
            .body(Body::from(s)),
        None => b.body(Body::empty()),
    }
    .unwrap();
    let r = app.clone().oneshot(req).await.unwrap();
    let (parts, body) = r.into_parts();
    (parts.status, parts.headers, String::from_utf8(body.collect().await.unwrap().to_bytes().to_vec()).unwrap())
}

fn evidence(sessions: Value) -> String {
    let mut doc = json!({"format": "qualityagent-evidence/v1", "sessions": sessions, "repository": {"path": "/home/dev/shop"},
        "productionIncidents": [
            {"id": "sentry:1", "title": "TypeError", "path": "src/pay.js", "occurredAt": store::now(),
             "attribution": {"sessionId": "qs_2", "agent": "cursor"}},
            {"id": "sentry:2", "title": "Timeout", "path": "src/db.js", "occurredAt": store::now(), "attribution": null}]});
    let digest = store::sha256(&store::canonical(&doc));
    doc["integrity"] = json!({"algorithm": "sha256", "digest": digest});
    doc.to_string()
}

const POLICY_V1: &str = "name: acme\nversion: '1'\npolicy:\n  maxRepairLoops: 3\nlocked: [maxRepairLoops]\n";
const POLICY_V2: &str = "name: acme\nversion: '2'\npolicy:\n  maxRepairLoops: 5\n";

#[tokio::test]
async fn api_scenario_on_sqlite() {
    scenario(Arc::new(Store::in_memory().unwrap())).await;
}

/// `QUALITYAGENT_CP_TEST_POSTGRES=postgres://…` verilirse aynı senaryo PostgreSQL'de çalışır.
#[tokio::test(flavor = "multi_thread")]
async fn api_scenario_on_postgres() {
    let Ok(url) = std::env::var("QUALITYAGENT_CP_TEST_POSTGRES") else {
        eprintln!("skipped: QUALITYAGENT_CP_TEST_POSTGRES is not set");
        return;
    };
    let st = tokio::task::spawn_blocking(move || Store::open(&url)).await.unwrap().unwrap();
    assert_eq!(st.backend(), "postgres");
    scenario(Arc::new(st)).await;
}

async fn scenario(st: Arc<Store>) {
    let suffix = hex::encode(rand::random::<[u8; 4]>());
    let st2 = st.clone();
    let ((tenant, admin_token), (_, other_admin)) = tokio::task::spawn_blocking(move || {
        (st2.create_tenant(&format!("acme-{suffix}")).unwrap(), st2.create_tenant(&format!("globex-{suffix}")).unwrap())
    })
    .await
    .unwrap();
    let app = app(st.clone());

    assert_eq!(call(&app, "GET", "/v1/me", None, None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(call(&app, "GET", "/v1/me", Some("qacp_wrong"), None).await.0, StatusCode::UNAUTHORIZED);
    let (s, _, b) = call(&app, "GET", "/", None, None).await;
    assert!(s.is_success() && b.contains("QualityAgent control plane"));

    // Takım token'ı yalnızca yönetici verir.
    let (s, _, b) = call(&app, "POST", "/v1/teams/payments/tokens", Some(&admin_token), None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let team_token = serde_json::from_str::<Value>(&b).unwrap()["token"].as_str().unwrap().to_owned();
    assert_eq!(call(&app, "POST", "/v1/teams/x/tokens", Some(&team_token), None).await.0, StatusCode::FORBIDDEN);

    // Kanıt: özeti tutmayan belge reddedilir; yönetici token'ı kanıt gönderemez.
    let ev = evidence(json!([
        {"id": "qs_1", "adapter": "claude-code", "repoRoot": "/home/dev/shop", "state": "PROMOTED", "repairRounds": 1,
         "createdAt": store::now(), "updatedAt": store::now(),
         "decisions": [
            {"id": "gd_1", "outcome": "FAIL", "evaluatedAt": store::now(), "blockingFindings": [{"rule": "javascript:S1523"}]},
            {"id": "gd_2", "outcome": "PASS", "evaluatedAt": store::now(), "blockingFindings": []}]},
        {"id": "qs_2", "adapter": "cursor", "repoRoot": "/home/dev/shop", "state": "PROMOTED", "repairRounds": 0,
         "createdAt": store::now(), "updatedAt": store::now(),
         "decisions": [{"id": "gd_3", "outcome": "PASS", "evaluatedAt": store::now(), "blockingFindings": []}]}
    ]));
    assert_eq!(call(&app, "POST", "/v1/evidence", Some(&admin_token), Some(ev.clone())).await.0, StatusCode::BAD_REQUEST);
    let tampered = ev.replace("\"FAIL\"", "\"PASS\"");
    let (s, _, b) = call(&app, "POST", "/v1/evidence", Some(&team_token), Some(tampered)).await;
    assert!(s == StatusCode::BAD_REQUEST && b.contains("digest"), "{b}");
    let (s, _, b) = call(&app, "POST", "/v1/evidence", Some(&team_token), Some(ev.clone())).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    // Aynı belge tekrar gönderilirse sayılar ikiye katlanmaz.
    call(&app, "POST", "/v1/evidence", Some(&team_token), Some(ev)).await;

    let (_, _, b) = call(&app, "GET", "/v1/dashboard?days=7", Some(&admin_token), None).await;
    let d: Value = serde_json::from_str(&b).unwrap();
    let t = &d["teams"][0];
    assert_eq!(
        (t["team"].as_str(), t["sessions"].as_i64(), t["promoted"].as_i64(), t["caughtSessions"].as_i64()),
        (Some("payments"), Some(2), Some(2), Some(1))
    );
    assert_eq!(t["autoFixRate"], 1.0);
    // Production'a kaçan hata: oturuma bağlanan olay; bağlanmayan yalnızca olay sayısına girer.
    assert_eq!((t["productionIncidents"].as_i64(), t["escapedDefects"].as_i64()), (Some(2), Some(1)));
    assert_eq!(t["escapeRate"], 0.5);
    assert_eq!(t["escapedByAgent"], json!({"cursor": 1}));
    assert_eq!(t["topRules"][0]["rule"], "javascript:S1523");
    // Başka kiracının yöneticisi bu verileri görmez.
    let (_, _, b) = call(&app, "GET", "/v1/dashboard", Some(&other_admin), None).await;
    assert_eq!(serde_json::from_str::<Value>(&b).unwrap()["teams"], json!([]));

    // Policy: geçersiz YAML reddedilir; sürümler ve rollout.
    assert_eq!(call(&app, "POST", "/v1/policies", Some(&admin_token), Some("name: [".into())).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(call(&app, "GET", "/v1/policy?repo=shop", Some(&team_token), None).await.0, StatusCode::NOT_FOUND);
    call(&app, "POST", "/v1/policies", Some(&admin_token), Some(POLICY_V1.into())).await;
    call(&app, "POST", "/v1/policies", Some(&admin_token), Some(POLICY_V2.into())).await;
    let (s, _, b) = call(
        &app,
        "PUT",
        "/v1/rollout",
        Some(&admin_token),
        Some(json!({"stable": 9, "canary": null, "percent": 0, "teams": []}).to_string()),
    )
    .await;
    assert!(s == StatusCode::BAD_REQUEST && b.contains("does not exist"), "{b}");
    call(
        &app,
        "PUT",
        "/v1/rollout",
        Some(&admin_token),
        Some(json!({"stable": 1, "canary": 2, "percent": 0, "teams": ["payments"]}).to_string()),
    )
    .await;
    let (s, h, b) = call(&app, "GET", "/v1/policy?repo=shop", Some(&team_token), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(h["x-policy-version"], "2", "canary team gets the canary version");
    assert_eq!(h["x-policy-sha256"].to_str().unwrap(), store::sha256(&b));
    call(&app, "PUT", "/v1/rollout", Some(&admin_token), Some(json!({"stable": 1, "canary": 2, "percent": 0, "teams": []}).to_string()))
        .await;
    assert_eq!(call(&app, "GET", "/v1/policy?repo=shop", Some(&team_token), None).await.1["x-policy-version"], "1");
    call(&app, "PUT", "/v1/rollout", Some(&admin_token), Some(json!({"stable": 1, "canary": 2, "percent": 100, "teams": []}).to_string()))
        .await;
    assert_eq!(call(&app, "GET", "/v1/policy?repo=shop", Some(&team_token), None).await.1["x-policy-version"], "2");

    // Agent kaydı servis edilen policy'ye kilitli allowedAgents olarak girer ve geçerli bir kurum policy'sidir.
    call(&app, "PUT", "/v1/agents", Some(&admin_token), Some(json!({"claude-code": "approved 2026-12", "copilot-*": null}).to_string()))
        .await;
    let (_, _, b) = call(&app, "GET", "/v1/policy?repo=shop", Some(&team_token), None).await;
    let org = qa_policy::org::parse(&b, std::path::Path::new("cp")).unwrap();
    assert_eq!(org.file.policy.allowed_agents, Some(vec!["claude-code".to_string(), "copilot-*".to_string()]));
    assert!(org.file.locked.contains("allowedAgents"));

    // Token iptali ve yönetici işlemlerinin audit kaydı.
    call(&app, "DELETE", "/v1/teams/payments/tokens", Some(&admin_token), None).await;
    assert_eq!(call(&app, "GET", "/v1/me", Some(&team_token), None).await.0, StatusCode::UNAUTHORIZED);
    let (_, _, b) = call(&app, "GET", "/v1/audit", Some(&admin_token), None).await;
    let actions: Vec<String> =
        serde_json::from_str::<Vec<Value>>(&b).unwrap().iter().map(|a| a["action"].as_str().unwrap().to_owned()).collect();
    for a in [
        "tenant.created",
        "team-token.created",
        "evidence.ingested",
        "policy.version-created",
        "policy.rollout-changed",
        "agents.changed",
        "team-tokens.revoked",
    ] {
        assert!(actions.iter().any(|x| x == a), "{a} missing from {actions:?}");
    }
    // SIEM: kaldığı yerden, eskiden yeniye.
    let all: Vec<Value> = serde_json::from_str(&b).unwrap();
    let first = all.last().unwrap()["seq"].as_i64().unwrap();
    let (_, _, b) = call(&app, "GET", &format!("/v1/audit?since={first}"), Some(&admin_token), None).await;
    let tail: Vec<Value> = serde_json::from_str(&b).unwrap();
    assert_eq!(tail.len(), all.len() - 1);
    assert!(tail.windows(2).all(|w| w[0]["seq"].as_i64() < w[1]["seq"].as_i64()));
    assert_eq!(tail[0]["action"], "team-token.created");
    assert!(!tenant.is_empty());

    // Saklama süresi: kesim zamanından eski kayıtlar silinir, yalnızca verilen kiracınınkiler.
    let (st2, t2) = (st.clone(), tenant.clone());
    assert_eq!(tokio::task::spawn_blocking(move || st2.prune("2000-01-01T00:00:00Z", Some(&t2))).await.unwrap().unwrap(), 0);
    let (st2, t2) = (st.clone(), tenant.clone());
    let removed = tokio::task::spawn_blocking(move || st2.prune("9999-01-01T00:00:00Z", Some(&t2))).await.unwrap().unwrap();
    assert!(removed >= 6, "2 sessions, their decisions and 2 incidents: {removed}");
    let (_, _, b) = call(&app, "GET", "/v1/dashboard", Some(&admin_token), None).await;
    let d: Value = serde_json::from_str(&b).unwrap();
    assert!(d["teams"].as_array().unwrap().iter().all(|t| t["sessions"].as_i64().unwrap_or(0) == 0), "{d}");
}

#[test]
fn rollout_buckets_are_stable_and_proportional() {
    let r = Rollout { stable: Some(1), canary: Some(2), percent: 30, teams: vec![] };
    let canary = (0..1000).filter(|i| r.version_for("t", "team", &format!("repo-{i}")) == Some(2)).count();
    assert!((230..370).contains(&canary), "{canary}");
    assert_eq!(r.version_for("t", "team", "repo-7"), r.version_for("t", "team", "repo-7"));
    assert_eq!(Rollout { stable: Some(3), canary: None, percent: 100, teams: vec![] }.version_for("t", "x", "y"), Some(3));
    assert_eq!(Rollout::default().version_for("t", "x", "y"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn sso_admins_sign_in_with_id_tokens() {
    use crate::oidc::tests::{ISSUER, Idp, cfg};
    let idp = Idp::new();
    let mut st = Store::in_memory().unwrap();
    st.oidc = crate::oidc::Verifier::new(idp.fetcher());
    let st = Arc::new(st);
    let (_, admin_token) = st.create_tenant("acme").unwrap();
    let team_token = {
        let p = st.authenticate(&admin_token).unwrap().unwrap();
        st.team_token(&p, "payments").unwrap()
    };
    let app = app(st.clone());
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let id_token = |email: &str| {
        idp.token(json!({"iss": ISSUER, "aud": "qacp", "exp": now + 600, "sub": "u", "email": email, "email_verified": true}))
    };

    // SSO yokken ID token kabul edilmez.
    let (s, _, _) = call(&app, "GET", "/v1/me", Some(&id_token("ada@acme.com")), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, _) = call(&app, "PUT", "/v1/sso", Some(&team_token), Some(serde_json::to_string(&cfg()).unwrap())).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "team tokens cannot configure SSO");
    let (s, _, b) = call(&app, "PUT", "/v1/sso", Some(&admin_token), Some(serde_json::to_string(&cfg()).unwrap())).await;
    assert_eq!(s, StatusCode::OK, "{b}");

    let (s, _, b) = call(&app, "GET", "/v1/me", Some(&id_token("ada@acme.com")), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(serde_json::from_str::<Value>(&b).unwrap()["admin"], true);
    let (s, _, _) = call(&app, "GET", "/v1/me", Some(&id_token("eve@evil.com")), None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "not an admin by the binding");

    // SSO yöneticisinin işlemleri audit'e kimliğiyle yazılır.
    call(&app, "POST", "/v1/teams/web/tokens", Some(&id_token("ada@acme.com")), None).await;
    let (_, _, b) = call(&app, "GET", "/v1/audit", Some(&admin_token), None).await;
    let log: Vec<Value> = serde_json::from_str(&b).unwrap();
    assert_eq!(log[0]["actor"], "sso:ada@acme.com");
    assert_eq!(log[0]["action"], "team-token.created");

    let (s, _, b) = call(&app, "GET", "/v1/sso/login?tenant=acme", None, None).await;
    assert_eq!(s, StatusCode::OK);
    let v: Value = serde_json::from_str(&b).unwrap();
    assert_eq!((v["clientId"].as_str(), v["authorizationEndpoint"].as_str()), (Some("qacp"), Some("https://idp.example/authorize")));
}
