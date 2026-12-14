//! QualityAgent Control Plane (platform §3.1, §4; MVP §6–§10).
//!
//! Orchestrator; session yaşam döngüsünü, adapter olaylarını, doğrulama
//! hattını (change set → snapshot → provider'lar → baseline → gate), repair
//! loop'u, promotion/revert'i ve kesinti sonrası kurtarmayı yönetir.
//! Tüm kararlar `qa-gate`'in deterministik sonucuna dayanır; agent'ın kendi
//! "düzelttim" beyanı hiçbir yerde kanıt sayılmaz.

pub mod adapters;
pub mod ci;
pub mod ci_formats;
mod events;
pub mod guidance;
mod promote;
mod validate;
pub use validate::reasons_text;

use qa_audit::{Store, StoreError};
use qa_domain::*;
use qa_ipc::{CapabilitiesResponse, CreateSessionRequest, ProviderStatus, SessionView};
use qa_policy::{ModeResolution, PolicyError, PolicyLayer, ProjectConfig, QualityPolicy, resolve, resolve_mode};
use qa_provider::ProviderRegistry;
use qa_session::TransitionError;
use qa_workspace::{Git, GitError, PromotionError};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub use validate::Trigger;

pub const SESSIONS_DIR: &str = ".qualityagent/sessions";
pub const CANDIDATE_DIR: &str = "candidate";
pub const CANDIDATE_PATCH: &str = "candidate.patch";

#[derive(Debug, thiserror::Error)]
pub enum OrchestratorError {
    #[error("bulunamadı: {0}")]
    NotFound(String),
    #[error("git: {0}")]
    Git(#[from] GitError),
    #[error("depo: {0}")]
    Store(#[from] StoreError),
    #[error("konfigürasyon: {0}")]
    Config(String),
    #[error("policy: {0}")]
    Policy(#[from] PolicyError),
    #[error("durum: {0}")]
    Transition(#[from] TransitionError),
    #[error("promotion: {0}")]
    Promotion(#[from] PromotionError),
    #[error("izin verilmiyor: {0}")]
    Forbidden(String),
    #[error("G/Ç: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, OrchestratorError>;

pub struct Orchestrator {
    store: Arc<Store>,
    providers: ProviderRegistry,
    home: PathBuf,
    /// Enterprise / team policy katmanları (local modda boş).
    org_layers: Vec<PolicyLayer>,
    locks: std::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    analysis_timeout: Duration,
    /// Analiz süresi aşıldığında agent'a verilecek "bekle" turu sayısı üst sınırı.
    max_wait_rounds: u32,
    /// Audit'e yazılan olayların ayrıca iletildiği yer (webhook, SIEM dosyası).
    sink: Option<Arc<dyn EventSink>>,
}

/// Core olaylarının dışarıya iletilmesi. Çağrı olay işleme yolundadır: uygulama bekletmemelidir.
pub trait EventSink: Send + Sync {
    fn publish(&self, e: &EventEnvelope);
}

impl Orchestrator {
    pub fn new(store: Arc<Store>, providers: ProviderRegistry, home: PathBuf) -> Self {
        Self {
            store,
            providers,
            home,
            org_layers: vec![],
            locks: Default::default(),
            analysis_timeout: Duration::from_secs(240),
            max_wait_rounds: 3,
            sink: None,
        }
    }

    pub fn with_org_layers(mut self, layers: Vec<PolicyLayer>) -> Self {
        self.org_layers = layers;
        self
    }

    pub fn with_analysis_timeout(mut self, d: Duration) -> Self {
        self.analysis_timeout = d;
        self
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    pub fn providers(&self) -> &ProviderRegistry {
        &self.providers
    }

    /// Global doğrulayıcılar ile deponun `validators` listesi. Depo doğrulayıcıları yerleşik
    /// bir kimliği (ör. `secrets`) ezemez.
    /// `root` verilmezse plugin doğrulayıcıları çözülmez (yalnızca kimlikler gerektiğinde).
    pub fn providers_with(&self, cfg: &ProjectConfig, root: Option<&Path>) -> ProviderRegistry {
        let trust = self.plugin_trust(cfg);
        with_validators(&self.providers, cfg, self.analysis_timeout, &trust, root)
    }

    /// Kurulu plugin'ler (`<home>/plugins`) ve policy'deki güvenilen anahtarlar.
    pub fn plugin_trust(&self, cfg: &ProjectConfig) -> PluginTrust {
        let mut layers = self.org_layers.clone();
        layers.push(cfg.to_layer());
        match resolve(&layers) {
            Ok(p) => PluginTrust::from_policy(self.home.join("plugins"), &p),
            Err(_) => PluginTrust { dir: self.home.join("plugins"), ..Default::default() },
        }
    }

    /// Oturumun depo konfigürasyonu: oturum açılırken, agent çalışmadan önce sabitlenen kopya.
    /// Agent oturum sırasında `.qualityagent/config.yaml`'ı değiştirse de (snapshot-revert'te
    /// doğrudan depo kökünde çalışır) kendi gate'ini gevşetemez.
    pub fn session_config(&self, s: &QualitySession) -> Result<ProjectConfig> {
        if let Some(c) = self.store.get_kv::<ProjectConfig>(&s.id, SESSION_CONFIG_KEY)? {
            return Ok(c);
        }
        ProjectConfig::load(Path::new(&s.repo_root)).map_err(|e| OrchestratorError::Config(e.to_string()))
    }

    pub fn session_policy(&self, s: &QualitySession) -> Result<QualityPolicy> {
        let cfg = self.session_config(s)?;
        self.policy_with(&cfg)
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// Aynı oturum için tek bir doğrulama çalışır (MVP §16/9).
    fn session_lock(&self, id: &SessionId) -> Arc<tokio::sync::Mutex<()>> {
        let mut m = self.locks.lock().unwrap_or_else(|p| p.into_inner());
        m.entry(id.0.clone()).or_default().clone()
    }

    /// Kurum ve kullanıcı katmanları + verilen depo konfigürasyonu.
    pub fn policy_with(&self, cfg: &ProjectConfig) -> Result<QualityPolicy> {
        let mut layers = self.org_layers.clone();
        layers.push(cfg.to_layer());
        let mut p = resolve(&layers)?;
        if p.required_providers.is_empty() {
            p.required_providers = self.providers_with(cfg, None).ids();
        }
        Ok(p)
    }

    pub fn policy_for(&self, repo_root: &Path) -> Result<QualityPolicy> {
        let cfg = ProjectConfig::load(repo_root).map_err(|e| OrchestratorError::Config(e.to_string()))?;
        self.policy_with(&cfg)
    }

    pub fn mode_for(&self, s: &QualitySession, policy: &QualityPolicy) -> ModeResolution {
        resolve_mode(policy.requested_mode, &adapters::descriptor(&s.agent.adapter).capabilities, s.isolation)
    }

    pub fn session_dir(s: &QualitySession) -> PathBuf {
        Path::new(&s.repo_root).join(SESSIONS_DIR).join(s.id.as_str())
    }

    pub(crate) fn get(&self, id: &SessionId) -> Result<QualitySession> {
        self.store.get_session(id)?.ok_or_else(|| OrchestratorError::NotFound(id.to_string()))
    }

    pub(crate) fn save(&self, s: &QualitySession) -> Result<()> {
        self.store.upsert_session(s)?;
        let dir = Self::session_dir(s);
        if std::fs::create_dir_all(&dir).is_ok() {
            let _ = std::fs::write(dir.join("session.json"), serde_json::to_vec_pretty(s).unwrap_or_default());
        }
        Ok(())
    }

    pub fn with_event_sink(mut self, sink: Arc<dyn EventSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    pub(crate) fn emit(&self, s: Option<&SessionId>, t: EventType, payload: serde_json::Value) {
        let mut e = EventEnvelope::new(
            t,
            EventSource { kind: "core".into(), id: "qa-orchestrator".into(), version: Some(env!("CARGO_PKG_VERSION").into()) },
            payload,
        );
        e.session_id = s.cloned();
        if let Err(err) = self.store.record_event(&e) {
            tracing::warn!(%err, "audit event yazılamadı");
        }
        if let Some(sink) = &self.sink {
            sink.publish(&e);
        }
    }

    pub fn view(&self, id: &SessionId) -> Result<SessionView> {
        let s = self.get(id)?;
        let policy = self.session_policy(&s)?;
        let patch = Self::session_dir(&s).join(CANDIDATE_PATCH);
        Ok(SessionView {
            mode: self.mode_for(&s, &policy),
            latest_decision: self.store.latest_decision(id)?,
            candidate_patch: patch.exists().then(|| patch.to_string_lossy().into_owned()),
            policy,
            session: s,
        })
    }

    pub fn list(&self, limit: u32) -> Result<Vec<QualitySession>> {
        Ok(self.store.list_sessions(limit)?)
    }

    /// Yeni bir quality session açar (MVP §6.1).
    pub fn create_session(&self, req: &CreateSessionRequest) -> Result<SessionView> {
        let top = Git::new(&req.path).toplevel()?;
        // Özel agent kaydı: policy'nin izin vermediği adapter oturum açamaz.
        let cfg = ProjectConfig::load(&top).map_err(|e| OrchestratorError::Config(e.to_string()))?;
        let policy = self.policy_with(&cfg)?;
        if !policy.agent_allowed(&req.adapter) {
            return Err(OrchestratorError::Forbidden(format!(
                "agent adapter `{}` is not approved by the organization policy (allowedAgents: {})",
                req.adapter,
                policy.allowed_agents.join(", ")
            )));
        }
        // Önceki bir oturumun candidate worktree'sinde mi? O zaman aynı worktree'de yeni oturum.
        if let Some(prev) = self.store.find_by_candidate_root(&qa_workspace::path_key(&top))?
            && prev.isolation == IsolationStrategy::Worktree
            && prev.candidate_root != prev.repo_root
        {
            return self.new_session_in_existing_worktree(&prev, req);
        }
        let repo_root = top;
        ensure_local_exclude(&repo_root)?;
        let id = SessionId::generate();
        let isolation = req.isolation.unwrap_or_else(|| adapters::default_isolation(&req.adapter, false));
        let dir = repo_root.join(SESSIONS_DIR).join(id.as_str());
        std::fs::create_dir_all(&dir)?;

        let (candidate_root, base_commit, snapshot_ref, preexisting_dirty) = match isolation {
            IsolationStrategy::Worktree => {
                let cand = dir.join(CANDIDATE_DIR);
                let base = qa_workspace::create_candidate_worktree(&repo_root, &cand, id.as_str())?;
                // Agent hook'ları (repoda izlenmeyen .claude/.github dosyaları) candidate'a taşınmazsa
                // agent gate'siz çalışır.
                qa_workspace::provision_agent_hooks(&repo_root, &cand)?;
                (cand, base, None, vec![])
            }
            IsolationStrategy::SnapshotRevert => {
                let st = qa_workspace::begin_snapshot_revert(&repo_root, id.as_str())?;
                (repo_root.clone(), st.head, Some(st.snapshot_commit), st.preexisting_dirty)
            }
        };
        self.finish_create(id, &repo_root, &candidate_root, base_commit, snapshot_ref, preexisting_dirty, isolation, req)
    }

    fn new_session_in_existing_worktree(&self, prev: &QualitySession, req: &CreateSessionRequest) -> Result<SessionView> {
        let cand = PathBuf::from(&prev.candidate_root);
        let base = Git::new(&cand).head()?;
        self.finish_create(SessionId::generate(), Path::new(&prev.repo_root), &cand, base, None, vec![], IsolationStrategy::Worktree, req)
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_create(
        &self,
        id: SessionId,
        repo_root: &Path,
        candidate_root: &Path,
        base_commit: String,
        snapshot_ref: Option<String>,
        preexisting_dirty: Vec<String>,
        isolation: IsolationStrategy,
        req: &CreateSessionRequest,
    ) -> Result<SessionView> {
        let cfg = ProjectConfig::load(repo_root).map_err(|e| OrchestratorError::Config(e.to_string()))?;
        let policy = self.policy_with(&cfg)?;
        let now = Timestamp::now();
        let mut s = QualitySession {
            id,
            repo_root: qa_workspace::path_key(repo_root),
            candidate_root: qa_workspace::path_key(candidate_root),
            agent: AgentBinding {
                adapter: req.adapter.clone(),
                external_session_id: req.external_session_id.clone().map(ExternalSessionId),
            },
            isolation,
            enforcement: EnforcementMode::Advisory,
            base_commit,
            snapshot_ref,
            preexisting_dirty,
            prompt_hash: req.prompt_hash.clone(),
            minimum_assurance: policy.minimum_assurance,
            max_repair_loops: policy.max_repair_loops,
            repair_count: 0,
            state: SessionState::Created,
            created_at: now.clone(),
            updated_at: now,
        };
        let mode = self.mode_for(&s, &policy);
        s.enforcement = mode.effective;
        self.save(&s)?;
        self.store.put_kv(&s.id, SESSION_CONFIG_KEY, &cfg)?;
        self.emit(
            Some(&s.id),
            EventType::SessionCreated,
            serde_json::json!({
                "adapter": s.agent.adapter, "isolation": s.isolation, "enforcement": s.enforcement,
                "candidateRoot": s.candidate_root, "baseCommit": s.base_commit, "missingForStrict": mode.missing_for_strict,
            }),
        );
        tracing::info!(session = %s.id, adapter = %s.agent.adapter, mode = ?s.enforcement, "oturum açıldı");
        self.view(&s.id)
    }

    /// Daemon başlangıcında: yarım kalmış oturumlar INTERRUPTED olur (MVP §16/10),
    /// hook'ların Core'a ulaşamadığı durumlarda bıraktığı işaretler işlenir.
    pub fn recover(&self) -> Result<Vec<SessionId>> {
        let mut out = vec![];
        for mut s in self.store.list_non_terminal()? {
            if s.state != SessionState::Interrupted && qa_session::SessionMachine::transition(&mut s, SessionState::Interrupted).is_ok() {
                self.save(&s)?;
                self.emit(Some(&s.id), EventType::SessionInterrupted, serde_json::json!({"cause": "core-restart"}));
                out.push(s.id.clone());
            }
        }
        out.extend(self.process_pending_markers()?);
        Ok(out)
    }

    pub fn pending_dir(&self) -> PathBuf {
        self.home.join("pending")
    }

    fn process_pending_markers(&self) -> Result<Vec<SessionId>> {
        let mut out = vec![];
        let Ok(rd) = std::fs::read_dir(self.pending_dir()) else { return Ok(out) };
        for entry in rd.flatten() {
            let path = entry.path();
            let marker: Option<PendingMarker> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok());
            if let Some(m) = marker {
                let found = match &m.external_session_id {
                    Some(ext) => self.store.find_by_external(&m.adapter, ext)?,
                    None => None,
                }
                .or(Git::new(&m.cwd)
                    .toplevel()
                    .ok()
                    .and_then(|t| self.store.find_by_candidate_root(&qa_workspace::path_key(&t)).ok().flatten()));
                if let Some(mut s) = found
                    && !s.state.is_terminal()
                    && qa_session::SessionMachine::transition(&mut s, SessionState::Interrupted).is_ok()
                {
                    self.save(&s)?;
                    self.emit(
                        Some(&s.id),
                        EventType::SessionInterrupted,
                        serde_json::json!({"cause": "hook-could-not-reach-core", "marker": m}),
                    );
                    out.push(s.id.clone());
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        Ok(out)
    }

    pub async fn capabilities(&self) -> CapabilitiesResponse {
        let mut providers = vec![];
        for p in self.providers.all() {
            let d = p.descriptor();
            providers.push(ProviderStatus {
                id: d.id,
                display_name: d.display_name,
                tool: d.tool,
                health: p.health().await,
                capabilities: p.capabilities().await.ok(),
            });
        }
        CapabilitiesResponse { version: env!("CARGO_PKG_VERSION").into(), adapters: adapters::known_adapters(), providers }
    }
}

/// Hook'un Core'a ulaşamadığında bıraktığı kalıcı "doğrulanmadı" işareti (MVP §9.1.1).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingMarker {
    pub adapter: String,
    pub external_session_id: Option<String>,
    pub cwd: String,
    pub at: Timestamp,
}

/// QualityAgent'ın depoda tuttuğu çalışma zamanı dosyalarını ve agent hook dosyalarını,
/// kullanıcının dosyalarını değiştirmeden yerel exclude'a ekler. Hook dosyaları exclude'da olmazsa
/// session diff'ine girip promote'ta ana repoya uygulanır. `.qualityagent/config.yaml`,
/// `hotspots.json` gibi paylaşılan dosyalar commit'lenebilir kalır.
fn ensure_local_exclude(repo_root: &Path) -> Result<()> {
    /// Eski sürümlerin eklediği, bütün dizini dışlayan satır.
    const LEGACY: &str = ".qualityagent/";
    let git = Git::new(repo_root);
    let p = PathBuf::from(git.run(&["rev-parse", "--path-format=absolute", "--git-path", "info/exclude"])?.trim());
    let original = std::fs::read_to_string(&p).unwrap_or_default();
    let mut cur: String = original.lines().filter(|l| l.trim() != LEGACY).map(|l| format!("{l}\n")).collect();
    if original.lines().count() == cur.lines().count() {
        cur = original.clone();
    }
    let wanted: Vec<String> = [format!("/{SESSIONS_DIR}/"), format!("/{}", qa_ipc::gate_switch::SWITCH_FILE)]
        .into_iter()
        .chain(qa_workspace::AGENT_HOOK_FILES.iter().map(|f| format!("/{f}")))
        .collect();
    let missing: Vec<&String> = wanted.iter().filter(|w| !cur.lines().any(|l| l.trim() == w.as_str())).collect();
    if cur != original && missing.is_empty() {
        std::fs::write(&p, &cur)?;
    }
    if !missing.is_empty() {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut s = cur;
        if !s.is_empty() && !s.ends_with('\n') {
            s.push('\n');
        }
        for m in missing {
            s.push_str(m);
            s.push('\n');
        }
        std::fs::write(&p, s)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;

/// `rev` sürümündeki waiver dosyasından etkin waiver'lar. Dosya yoksa, okunamıyor ya da
/// ayrıştırılamıyorsa hiçbir waiver uygulanmaz (fail-closed).
pub fn waivers_at(repo_root: &Path, rev: &str, policy: &QualityPolicy) -> qa_policy::waivers::WaiverSet {
    use qa_policy::waivers::{self, WaiverSet};
    if !policy.allow_waivers {
        return WaiverSet::empty();
    }
    match qa_workspace::Git::new(repo_root).show_file(rev, waivers::WAIVERS_FILE) {
        Ok(Some(bytes)) => match waivers::parse(&String::from_utf8_lossy(&bytes)) {
            Ok(f) => WaiverSet::active(&f, &policy.waiver_rules(), waivers::today()),
            Err(e) => {
                tracing::warn!(%e, "waiver dosyası ayrıştırılamadı; waiver uygulanmadı");
                WaiverSet::empty()
            }
        },
        _ => WaiverSet::empty(),
    }
}

/// Proje düzeyindeki kontrollerin (build, test) provider kategorisi.
pub const PROJECT_CHECK: &str = "project-check";

const SESSION_CONFIG_KEY: &str = "project-config";

/// `base` provider'larına konfigürasyondaki depo doğrulayıcılarını ekler.
/// Doğrulayıcı plugin'lerinin yeri ve güvenilen imza anahtarları.
#[derive(Clone, Debug, Default)]
pub struct PluginTrust {
    pub dir: PathBuf,
    pub keys: Vec<String>,
    /// Kurum policy'sindeki MCP sunucusu ve LLM uç noktası izin listeleri (`agent-guard`).
    pub guard: qa_provider_agent_guard::AgentGuardConfig,
}

impl PluginTrust {
    pub fn from_policy(dir: PathBuf, p: &QualityPolicy) -> Self {
        Self {
            dir,
            keys: p.trusted_plugin_keys.clone(),
            guard: qa_provider_agent_guard::AgentGuardConfig {
                allowed_mcp_servers: p.allowed_mcp_servers.clone(),
                allowed_model_endpoints: p.allowed_model_endpoints.clone(),
            },
        }
    }
}

impl PluginTrust {
    /// `plugin:` doğrulayıcısını kurulu, imzalı plugin'in sandbox'lı komutuna çevirir.
    fn resolve(&self, v: &qa_policy::ValidatorConfig, root: &Path) -> anyhow::Result<qa_policy::ValidatorConfig> {
        let Some(name) = &v.plugin else { return Ok(v.clone()) };
        if !v.command.is_empty() {
            anyhow::bail!("validator {}: give either `plugin` or `command`", v.id);
        }
        let l = qa_plugin::launch(&self.dir, name, &self.keys, root)?;
        Ok(qa_policy::ValidatorConfig {
            command: l.argv,
            protocol: qa_policy::ValidatorProtocol::QualityAgentV1,
            env_allow: Some(l.env_allow),
            ..v.clone()
        })
    }
}

/// `base` provider'larına konfigürasyondaki depo doğrulayıcılarını ekler. `plugin:` doğrulayıcıları
/// `root` deposu için çözülür; çözülemeyen plugin her analizde hata verir (fail-closed).
pub fn with_validators(
    base: &ProviderRegistry,
    cfg: &ProjectConfig,
    timeout: std::time::Duration,
    plugins: &PluginTrust,
    root: Option<&Path>,
) -> ProviderRegistry {
    let mut reg = base.clone();
    // Agent'ın kendisini hedef alan değişiklikler her zaman denetlenir (ağ ve araç gerektirmez).
    reg.register(Arc::new(qa_provider_agent_guard::AgentGuardProvider::new(plugins.guard.clone())));
    for v in &cfg.validators {
        if reg.get(&v.id).is_some() {
            tracing::warn!(id = %v.id, "doğrulayıcı kimliği yerleşik bir provider'la çakışıyor; atlandı");
            continue;
        }
        let resolved = match root {
            Some(r) => plugins.resolve(v, r),
            None => Ok(v.clone()),
        };
        match resolved {
            Ok(v) => reg.register(Arc::new(qa_provider_command::CommandProvider::new(v).with_timeout(timeout))),
            Err(e) => reg.register(Arc::new(qa_plugin::Broken { id: v.id.clone(), reason: format!("{e:#}") })),
        }
    }
    if let Some(c) = &cfg.coverage {
        reg.register(Arc::new(qa_provider_coverage::CoverageProvider::new(c.clone()).with_timeout(timeout)));
    }
    if let Some(a) = cfg.architecture.as_ref().filter(|a| !a.rules.is_empty()) {
        reg.register(qa_provider_architecture::build(a));
    }
    if let Some(a) = cfg.api_compatibility.as_ref().filter(|a| !a.specs.is_empty()) {
        reg.register(qa_provider_api_compat::build(a));
    }
    if let Some(t) = &cfg.threat_model {
        reg.register(qa_provider_threat_model::build(t));
    }
    if let Some(m) = &cfg.migrations {
        reg.register(qa_provider_migrations::build(m));
    }
    if let Some(p) = &cfg.performance {
        reg.register(Arc::new(qa_provider_performance::PerformanceProvider::new(p.clone()).with_timeout(timeout)));
    }
    if let Some(o) = cfg.operations.as_ref().filter(|o| o.runbook.is_some() || o.slo.is_some()) {
        reg.register(Arc::new(qa_provider_operations::OperationsProvider::new(o.clone())));
    }
    if let Some(t) = cfg.test_requirement.as_ref().filter(|t| !t.sources.is_empty()) {
        reg.register(qa_provider_test_required::build(t));
    }
    if let Some(h) = &cfg.hotspots {
        reg.register(Arc::new(qa_provider_hotspots::HotspotsProvider::new(h.clone())));
    }
    if let Some(d) = &cfg.dependencies {
        reg.register(qa_provider_dependencies::build(d, timeout));
    }
    reg
}

/// `rev` sürümündeki depo konfigürasyonu (dosya yoksa varsayılan). CI, PR'ın kendisinin
/// değiştiremeyeceği birleşme tabanındaki konfigürasyonu bununla okur.
pub fn config_at(repo_root: &Path, rev: &str) -> Result<ProjectConfig> {
    let path = format!("{}/{}", qa_policy::CONFIG_DIR, qa_policy::CONFIG_FILE);
    match Git::new(repo_root).show_file(rev, &path)? {
        Some(bytes) => {
            ProjectConfig::parse(&String::from_utf8_lossy(&bytes)).map_err(|e| OrchestratorError::Config(format!("{path}@{rev}: {e}")))
        }
        None => Ok(ProjectConfig::default()),
    }
}
