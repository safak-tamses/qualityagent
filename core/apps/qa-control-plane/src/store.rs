//! Control plane deposu (SQLite ya da PostgreSQL, bkz. `db`). Her satır bir kiracıya
//! (`tenant_id`) aittir; bütün sorgular kiracıyla sınırlanır.

use crate::db::{Db, P};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

/// Sabit genişlikli UTC zaman (metin olarak sıralanır, bkz. `qa_domain::Timestamp`).
pub fn now() -> String {
    qa_domain::Timestamp::now().0
}

pub fn sha256(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

/// Kimliği doğrulanmış istemci.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Principal {
    pub tenant: String,
    /// Takım token'ı ise takım; yönetici token'ında `None`.
    pub team: Option<String>,
    /// SSO ile giren yöneticinin kimliği (e-posta); token ile girişte `None`.
    pub user: Option<String>,
}

impl Principal {
    pub fn is_admin(&self) -> bool {
        self.team.is_none()
    }
    pub fn actor(&self) -> String {
        match (&self.user, &self.team) {
            (Some(u), _) => format!("sso:{u}"),
            (None, Some(t)) => format!("team:{t}"),
            (None, None) => "admin".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Rollout {
    pub stable: Option<i64>,
    pub canary: Option<i64>,
    /// Depoların yüzde kaçı canary sürümünü alır (depo adına göre kararlı kova).
    pub percent: u8,
    /// Bu takımlar her zaman canary sürümünü alır.
    pub teams: Vec<String>,
}

impl Rollout {
    /// Bir takım ve depo için sürüm.
    pub fn version_for(&self, tenant: &str, team: &str, repo: &str) -> Option<i64> {
        let Some(canary) = self.canary else { return self.stable };
        let digest = Sha256::digest(format!("{tenant}\n{repo}").as_bytes());
        let bucket = u16::from_be_bytes([digest[0], digest[1]]) % 100;
        if self.teams.iter().any(|t| t == team) || bucket < u16::from(self.percent) { Some(canary) } else { self.stable.or(Some(canary)) }
    }
}

pub struct Store {
    db: Db,
    pub oidc: crate::oidc::Verifier,
}

impl Store {
    /// `postgres://…` bağlantı adresi ya da SQLite dosya yolu.
    pub fn open(target: &str) -> Result<Self> {
        Ok(Self { db: Db::open(target)?, oidc: Default::default() })
    }

    pub fn in_memory() -> Result<Self> {
        Ok(Self { db: Db::sqlite_in_memory()?, oidc: Default::default() })
    }

    pub fn backend(&self) -> &'static str {
        self.db.kind()
    }

    pub fn audit(&self, tenant: &str, actor: &str, action: &str, detail: &Value) -> Result<()> {
        self.db.exec(
            "INSERT INTO audit (tenant_id, actor, action, detail, at) VALUES (?1, ?2, ?3, ?4, ?5)",
            &[tenant.into(), actor.into(), action.into(), detail.to_string().into(), now().into()],
        )?;
        Ok(())
    }

    pub fn audit_log(&self, tenant: &str, limit: i64) -> Result<Vec<Value>> {
        Ok(self
            .db
            .rows("SELECT seq, actor, action, detail, at FROM audit WHERE tenant_id = ?1 ORDER BY seq DESC LIMIT ?2", &[tenant.into(), limit.into()])?
            .into_iter()
            .map(|r| json!({"seq": r.i(0), "actor": r.s(1), "action": r.s(2), "detail": serde_json::from_str::<Value>(&r.s(3)).unwrap_or(Value::Null), "at": r.s(4)}))
            .collect())
    }

    /// `seq`'ten sonraki kayıtlar, eskiden yeniye (SIEM'in kaldığı yerden devam etmesi için).
    pub fn audit_since(&self, tenant: &str, seq: i64, limit: i64) -> Result<Vec<Value>> {
        Ok(self
            .db
            .rows(
                "SELECT seq, actor, action, detail, at FROM audit WHERE tenant_id = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3",
                &[tenant.into(), seq.into(), limit.into()],
            )?
            .into_iter()
            .map(|r| json!({"seq": r.i(0), "actor": r.s(1), "action": r.s(2), "detail": serde_json::from_str::<Value>(&r.s(3)).unwrap_or(Value::Null), "at": r.s(4), "tenant": tenant}))
            .collect())
    }

    fn new_token(&self, tenant: &str, team: Option<&str>) -> Result<String> {
        let token = format!("qacp_{}", hex::encode(rand::random::<[u8; 32]>()));
        let role = if team.is_some() { "team" } else { "admin" };
        self.db.exec(
            "INSERT INTO tokens (hash, tenant_id, team, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            &[sha256(&token).into(), tenant.into(), team.into(), role.into(), now().into()],
        )?;
        Ok(token)
    }

    /// Yeni kiracı ve yönetici token'ı.
    pub fn create_tenant(&self, name: &str) -> Result<(String, String)> {
        if self.tenant_by_name(name)?.is_some() {
            bail!("tenant {name} already exists");
        }
        let id = format!("t_{}", &sha256(&format!("{name}{}", now()))[..12]);
        self.db.exec("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", &[id.as_str().into(), name.into(), now().into()])?;
        let token = self.new_token(&id, None)?;
        self.audit(&id, "cli", "tenant.created", &json!({"name": name}))?;
        Ok((id, token))
    }

    pub fn tenant_by_name(&self, name: &str) -> Result<Option<String>> {
        Ok(self.db.one("SELECT id FROM tenants WHERE name = ?1", &[name.into()])?.map(|r| r.s(0)))
    }

    pub fn admin_token(&self, tenant: &str) -> Result<String> {
        let t = self.new_token(tenant, None)?;
        self.audit(tenant, "cli", "admin-token.created", &json!({}))?;
        Ok(t)
    }

    /// Takımı oluşturur (yoksa) ve ona yeni bir token verir.
    pub fn team_token(&self, p: &Principal, team: &str) -> Result<String> {
        if team.is_empty() || team.len() > 64 || !team.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
            bail!("team name must be 1-64 characters of letters, digits, '-', '_' or '.'");
        }
        self.db.exec(
            "INSERT INTO teams (tenant_id, name, created_at) VALUES (?1, ?2, ?3) ON CONFLICT (tenant_id, name) DO NOTHING",
            &[p.tenant.as_str().into(), team.into(), now().into()],
        )?;
        let t = self.new_token(&p.tenant, Some(team))?;
        self.audit(&p.tenant, &p.actor(), "team-token.created", &json!({"team": team}))?;
        Ok(t)
    }

    pub fn revoke_team_tokens(&self, p: &Principal, team: &str) -> Result<u64> {
        let n =
            self.db.exec("UPDATE tokens SET revoked = 1 WHERE tenant_id = ?1 AND team = ?2", &[p.tenant.as_str().into(), team.into()])?;
        self.audit(&p.tenant, &p.actor(), "team-tokens.revoked", &json!({"team": team, "count": n}))?;
        Ok(n)
    }

    pub fn authenticate(&self, token: &str) -> Result<Option<Principal>> {
        Ok(self.db.one("SELECT tenant_id, team FROM tokens WHERE hash = ?1 AND revoked = 0", &[sha256(token).into()])?.map(|r| Principal {
            tenant: r.s(0),
            team: r.os(1),
            user: None,
        }))
    }

    /// OIDC ID token'ıyla giriş: `iss` ile eşleşen kiracı bağlamalarından biri token'ı doğrular
    /// ve kullanıcıyı yönetici kabul ederse yönetici kimliği.
    pub fn authenticate_sso(&self, token: &str) -> Result<Option<Principal>> {
        let Some(iss) = crate::oidc::peek(token).and_then(|c| c["iss"].as_str().map(|s| s.trim_end_matches('/').to_owned())) else {
            return Ok(None);
        };
        for r in self.db.rows("SELECT tenant_id, json FROM sso WHERE issuer = ?1", &[iss.into()])? {
            let Ok(cfg) = serde_json::from_str::<crate::oidc::SsoConfig>(&r.s(1)) else { continue };
            match self.oidc.verify(token, &cfg) {
                Ok(claims) => {
                    if let Some(user) = cfg.admit(&claims) {
                        return Ok(Some(Principal { tenant: r.s(0), team: None, user: Some(user) }));
                    }
                }
                Err(e) => tracing::debug!(error = %e, "sso token rejected"),
            }
        }
        Ok(None)
    }

    pub fn sso(&self, tenant: &str) -> Result<Option<crate::oidc::SsoConfig>> {
        Ok(match self.db.one("SELECT json FROM sso WHERE tenant_id = ?1", &[tenant.into()])? {
            Some(r) => Some(serde_json::from_str(&r.s(0))?),
            None => None,
        })
    }

    pub fn set_sso(&self, p: &Principal, cfg: Option<&crate::oidc::SsoConfig>) -> Result<()> {
        self.db.exec("DELETE FROM sso WHERE tenant_id = ?1", &[p.tenant.as_str().into()])?;
        if let Some(c) = cfg {
            c.validate()?;
            self.db.exec(
                "INSERT INTO sso (tenant_id, issuer, json) VALUES (?1, ?2, ?3)",
                &[p.tenant.as_str().into(), c.issuer.trim_end_matches('/').into(), serde_json::to_string(c)?.into()],
            )?;
        }
        self.audit(&p.tenant, &p.actor(), if cfg.is_some() { "sso.configured" } else { "sso.removed" }, &json!({"sso": cfg}))
    }

    /// Konsolun PKCE girişi için herkese açık bilgi (secret yok).
    pub fn sso_login_info(&self, tenant_name: &str) -> Result<Option<Value>> {
        let Some(id) = self.tenant_by_name(tenant_name)? else { return Ok(None) };
        let Some(cfg) = self.sso(&id)? else { return Ok(None) };
        let d = self.oidc.discovery(&cfg.issuer)?;
        Ok(Some(json!({
            "issuer": cfg.issuer, "clientId": cfg.client_id,
            "authorizationEndpoint": d["authorization_endpoint"], "tokenEndpoint": d["token_endpoint"],
        })))
    }

    pub fn teams(&self, tenant: &str) -> Result<Vec<String>> {
        Ok(self
            .db
            .rows("SELECT name FROM teams WHERE tenant_id = ?1 ORDER BY name", &[tenant.into()])?
            .into_iter()
            .map(|r| r.s(0))
            .collect())
    }

    /// `qualityagent evidence export` belgesini alır. Oturum ve kararlar kimliğe göre güncellenir
    /// (aynı belge iki kez gönderilebilir). Dönüş: (oturum, karar) sayısı.
    /// Saklama süresi: `before`'dan eski oturum, karar ve production olaylarını siler
    /// (`tenant` verilirse yalnızca o kiracınınkileri). Yönetici audit kaydı ve policy sürümleri korunur.
    pub fn prune(&self, before: &str, tenant: Option<&str>) -> Result<u64> {
        let (scope, ps) = match tenant {
            Some(t) => (" AND tenant_id = ?2", vec![P::from(before), P::from(t)]),
            None => ("", vec![P::from(before)]),
        };
        let d = format!("DELETE FROM decisions WHERE evaluated_at < ?1{scope}");
        let s = format!("DELETE FROM sessions WHERE updated_at < ?1{scope}");
        let i = format!("DELETE FROM incidents WHERE occurred_at < ?1{scope}");
        self.db.batch(&[(d.as_str(), ps.clone()), (s.as_str(), ps.clone()), (i.as_str(), ps)])
    }

    pub fn ingest(&self, p: &Principal, doc: &Value) -> Result<(usize, usize)> {
        let Some(team) = &p.team else { bail!("evidence is uploaded with a team token") };
        if doc["format"] != "qualityagent-evidence/v1" {
            bail!("unsupported evidence format {}", doc["format"]);
        }
        verify_digest(doc)?;
        let (mut ns, mut nd) = (0, 0);
        let mut stmts: Vec<(&str, Vec<P>)> = vec![];
        let s_str = |v: &Value| -> P { v.as_str().unwrap_or_default().into() };
        let t_str = |v: &Value| -> P { qa_domain::Timestamp::normalize(v.as_str().unwrap_or_default()).into() };
        for s in doc["sessions"].as_array().into_iter().flatten() {
            let id = s["id"].as_str().unwrap_or_default();
            if id.is_empty() {
                continue;
            }
            stmts.push((
                "INSERT INTO sessions (tenant_id, team, id, repo, adapter, state, repair_rounds, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (tenant_id, id) DO UPDATE SET state = excluded.state, repair_rounds = excluded.repair_rounds, updated_at = excluded.updated_at",
                vec![
                    p.tenant.as_str().into(),
                    team.into(),
                    id.into(),
                    s["repoRoot"].as_str().map(repo_name).unwrap_or_default().into(),
                    s_str(&s["adapter"]),
                    s_str(&s["state"]),
                    s["repairRounds"].as_i64().unwrap_or(0).into(),
                    t_str(&s["createdAt"]),
                    t_str(&s["updatedAt"]),
                ],
            ));
            ns += 1;
            for d in s["decisions"].as_array().into_iter().flatten() {
                stmts.push((
                    "INSERT INTO decisions (tenant_id, team, id, session_id, outcome, evaluated_at, json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT (tenant_id, id) DO UPDATE SET outcome = excluded.outcome, evaluated_at = excluded.evaluated_at, json = excluded.json",
                    vec![p.tenant.as_str().into(), team.into(), s_str(&d["id"]), id.into(), s_str(&d["outcome"]), t_str(&d["evaluatedAt"]), d.to_string().into()],
                ));
                nd += 1;
            }
        }
        // Production olayları (`qualityagent telemetry import`); oturuma bağlananlar gate'ten kaçan hatalardır.
        let repo = doc["repository"]["path"].as_str().map(repo_name).unwrap_or_default();
        let received = now();
        let mut ni = 0;
        for i in doc["productionIncidents"].as_array().into_iter().flatten() {
            let Some(id) = i["id"].as_str().filter(|s| !s.is_empty()) else { continue };
            let at = i["occurredAt"].as_str().map(qa_domain::Timestamp::normalize).unwrap_or_else(|| received.clone());
            stmts.push((
                "INSERT INTO incidents (tenant_id, team, id, repo, path, title, session_id, agent, occurred_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT (tenant_id, id) DO UPDATE SET session_id = excluded.session_id, agent = excluded.agent",
                vec![
                    p.tenant.as_str().into(),
                    team.into(),
                    format!("{repo}:{id}").into(),
                    repo.clone().into(),
                    s_str(&i["path"]),
                    s_str(&i["title"]),
                    s_str(&i["attribution"]["sessionId"]),
                    s_str(&i["attribution"]["agent"]),
                    at.into(),
                ],
            ));
            ni += 1;
        }
        self.db.batch(&stmts)?;
        self.audit(
            &p.tenant,
            &p.actor(),
            "evidence.ingested",
            &json!({"sessions": ns, "decisions": nd, "incidents": ni, "digest": doc["integrity"]["digest"]}),
        )?;
        Ok((ns, nd))
    }

    /// Yeni policy sürümü (YAML metni, `qa_policy::org` biçimi).
    pub fn put_policy(&self, p: &Principal, text: &str) -> Result<i64> {
        qa_policy::org::parse(text, Path::new("control-plane")).map_err(|e| anyhow::anyhow!("{e}"))?;
        let v = self
            .db
            .one("SELECT COALESCE(MAX(version), 0) + 1 FROM policies WHERE tenant_id = ?1", &[p.tenant.as_str().into()])?
            .map_or(1, |r| r.i(0));
        self.db.exec(
            "INSERT INTO policies (tenant_id, version, text, sha256, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            &[p.tenant.as_str().into(), v.into(), text.into(), sha256(text).into(), p.actor().into(), now().into()],
        )?;
        self.audit(&p.tenant, &p.actor(), "policy.version-created", &json!({"version": v, "sha256": sha256(text)}))?;
        Ok(v)
    }

    pub fn policy_versions(&self, tenant: &str) -> Result<Vec<Value>> {
        Ok(self
            .db
            .rows(
                "SELECT version, sha256, created_by, created_at FROM policies WHERE tenant_id = ?1 ORDER BY version DESC",
                &[tenant.into()],
            )?
            .into_iter()
            .map(|r| json!({"version": r.i(0), "sha256": r.s(1), "createdBy": r.s(2), "createdAt": r.s(3)}))
            .collect())
    }

    fn policy_text(&self, tenant: &str, version: i64) -> Result<Option<String>> {
        Ok(self
            .db
            .one("SELECT text FROM policies WHERE tenant_id = ?1 AND version = ?2", &[tenant.into(), version.into()])?
            .map(|r| r.s(0)))
    }

    pub fn rollout(&self, tenant: &str) -> Result<Rollout> {
        Ok(self
            .db
            .one("SELECT stable, canary, percent, teams FROM rollouts WHERE tenant_id = ?1", &[tenant.into()])?
            .map(|r| Rollout {
                stable: r.oi(0),
                canary: r.oi(1),
                percent: r.i(2).clamp(0, 100) as u8,
                teams: serde_json::from_str(&r.s(3)).unwrap_or_default(),
            })
            .unwrap_or_default())
    }

    pub fn set_rollout(&self, p: &Principal, r: &Rollout) -> Result<()> {
        for v in r.stable.iter().chain(r.canary.iter()) {
            if self.policy_text(&p.tenant, *v)?.is_none() {
                bail!("policy version {v} does not exist");
            }
        }
        if r.percent > 100 {
            bail!("percent must be 0-100");
        }
        self.db.exec(
            "INSERT INTO rollouts (tenant_id, stable, canary, percent, teams) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (tenant_id) DO UPDATE SET stable = excluded.stable, canary = excluded.canary, percent = excluded.percent, teams = excluded.teams",
            &[p.tenant.as_str().into(), r.stable.into(), r.canary.into(), i64::from(r.percent).into(), serde_json::to_string(&r.teams)?.into()],
        )?;
        self.audit(&p.tenant, &p.actor(), "policy.rollout-changed", &serde_json::to_value(r)?)
    }

    pub fn set_agents(&self, p: &Principal, agents: &BTreeMap<String, Option<String>>) -> Result<()> {
        let mut stmts: Vec<(&str, Vec<P>)> = vec![("DELETE FROM agents WHERE tenant_id = ?1", vec![p.tenant.as_str().into()])];
        for (a, note) in agents {
            stmts.push((
                "INSERT INTO agents (tenant_id, adapter, note) VALUES (?1, ?2, ?3)",
                vec![p.tenant.as_str().into(), a.into(), note.as_deref().into()],
            ));
        }
        self.db.batch(&stmts)?;
        self.audit(&p.tenant, &p.actor(), "agents.changed", &json!({"agents": agents.keys().collect::<Vec<_>>()}))
    }

    pub fn agents(&self, tenant: &str) -> Result<BTreeMap<String, Option<String>>> {
        Ok(self
            .db
            .rows("SELECT adapter, note FROM agents WHERE tenant_id = ?1 ORDER BY adapter", &[tenant.into()])?
            .into_iter()
            .map(|r| (r.s(0), r.os(1)))
            .collect())
    }

    /// Takım ve depo için policy: rollout'un seçtiği sürüm, agent kaydı `allowedAgents` olarak
    /// eklenip kilitlenmiş. Dönüş: (sürüm, YAML metni).
    pub fn effective_policy(&self, p: &Principal, repo: &str) -> Result<Option<(i64, String)>> {
        let team = p.team.clone().unwrap_or_default();
        let Some(v) = self.rollout(&p.tenant)?.version_for(&p.tenant, &team, repo) else { return Ok(None) };
        let Some(text) = self.policy_text(&p.tenant, v)? else { return Ok(None) };
        let agents = self.agents(&p.tenant)?;
        if agents.is_empty() {
            return Ok(Some((v, text)));
        }
        let mut doc: serde_yaml::Value = serde_yaml::from_str(&text)?;
        let list = serde_yaml::Value::Sequence(agents.keys().map(|a| serde_yaml::Value::String(a.clone())).collect());
        let m = doc.as_mapping_mut().context("policy is not a mapping")?;
        let pol = m.entry("policy".into()).or_insert_with(|| serde_yaml::Value::Mapping(Default::default()));
        pol.as_mapping_mut().context("policy.policy is not a mapping")?.insert("allowedAgents".into(), list);
        let locked = m.entry("locked".into()).or_insert_with(|| serde_yaml::Value::Sequence(vec![]));
        if let Some(seq) = locked.as_sequence_mut()
            && !seq.iter().any(|x| x.as_str() == Some("allowedAgents"))
        {
            seq.push("allowedAgents".into());
        }
        Ok(Some((v, serde_yaml::to_string(&doc)?)))
    }

    /// Takım (yönetici ise bütün takımlar) için trendler.
    pub fn dashboard(&self, p: &Principal, since: &str) -> Result<Value> {
        let teams = match &p.team {
            Some(t) => vec![t.clone()],
            None => self.teams(&p.tenant)?,
        };
        let mut out = vec![];
        for team in teams {
            out.push(self.team_stats(&p.tenant, &team, since)?);
        }
        Ok(json!({"since": since, "teams": out}))
    }

    fn team_stats(&self, tenant: &str, team: &str, since: &str) -> Result<Value> {
        let k = || -> Vec<P> { vec![tenant.into(), team.into(), since.into()] };
        let r = self
            .db
            .one(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN state = 'PROMOTED' THEN 1 ELSE 0 END), 0), CAST(COALESCE(AVG(repair_rounds), 0) AS DOUBLE PRECISION)
                 FROM sessions WHERE tenant_id = ?1 AND team = ?2 AND created_at >= ?3",
                &k(),
            )?
            .context("no row")?;
        let (sessions, promoted, rounds) = (r.i(0), r.i(1), r.f(2));
        // Yakalama: en az bir engelleyici kararı olan oturumlar; otomatik düzeltme: bunlardan PASS/WAIVED ile bitenler.
        let r = self
            .db
            .one(
                "SELECT COUNT(*), COALESCE(SUM(CASE WHEN last_outcome IN ('PASS', 'WAIVED') THEN 1 ELSE 0 END), 0) FROM (
                   SELECT (SELECT d2.outcome FROM decisions d2 WHERE d2.tenant_id = s.tenant_id AND d2.session_id = s.id ORDER BY d2.evaluated_at DESC, d2.id DESC LIMIT 1) AS last_outcome
                   FROM sessions s WHERE s.tenant_id = ?1 AND s.team = ?2 AND s.created_at >= ?3
                     AND EXISTS (SELECT 1 FROM decisions d WHERE d.tenant_id = s.tenant_id AND d.session_id = s.id AND d.outcome IN ('FAIL', 'UNKNOWN'))) caught",
                &k(),
            )?
            .context("no row")?;
        let (caught, fixed) = (r.i(0), r.i(1));
        let mut outcomes: BTreeMap<String, i64> = BTreeMap::new();
        let mut weekly: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
        let mut rules: BTreeMap<String, i64> = BTreeMap::new();
        for r in self
            .db
            .rows("SELECT outcome, evaluated_at, json FROM decisions WHERE tenant_id = ?1 AND team = ?2 AND evaluated_at >= ?3", &k())?
        {
            let outcome = r.s(0);
            *outcomes.entry(outcome.clone()).or_insert(0) += 1;
            *weekly.entry(week_of(&r.s(1))).or_default().entry(outcome).or_insert(0) += 1;
            if let Ok(v) = serde_json::from_str::<Value>(&r.s(2)) {
                for f in v["blockingFindings"].as_array().into_iter().flatten() {
                    if let Some(rule) = f["rule"].as_str() {
                        *rules.entry(rule.to_owned()).or_insert(0) += 1;
                    }
                }
            }
        }
        let mut escaped_by_agent: BTreeMap<String, i64> = BTreeMap::new();
        let mut incidents = 0;
        for r in self.db.rows("SELECT agent FROM incidents WHERE tenant_id = ?1 AND team = ?2 AND occurred_at >= ?3", &k())? {
            incidents += 1;
            let agent = r.s(0);
            if !agent.is_empty() {
                *escaped_by_agent.entry(agent).or_insert(0) += 1;
            }
        }
        let escaped: i64 = escaped_by_agent.values().sum();
        let mut top: Vec<(String, i64)> = rules.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        top.truncate(10);
        let ratio = |a: i64, b: i64| if b == 0 { Value::Null } else { json!((a as f64) / (b as f64)) };
        Ok(json!({
            "team": team,
            "sessions": sessions,
            "promoted": promoted,
            "caughtSessions": caught,
            "catchRate": ratio(caught, sessions),
            "autoFixRate": ratio(fixed, caught),
            "avgRepairRounds": rounds,
            "productionIncidents": incidents,
            "escapedDefects": escaped,
            "escapeRate": ratio(escaped, promoted),
            "escapedByAgent": escaped_by_agent,
            "outcomes": outcomes,
            "weekly": weekly.into_iter().map(|(w, o)| json!({"week": w, "outcomes": o})).collect::<Vec<_>>(),
            "topRules": top.into_iter().map(|(r, n)| json!({"rule": r, "count": n})).collect::<Vec<_>>(),
        }))
    }
}

/// RFC 3339 zamanından ISO hafta etiketi (`2026-W50`).
fn week_of(at: &str) -> String {
    time::OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339)
        .map(|t| {
            let (y, w, _) = t.to_iso_week_date();
            format!("{y}-W{w:02}")
        })
        .unwrap_or_else(|_| "unknown".into())
}

/// Depo yolunun son parçası (makine yolları control plane'e taşınmaz).
fn repo_name(path: &str) -> String {
    path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

/// Sıralı anahtarlı kompakt JSON (bkz. `qualityagent evidence`).
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            format!(
                "{{{}}}",
                keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), canonical(&m[*k]))).collect::<Vec<_>>().join(",")
            )
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

/// Kanıt belgesinin özeti: kanonik JSON'un SHA-256'sı.
pub fn verify_digest(doc: &Value) -> Result<()> {
    let mut content = doc.clone();
    let integrity = content.as_object_mut().and_then(|o| o.remove("integrity")).context("evidence has no integrity section")?;
    if integrity["digest"].as_str() != Some(sha256(&canonical(&content)).as_str()) {
        bail!("evidence digest does not match its content");
    }
    Ok(())
}
