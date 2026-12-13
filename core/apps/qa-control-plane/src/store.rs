//! Control plane deposu (SQLite). Her satır bir kiracıya (`tenant_id`) aittir; bütün sorgular
//! kiracıyla sınırlanır.

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS tenants (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE, created_at TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS teams (tenant_id TEXT NOT NULL, name TEXT NOT NULL, created_at TEXT NOT NULL, PRIMARY KEY (tenant_id, name));
CREATE TABLE IF NOT EXISTS tokens (
  hash TEXT PRIMARY KEY, tenant_id TEXT NOT NULL, team TEXT, role TEXT NOT NULL, created_at TEXT NOT NULL, revoked INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS sessions (
  tenant_id TEXT NOT NULL, team TEXT NOT NULL, id TEXT NOT NULL, repo TEXT NOT NULL, adapter TEXT NOT NULL, state TEXT NOT NULL,
  repair_rounds INTEGER NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL, PRIMARY KEY (tenant_id, id)
);
CREATE TABLE IF NOT EXISTS decisions (
  tenant_id TEXT NOT NULL, team TEXT NOT NULL, id TEXT NOT NULL, session_id TEXT NOT NULL, outcome TEXT NOT NULL,
  evaluated_at TEXT NOT NULL, json TEXT NOT NULL, PRIMARY KEY (tenant_id, id)
);
CREATE INDEX IF NOT EXISTS decisions_time ON decisions(tenant_id, evaluated_at);
CREATE TABLE IF NOT EXISTS policies (
  tenant_id TEXT NOT NULL, version INTEGER NOT NULL, text TEXT NOT NULL, sha256 TEXT NOT NULL, created_by TEXT NOT NULL,
  created_at TEXT NOT NULL, PRIMARY KEY (tenant_id, version)
);
CREATE TABLE IF NOT EXISTS rollouts (
  tenant_id TEXT PRIMARY KEY, stable INTEGER, canary INTEGER, percent INTEGER NOT NULL DEFAULT 0, teams TEXT NOT NULL DEFAULT '[]'
);
CREATE TABLE IF NOT EXISTS agents (tenant_id TEXT NOT NULL, adapter TEXT NOT NULL, note TEXT, PRIMARY KEY (tenant_id, adapter));
CREATE TABLE IF NOT EXISTS audit (
  seq INTEGER PRIMARY KEY AUTOINCREMENT, tenant_id TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, detail TEXT NOT NULL, at TEXT NOT NULL
);
"#;

pub fn now() -> String {
    time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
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
}

impl Principal {
    pub fn is_admin(&self) -> bool {
        self.team.is_none()
    }
    pub fn actor(&self) -> String {
        self.team.as_ref().map_or_else(|| "admin".to_owned(), |t| format!("team:{t}"))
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
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path).with_context(|| path.display().to_string())?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    pub fn in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let c = self.conn.lock().map_err(|_| anyhow::anyhow!("store lock poisoned"))?;
        f(&c)
    }

    pub fn audit(&self, tenant: &str, actor: &str, action: &str, detail: &Value) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO audit (tenant_id, actor, action, detail, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![tenant, actor, action, detail.to_string(), now()],
            )?;
            Ok(())
        })
    }

    pub fn audit_log(&self, tenant: &str, limit: u32) -> Result<Vec<Value>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT seq, actor, action, detail, at FROM audit WHERE tenant_id = ?1 ORDER BY seq DESC LIMIT ?2")?;
            let rows = st.query_map(params![tenant, limit], |r| {
                Ok(json!({"seq": r.get::<_, i64>(0)?, "actor": r.get::<_, String>(1)?, "action": r.get::<_, String>(2)?,
                    "detail": serde_json::from_str::<Value>(&r.get::<_, String>(3)?).unwrap_or(Value::Null), "at": r.get::<_, String>(4)?}))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    fn new_token(&self, tenant: &str, team: Option<&str>) -> Result<String> {
        let token = format!("qacp_{}", hex::encode(rand::random::<[u8; 32]>()));
        let role = if team.is_some() { "team" } else { "admin" };
        self.with(|c| {
            c.execute(
                "INSERT INTO tokens (hash, tenant_id, team, role, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![sha256(&token), tenant, team, role, now()],
            )?;
            Ok(())
        })?;
        Ok(token)
    }

    /// Yeni kiracı ve yönetici token'ı.
    pub fn create_tenant(&self, name: &str) -> Result<(String, String)> {
        let id = format!("t_{}", &sha256(&format!("{name}{}", now()))[..12]);
        self.with(|c| {
            c.execute("INSERT INTO tenants (id, name, created_at) VALUES (?1, ?2, ?3)", params![id, name, now()])
                .with_context(|| format!("tenant {name}"))?;
            Ok(())
        })?;
        let token = self.new_token(&id, None)?;
        self.audit(&id, "cli", "tenant.created", &json!({"name": name}))?;
        Ok((id, token))
    }

    pub fn tenant_by_name(&self, name: &str) -> Result<Option<String>> {
        self.with(|c| Ok(c.query_row("SELECT id FROM tenants WHERE name = ?1", params![name], |r| r.get(0)).optional()?))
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
        self.with(|c| {
            c.execute("INSERT OR IGNORE INTO teams (tenant_id, name, created_at) VALUES (?1, ?2, ?3)", params![p.tenant, team, now()])?;
            Ok(())
        })?;
        let t = self.new_token(&p.tenant, Some(team))?;
        self.audit(&p.tenant, &p.actor(), "team-token.created", &json!({"team": team}))?;
        Ok(t)
    }

    pub fn revoke_team_tokens(&self, p: &Principal, team: &str) -> Result<usize> {
        let n =
            self.with(|c| Ok(c.execute("UPDATE tokens SET revoked = 1 WHERE tenant_id = ?1 AND team = ?2", params![p.tenant, team])?))?;
        self.audit(&p.tenant, &p.actor(), "team-tokens.revoked", &json!({"team": team, "count": n}))?;
        Ok(n)
    }

    pub fn authenticate(&self, token: &str) -> Result<Option<Principal>> {
        self.with(|c| {
            Ok(c.query_row("SELECT tenant_id, team FROM tokens WHERE hash = ?1 AND revoked = 0", params![sha256(token)], |r| {
                Ok(Principal { tenant: r.get(0)?, team: r.get(1)? })
            })
            .optional()?)
        })
    }

    pub fn teams(&self, tenant: &str) -> Result<Vec<String>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT name FROM teams WHERE tenant_id = ?1 ORDER BY name")?;
            let rows = st.query_map(params![tenant], |r| r.get(0))?;
            Ok(rows.collect::<Result<Vec<String>, _>>()?)
        })
    }

    /// `qualityagent evidence export` belgesini alır. Oturum ve kararlar kimliğe göre güncellenir
    /// (aynı belge iki kez gönderilebilir). Dönüş: (oturum, karar) sayısı.
    pub fn ingest(&self, p: &Principal, doc: &Value) -> Result<(usize, usize)> {
        let Some(team) = &p.team else { bail!("evidence is uploaded with a team token") };
        if doc["format"] != "qualityagent-evidence/v1" {
            bail!("unsupported evidence format {}", doc["format"]);
        }
        verify_digest(doc)?;
        let sessions = doc["sessions"].as_array().cloned().unwrap_or_default();
        let (mut ns, mut nd) = (0, 0);
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            for s in &sessions {
                let id = s["id"].as_str().unwrap_or_default();
                if id.is_empty() {
                    continue;
                }
                let repo = s["repoRoot"].as_str().map(repo_name).unwrap_or_default();
                tx.execute(
                    "INSERT INTO sessions (tenant_id, team, id, repo, adapter, state, repair_rounds, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                     ON CONFLICT(tenant_id, id) DO UPDATE SET state=excluded.state, repair_rounds=excluded.repair_rounds, updated_at=excluded.updated_at",
                    params![
                        p.tenant,
                        team,
                        id,
                        repo,
                        s["adapter"].as_str().unwrap_or_default(),
                        s["state"].as_str().unwrap_or_default(),
                        s["repairRounds"].as_i64().unwrap_or(0),
                        s["createdAt"].as_str().unwrap_or_default(),
                        s["updatedAt"].as_str().unwrap_or_default()
                    ],
                )?;
                ns += 1;
                for d in s["decisions"].as_array().into_iter().flatten() {
                    tx.execute(
                        "INSERT OR REPLACE INTO decisions (tenant_id, team, id, session_id, outcome, evaluated_at, json) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![p.tenant, team, d["id"].as_str().unwrap_or_default(), id, d["outcome"].as_str().unwrap_or_default(), d["evaluatedAt"].as_str().unwrap_or_default(), d.to_string()],
                    )?;
                    nd += 1;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        self.audit(
            &p.tenant,
            &p.actor(),
            "evidence.ingested",
            &json!({"sessions": ns, "decisions": nd, "digest": doc["integrity"]["digest"]}),
        )?;
        Ok((ns, nd))
    }

    /// Yeni policy sürümü (YAML metni, `qa_policy::org` biçimi).
    pub fn put_policy(&self, p: &Principal, text: &str) -> Result<i64> {
        qa_policy::org::parse(text, Path::new("control-plane")).map_err(|e| anyhow::anyhow!("{e}"))?;
        let v = self.with(|c| {
            let v: i64 =
                c.query_row("SELECT COALESCE(MAX(version), 0) + 1 FROM policies WHERE tenant_id = ?1", params![p.tenant], |r| r.get(0))?;
            c.execute(
                "INSERT INTO policies (tenant_id, version, text, sha256, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![p.tenant, v, text, sha256(text), p.actor(), now()],
            )?;
            Ok(v)
        })?;
        self.audit(&p.tenant, &p.actor(), "policy.version-created", &json!({"version": v, "sha256": sha256(text)}))?;
        Ok(v)
    }

    pub fn policy_versions(&self, tenant: &str) -> Result<Vec<Value>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT version, sha256, created_by, created_at FROM policies WHERE tenant_id = ?1 ORDER BY version DESC")?;
            let rows = st.query_map(params![tenant], |r| {
                Ok(json!({"version": r.get::<_, i64>(0)?, "sha256": r.get::<_, String>(1)?, "createdBy": r.get::<_, String>(2)?, "createdAt": r.get::<_, String>(3)?}))
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    fn policy_text(&self, tenant: &str, version: i64) -> Result<Option<String>> {
        self.with(|c| {
            Ok(c.query_row("SELECT text FROM policies WHERE tenant_id = ?1 AND version = ?2", params![tenant, version], |r| r.get(0))
                .optional()?)
        })
    }

    pub fn rollout(&self, tenant: &str) -> Result<Rollout> {
        self.with(|c| {
            Ok(c.query_row("SELECT stable, canary, percent, teams FROM rollouts WHERE tenant_id = ?1", params![tenant], |r| {
                Ok(Rollout {
                    stable: r.get(0)?,
                    canary: r.get(1)?,
                    percent: r.get::<_, i64>(2)?.clamp(0, 100) as u8,
                    teams: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                })
            })
            .optional()?
            .unwrap_or_default())
        })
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
        self.with(|c| {
            c.execute(
                "INSERT INTO rollouts (tenant_id, stable, canary, percent, teams) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(tenant_id) DO UPDATE SET stable=excluded.stable, canary=excluded.canary, percent=excluded.percent, teams=excluded.teams",
                params![p.tenant, r.stable, r.canary, i64::from(r.percent), serde_json::to_string(&r.teams)?],
            )?;
            Ok(())
        })?;
        self.audit(&p.tenant, &p.actor(), "policy.rollout-changed", &serde_json::to_value(r)?)
    }

    pub fn set_agents(&self, p: &Principal, agents: &BTreeMap<String, Option<String>>) -> Result<()> {
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute("DELETE FROM agents WHERE tenant_id = ?1", params![p.tenant])?;
            for (a, note) in agents {
                tx.execute("INSERT INTO agents (tenant_id, adapter, note) VALUES (?1, ?2, ?3)", params![p.tenant, a, note])?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.audit(&p.tenant, &p.actor(), "agents.changed", &json!({"agents": agents.keys().collect::<Vec<_>>()}))
    }

    pub fn agents(&self, tenant: &str) -> Result<BTreeMap<String, Option<String>>> {
        self.with(|c| {
            let mut st = c.prepare("SELECT adapter, note FROM agents WHERE tenant_id = ?1 ORDER BY adapter")?;
            let rows = st.query_map(params![tenant], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<BTreeMap<_, _>, _>>()?)
        })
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
            out.push(self.with(|c| team_stats(c, &p.tenant, &team, since))?);
        }
        Ok(json!({"since": since, "teams": out}))
    }
}

fn team_stats(c: &Connection, tenant: &str, team: &str, since: &str) -> Result<Value> {
    let (sessions, promoted, rounds): (i64, i64, f64) = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(state = 'PROMOTED'), 0), COALESCE(AVG(repair_rounds), 0) FROM sessions WHERE tenant_id = ?1 AND team = ?2 AND created_at >= ?3",
        params![tenant, team, since],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    // Yakalama: en az bir engelleyici kararı olan oturumlar; otomatik düzeltme: bunlardan PASS ile bitenler.
    let (caught, fixed): (i64, i64) = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(last = 'PASS' OR last = 'WAIVED'), 0) FROM (
           SELECT s.id, (SELECT outcome FROM decisions d2 WHERE d2.tenant_id = s.tenant_id AND d2.session_id = s.id ORDER BY evaluated_at DESC LIMIT 1) AS last
           FROM sessions s WHERE s.tenant_id = ?1 AND s.team = ?2 AND s.created_at >= ?3
             AND EXISTS (SELECT 1 FROM decisions d WHERE d.tenant_id = s.tenant_id AND d.session_id = s.id AND d.outcome IN ('FAIL', 'UNKNOWN')))",
        params![tenant, team, since],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut outcomes = BTreeMap::new();
    let mut weekly: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    let mut rules: BTreeMap<String, i64> = BTreeMap::new();
    let mut st =
        c.prepare("SELECT outcome, evaluated_at, json FROM decisions WHERE tenant_id = ?1 AND team = ?2 AND evaluated_at >= ?3")?;
    let rows =
        st.query_map(params![tenant, team, since], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    for row in rows {
        let (outcome, at, j) = row?;
        *outcomes.entry(outcome.clone()).or_insert(0i64) += 1;
        *weekly.entry(week_of(&at)).or_default().entry(outcome).or_insert(0) += 1;
        if let Ok(v) = serde_json::from_str::<Value>(&j) {
            for f in v["blockingFindings"].as_array().into_iter().flatten() {
                if let Some(r) = f["rule"].as_str() {
                    *rules.entry(r.to_owned()).or_insert(0) += 1;
                }
            }
        }
    }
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
        "outcomes": outcomes,
        "weekly": weekly.into_iter().map(|(w, o)| json!({"week": w, "outcomes": o})).collect::<Vec<_>>(),
        "topRules": top.into_iter().map(|(r, n)| json!({"rule": r, "count": n})).collect::<Vec<_>>(),
    }))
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
