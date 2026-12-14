//! Audit & Session Store (MVP §14 "State storage: SQLite", platform §17).
//!
//! Local modda tek dosyalık SQLite. Kayıtlar JSON olarak saklanır; şema
//! evrimi `qa-domain` sürümüyle yönetilir. Event'ler `event_id` ile
//! idempotent kaydedilir (aynı event iki kez gelirse ikinci yok sayılır).
//! Enterprise modda aynı arayüz PostgreSQL ile uygulanacaktır.

use qa_domain::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    #[error("kilit zehirlendi")]
    Poisoned,
}

const MIGRATIONS: &[&str] = &[r#"
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY,
  adapter TEXT NOT NULL,
  external_id TEXT,
  candidate_root TEXT NOT NULL,
  state TEXT NOT NULL,
  json TEXT NOT NULL,
  updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS sessions_ext ON sessions(adapter, external_id);
CREATE INDEX IF NOT EXISTS sessions_root ON sessions(candidate_root);
CREATE TABLE IF NOT EXISTS events (
  seq INTEGER PRIMARY KEY AUTOINCREMENT,
  event_id TEXT NOT NULL UNIQUE,
  session_id TEXT,
  type TEXT NOT NULL,
  occurred_at TEXT NOT NULL,
  json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS events_session ON events(session_id, seq);
CREATE TABLE IF NOT EXISTS analyses (
  id TEXT PRIMARY KEY,
  session_id TEXT,
  provider_id TEXT NOT NULL,
  snapshot_id TEXT NOT NULL,
  json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS decisions (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL,
  outcome TEXT NOT NULL,
  evaluated_at TEXT NOT NULL,
  json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS decisions_session ON decisions(session_id, evaluated_at);
CREATE TABLE IF NOT EXISTS session_kv (
  session_id TEXT NOT NULL,
  key TEXT NOT NULL,
  json TEXT NOT NULL,
  PRIMARY KEY (session_id, key)
);
CREATE TABLE IF NOT EXISTS baseline_cache (
  key TEXT PRIMARY KEY,
  json TEXT NOT NULL
);
"#];

pub struct Store {
    conn: Mutex<Connection>,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(p) = path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        Self::init(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, m) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            conn.execute_batch(m)?;
            conn.pragma_update(None, "user_version", (i + 1) as i64)?;
        }
        Ok(Self { conn: Mutex::new(conn) })
    }

    fn with<T>(&self, f: impl FnOnce(&Connection) -> Result<T, StoreError>) -> Result<T, StoreError> {
        let c = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        f(&c)
    }

    pub fn upsert_session(&self, s: &QualitySession) -> Result<(), StoreError> {
        let json = serde_json::to_string(s)?;
        let state = serde_json::to_value(s.state)?.as_str().unwrap_or_default().to_owned();
        self.with(|c| {
            c.execute(
                "INSERT INTO sessions (id, adapter, external_id, candidate_root, state, json, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET state=excluded.state, json=excluded.json, updated_at=excluded.updated_at,
                   external_id=excluded.external_id, candidate_root=excluded.candidate_root",
                params![
                    s.id.as_str(),
                    s.agent.adapter,
                    s.agent.external_session_id.as_ref().map(|e| e.as_str()),
                    s.candidate_root,
                    state,
                    json,
                    s.updated_at.0
                ],
            )?;
            Ok(())
        })
    }

    pub fn get_session(&self, id: &SessionId) -> Result<Option<QualitySession>, StoreError> {
        self.one("SELECT json FROM sessions WHERE id = ?1", params![id.as_str()])
    }

    /// Dış agent oturumuna bağlı en son aktif QualityAgent oturumu.
    pub fn find_by_external(&self, adapter: &str, external: &str) -> Result<Option<QualitySession>, StoreError> {
        self.one(
            "SELECT json FROM sessions WHERE adapter = ?1 AND external_id = ?2 ORDER BY updated_at DESC LIMIT 1",
            params![adapter, external],
        )
    }

    /// Candidate köküne göre son oturum (hook'tan gelen `cwd` eşlemesi için).
    pub fn find_by_candidate_root(&self, root: &str) -> Result<Option<QualitySession>, StoreError> {
        self.one("SELECT json FROM sessions WHERE candidate_root = ?1 ORDER BY updated_at DESC LIMIT 1", params![root])
    }

    /// Saklama süresi: `before`'dan önce son güncellenen, sonuçlanmış oturumları kararları, olayları,
    /// analizleri ve anahtar-değer kayıtlarıyla siler; oturuma bağlı olmayan eski olaylar da silinir.
    /// Devam eden oturumlara dokunulmaz. Dönüş: (oturum, karar, olay) sayısı.
    pub fn prune(&self, before: &str) -> Result<(usize, usize, usize), StoreError> {
        const TERMINAL: &str = "('PROMOTED', 'BLOCKED', 'FAILED', 'CANCELLED', 'INTERRUPTED', 'CONFLICTED')";
        self.with(|c| {
            let tx = c.unchecked_transaction()?;
            let ids = format!("SELECT id FROM sessions WHERE updated_at < ?1 AND state IN {TERMINAL}");
            let d = tx.execute(&format!("DELETE FROM decisions WHERE session_id IN ({ids})"), params![before])?;
            let e = tx.execute(&format!("DELETE FROM events WHERE session_id IN ({ids})"), params![before])?
                + tx.execute("DELETE FROM events WHERE session_id IS NULL AND occurred_at < ?1", params![before])?;
            tx.execute(&format!("DELETE FROM analyses WHERE session_id IN ({ids})"), params![before])?;
            tx.execute(&format!("DELETE FROM session_kv WHERE session_id IN ({ids})"), params![before])?;
            let s = tx.execute(&format!("DELETE FROM sessions WHERE updated_at < ?1 AND state IN {TERMINAL}"), params![before])?;
            tx.commit()?;
            Ok((s, d, e))
        })
    }

    pub fn list_sessions(&self, limit: u32) -> Result<Vec<QualitySession>, StoreError> {
        self.many("SELECT json FROM sessions ORDER BY updated_at DESC LIMIT ?1", params![limit])
    }

    pub fn list_non_terminal(&self) -> Result<Vec<QualitySession>, StoreError> {
        let all: Vec<QualitySession> = self.many("SELECT json FROM sessions", params![])?;
        Ok(all.into_iter().filter(|s| !s.state.is_terminal()).collect())
    }

    /// Event'i kaydeder. Aynı `event_id` daha önce kaydedildiyse `false` döner.
    pub fn record_event(&self, e: &EventEnvelope) -> Result<bool, StoreError> {
        let json = serde_json::to_string(e)?;
        self.with(|c| {
            let n = c.execute(
                "INSERT OR IGNORE INTO events (event_id, session_id, type, occurred_at, json) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![e.event_id.as_str(), e.session_id.as_ref().map(|s| s.as_str()), e.event_type.as_str(), e.occurred_at.0, json],
            )?;
            Ok(n == 1)
        })
    }

    pub fn events_for(&self, session: &SessionId) -> Result<Vec<EventEnvelope>, StoreError> {
        self.many("SELECT json FROM events WHERE session_id = ?1 ORDER BY seq", params![session.as_str()])
    }

    pub fn save_analysis(&self, session: Option<&SessionId>, r: &AnalysisResult) -> Result<(), StoreError> {
        let json = serde_json::to_string(r)?;
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO analyses (id, session_id, provider_id, snapshot_id, json) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![r.analysis_id.as_str(), session.map(|s| s.as_str()), r.provider_id, r.snapshot_id.as_str(), json],
            )?;
            Ok(())
        })
    }

    pub fn save_decision(&self, d: &GateDecision) -> Result<(), StoreError> {
        let json = serde_json::to_string(d)?;
        let outcome = serde_json::to_value(d.outcome)?.as_str().unwrap_or_default().to_owned();
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO decisions (id, session_id, outcome, evaluated_at, json) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![d.id.as_str(), d.session_id.as_str(), outcome, d.evaluated_at.0, json],
            )?;
            Ok(())
        })
    }

    /// Bir dönemdeki bütün gate kararları (zamana göre).
    pub fn decisions_since(&self, since: Option<&str>) -> Result<Vec<GateDecision>, StoreError> {
        self.many("SELECT json FROM decisions WHERE evaluated_at >= ?1 ORDER BY evaluated_at, rowid", params![since.unwrap_or("")])
    }

    pub fn latest_decision(&self, session: &SessionId) -> Result<Option<GateDecision>, StoreError> {
        self.one(
            "SELECT json FROM decisions WHERE session_id = ?1 ORDER BY evaluated_at DESC, rowid DESC LIMIT 1",
            params![session.as_str()],
        )
    }

    pub fn put_kv<T: Serialize>(&self, session: &SessionId, key: &str, v: &T) -> Result<(), StoreError> {
        let json = serde_json::to_string(v)?;
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO session_kv (session_id, key, json) VALUES (?1, ?2, ?3)",
                params![session.as_str(), key, json],
            )?;
            Ok(())
        })
    }

    pub fn get_kv<T: DeserializeOwned>(&self, session: &SessionId, key: &str) -> Result<Option<T>, StoreError> {
        self.one("SELECT json FROM session_kv WHERE session_id = ?1 AND key = ?2", params![session.as_str(), key])
    }

    pub fn put_baseline<T: Serialize>(&self, key: &str, v: &T) -> Result<(), StoreError> {
        let json = serde_json::to_string(v)?;
        self.with(|c| {
            c.execute("INSERT OR REPLACE INTO baseline_cache (key, json) VALUES (?1, ?2)", params![key, json])?;
            Ok(())
        })
    }

    pub fn get_baseline<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>, StoreError> {
        self.one("SELECT json FROM baseline_cache WHERE key = ?1", params![key])
    }

    /// Ürün ölçütleri: `since` (RFC 3339) sonrasındaki kararlar ve bu kararların oturumları.
    pub fn metrics(&self, since: Option<&str>) -> Result<Metrics, StoreError> {
        let since_s = since.unwrap_or("");
        let decisions: Vec<GateDecision> =
            self.many("SELECT json FROM decisions WHERE evaluated_at >= ?1 ORDER BY evaluated_at, rowid", params![since_s])?;
        let ids: std::collections::BTreeSet<&str> = decisions.iter().map(|d| d.session_id.as_str()).collect();
        let sessions: Vec<QualitySession> = self
            .many::<QualitySession>("SELECT json FROM sessions WHERE updated_at >= ?1", params![since_s])?
            .into_iter()
            .chain(ids.iter().filter_map(|id| self.get_session(&SessionId((*id).to_owned())).ok().flatten()))
            .fold(Vec::new(), |mut v, s| {
                if !v.iter().any(|x: &QualitySession| x.id == s.id) {
                    v.push(s);
                }
                v
            });
        let analyses: Vec<AnalysisResult> = self
            .many::<AnalysisResult>("SELECT json FROM analyses", [])?
            .into_iter()
            .filter(|a| a.started_at.0.as_str() >= since_s)
            .collect();
        let mut m = Metrics::compute(since.map(str::to_owned), &sessions, &decisions, &analyses);
        let turns: Vec<EventEnvelope> = self.many(
            "SELECT json FROM events WHERE type = 'coding-agent.turn-completed' AND occurred_at >= ?1 ORDER BY seq",
            params![since_s],
        )?;
        let adapter = |e: &EventEnvelope| {
            sessions
                .iter()
                .find(|s| Some(&s.id) == e.session_id.as_ref())
                .map(|s| s.agent.adapter.clone())
                .unwrap_or_else(|| e.source.id.clone())
        };
        let named: Vec<(String, &serde_json::Value)> = turns.iter().map(|e| (adapter(e), &e.payload)).collect();
        m.tokens = qa_domain::TokenMetrics::from_turns(named.iter().map(|(a, p)| (a.as_str(), *p)));
        Ok(m)
    }

    fn one<T: DeserializeOwned>(&self, sql: &str, p: impl rusqlite::Params) -> Result<Option<T>, StoreError> {
        self.with(|c| {
            let s: Option<String> = c.query_row(sql, p, |r| r.get(0)).optional()?;
            Ok(match s {
                Some(s) => Some(serde_json::from_str(&s)?),
                None => None,
            })
        })
    }

    fn many<T: DeserializeOwned>(&self, sql: &str, p: impl rusqlite::Params) -> Result<Vec<T>, StoreError> {
        self.with(|c| {
            let mut st = c.prepare(sql)?;
            let rows = st.query_map(p, |r| r.get::<_, String>(0))?;
            let mut out = vec![];
            for r in rows {
                out.push(serde_json::from_str(&r?)?);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn session() -> QualitySession {
        QualitySession {
            id: SessionId::generate(),
            repo_root: "/r".into(),
            candidate_root: "/r/wt".into(),
            agent: AgentBinding { adapter: "claude-code".into(), external_session_id: Some("ext1".into()) },
            isolation: IsolationStrategy::Worktree,
            enforcement: EnforcementMode::Strict,
            base_commit: "abc".into(),
            snapshot_ref: None,
            preexisting_dirty: vec![],
            prompt_hash: None,
            minimum_assurance: AssuranceLevel::IdeLocal,
            max_repair_loops: 5,
            repair_count: 0,
            state: SessionState::Active,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    #[test]
    fn sessions_round_trip_and_lookup() {
        let d = tempfile::tempdir().unwrap();
        let st = Store::open(&d.path().join("qa.db")).unwrap();
        let mut s = session();
        st.upsert_session(&s).unwrap();
        s.repair_count = 2;
        st.upsert_session(&s).unwrap();
        assert_eq!(st.get_session(&s.id).unwrap().unwrap().repair_count, 2);
        assert_eq!(st.find_by_external("claude-code", "ext1").unwrap().unwrap().id, s.id);
        assert_eq!(st.find_by_candidate_root("/r/wt").unwrap().unwrap().id, s.id);
        assert_eq!(st.list_non_terminal().unwrap().len(), 1);
    }

    #[test]
    fn events_are_idempotent() {
        let st = Store::in_memory().unwrap();
        let s = SessionId::generate();
        let e = EventEnvelope::new(
            EventType::TurnCompleted,
            EventSource { kind: "x".into(), id: "y".into(), version: None },
            serde_json::json!({}),
        )
        .with_session(s.clone());
        assert!(st.record_event(&e).unwrap());
        assert!(!st.record_event(&e).unwrap());
        assert_eq!(st.events_for(&s).unwrap().len(), 1);
    }

    #[test]
    fn reopen_keeps_data_and_migrations_are_idempotent() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("qa.db");
        let s = session();
        Store::open(&p).unwrap().upsert_session(&s).unwrap();
        assert!(Store::open(&p).unwrap().get_session(&s.id).unwrap().is_some());
    }

    #[test]
    fn metrics_cover_decisions_since_the_given_time() {
        let st = Store::in_memory().unwrap();
        let s = session();
        st.upsert_session(&s).unwrap();
        let d = |at: &str, outcome| GateDecision {
            id: DecisionId::generate(),
            session_id: s.id.clone(),
            snapshot_id: SnapshotId("x".into()),
            outcome,
            reasons: vec![],
            blocking_findings: vec![],
            evaluated_at: Timestamp(at.into()),
        };
        st.save_decision(&d("2026-01-01T00:00:00Z", GateOutcome::Fail)).unwrap();
        st.save_decision(&d("2026-12-01T00:00:00Z", GateOutcome::Fail)).unwrap();
        st.save_decision(&d("2026-12-02T00:00:00Z", GateOutcome::Pass)).unwrap();
        let all = st.metrics(None).unwrap();
        assert_eq!((all.verified_turns, all.auto_fixed_sessions, all.avg_repair_rounds), (3, 1, 2.0));
        assert_eq!(all.by_adapter["claude-code"].total(), 3);
        let recent = st.metrics(Some("2026-11-01T00:00:00Z")).unwrap();
        assert_eq!((recent.verified_turns, recent.avg_repair_rounds), (2, 1.0));
        assert_eq!(recent.sessions, 1);
    }

    #[test]
    fn retention_prunes_finished_sessions_only() {
        let st = Store::in_memory().unwrap();
        let old =
            |state: SessionState| QualitySession { state, updated_at: Timestamp("2026-01-01T00:00:00.000000000Z".into()), ..session() };
        let done = old(SessionState::Promoted);
        let running = old(SessionState::Remediating);
        let fresh = QualitySession { state: SessionState::Promoted, ..session() };
        for s in [&done, &running, &fresh] {
            st.upsert_session(s).unwrap();
            st.save_decision(&GateDecision {
                id: DecisionId::generate(),
                session_id: s.id.clone(),
                snapshot_id: SnapshotId("x".into()),
                outcome: GateOutcome::Pass,
                reasons: vec![],
                blocking_findings: vec![],
                evaluated_at: s.updated_at.clone(),
            })
            .unwrap();
            let mut e = EventEnvelope::new(
                EventType::GatePassed,
                EventSource { kind: "core".into(), id: "core".into(), version: None },
                serde_json::json!({}),
            );
            e.session_id = Some(s.id.clone());
            st.record_event(&e).unwrap();
        }
        let (s, d, e) = st.prune("2026-06-01T00:00:00.000000000Z").unwrap();
        assert_eq!((s, d, e), (1, 1, 1));
        assert!(st.get_session(&done.id).unwrap().is_none());
        assert!(st.get_session(&running.id).unwrap().is_some(), "an unfinished session is kept");
        assert!(st.get_session(&fresh.id).unwrap().is_some());
        assert!(st.events_for(&done.id).unwrap().is_empty());
        assert_eq!(st.decisions_since(None).unwrap().len(), 2);
    }
}
