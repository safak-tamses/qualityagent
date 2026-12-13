//! SonarQube for IDE bridge provider (MVP §5, platform §6 "Sonar Quality Agent").
//!
//! Resmi SonarQube MCP Server'ı (Java / Docker) bir alt süreç olarak başlatır,
//! stdio üzerinden MCP istemcisi olarak bağlanır ve `analyze_file_list`
//! aracıyla değişen dosyaları IDE'deki SonarQube for IDE'ye analiz ettirir.
//! Core bu crate'i yalnızca `AnalyzerProvider` trait'i üzerinden görür; ana
//! üründe server/cloud analizi yapan bir provider aynı trait ile eklenir.

pub mod buffer_sync;
pub mod discovery;
pub mod normalize;

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use rmcp::model::CallToolRequestParams;
use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
use rmcp::{RoleClient, ServiceExt, service::RunningService};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::sync::Mutex;

pub const PROVIDER_ID: &str = "sonarqube-ide";
pub const ANALYZE_TOOL: &str = "analyze_file_list";
pub const ANALYZE_PARAM: &str = "file_absolute_paths";
pub const TOGGLE_TOOL: &str = "toggle_automatic_analysis";
/// Token tanımlı değilken MCP Server'a verilen yer tutucu: yalnızca yerel IDE köprüsü analizi yapılır.
pub const IDE_ONLY_TOKEN: &str = "qualityagent-ide-only";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SonarProviderConfig {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Token'ın okunacağı ortam değişkeni (token asla config'e yazılmaz).
    pub token_env: String,
    /// `None` = otomatik keşif.
    pub ide_port: Option<u16>,
    /// IDE connected mode'daysa (SonarQube Server/Cloud bağlı) `IdeConnected`.
    pub assurance: AssuranceLevel,
    pub timeout_seconds: u64,
}

impl Default for SonarProviderConfig {
    fn default() -> Self {
        Self {
            command: "docker".into(),
            args: [
                "run",
                "-i",
                "--rm",
                "--init",
                "--pull=never",
                "-e",
                "SONARQUBE_TOKEN",
                "-e",
                "SONARQUBE_IDE_PORT",
                "-e",
                "SONARQUBE_TOOLSETS",
                "--add-host=host.docker.internal:host-gateway",
                "sonarsource/sonarqube-mcp",
            ]
            .map(String::from)
            .to_vec(),
            env: BTreeMap::new(),
            token_env: "SONARQUBE_TOKEN".into(),
            ide_port: None,
            assurance: AssuranceLevel::IdeLocal,
            timeout_seconds: 240,
        }
    }
}

type Client = RunningService<RoleClient, ()>;

pub struct SonarIdeProvider {
    cfg: SonarProviderConfig,
    /// IDE portu başına bir MCP bağlantısı (her VS Code penceresi ayrı port).
    clients: Mutex<HashMap<u16, Client>>,
    /// Workspace repo → seçilen IDE portu.
    ports: Mutex<HashMap<PathBuf, u16>>,
}

/// IDE'nin henüz tanımadığı dosyalar (Phase 0, gerçek ortam): SonarQube for IDE (VS Code) diskte yeni
/// oluşan dosyaları yalnızca `*.py` / yaml / txt / toml için izler; candidate worktree'deki ya da agent'ın
/// yazdığı JS/TS/Java... dosyaları editörde açılana kadar köprüye "not indexed" görünür. Daemon bu
/// listeyi `/v1/ide/open-requests` ile yayınlar; QualityAgent IDE eklentisi dosyayı kendi workspace'indeyse
/// arka planda açar (`openTextDocument`), provider analizi tekrarlar.
pub static IDE_OPEN_REQUESTS: std::sync::LazyLock<std::sync::Mutex<BTreeSet<String>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(BTreeSet::new()));

fn request_open(path: &str, on: bool) {
    let mut set = IDE_OPEN_REQUESTS.lock().unwrap_or_else(|p| p.into_inner());
    if on {
        set.insert(path.to_owned());
    } else {
        set.remove(path);
    }
}

/// Yeni dosya "not indexed" hatası için tekrar sayısı / aralığı (VS Code dosya izleyicisi gecikmesi;
/// Phase 0'da gerçek ortamda ~birkaç saniye ölçüldü).
const INDEX_RETRIES: usize = 8;
const INDEX_RETRY_DELAY: Duration = Duration::from_secs(2);
/// IDE buffer'ının diskle aynı olduğu onayı için en uzun bekleme (bkz. `buffer_sync`).
const BUFFER_SYNC_TIMEOUT_SECS: u64 = 15;

/// IDE'de açık workspace klasörü: `<repo>/.qualityagent/...` → `<repo>`, aksi halde kökün kendisi.
pub fn workspace_repo(root: &Path) -> PathBuf {
    let comps: Vec<_> = root.components().collect();
    match comps.iter().position(|c| c.as_os_str() == ".qualityagent") {
        Some(i) => comps[..i].iter().collect(),
        None => root.to_path_buf(),
    }
}

/// SonarQube for IDE, workspace'in `.gitignore` kurallarıyla yok sayılan dosyaları **sessizce**
/// atlar ve "0 bulgu" döner (Phase 0, gerçek ortam). Bu dosyalar analiz edilmiş sayılamaz.
/// `.git/info/exclude` köprü tarafından dikkate alınmaz; QualityAgent kendi klasörünü bu yolla gizler.
/// Döner: `files` içinden yok sayılanlar.
pub fn ide_ignored(root: &Path, files: &[String]) -> Vec<String> {
    let repo = workspace_repo(root);
    let Ok(prefix) = root.strip_prefix(&repo) else { return vec![] };
    let rels: Vec<(String, String)> = files.iter().map(|f| (f.clone(), prefix.join(f).to_string_lossy().replace('\\', "/"))).collect();
    if rels.is_empty() {
        return vec![];
    }
    // `info/exclude` (QualityAgent'ın kendi klasörünü gizlediği yer) üst dizini önceden eşleyip
    // `.gitignore` kurallarını gölgeler; bu yüzden kontrol, boş bir geçici git dizini ile yalnızca
    // çalışma ağacındaki `.gitignore` dosyaları (+ global excludesFile) üzerinden yapılır.
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let tmp =
        std::env::temp_dir().join(format!("qa-ignore-{}-{}", std::process::id(), SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let init = std::process::Command::new("git").args(["init", "-q", "--bare"]).arg(&tmp).output();
    if !init.is_ok_and(|o| o.status.success()) {
        return vec![];
    }
    let out = std::process::Command::new("git")
        .arg(format!("--git-dir={}", tmp.display()))
        .arg(format!("--work-tree={}", repo.display()))
        .current_dir(&repo)
        .args(["check-ignore", "-v", "--no-index", "--"])
        .args(rels.iter().map(|(_, r)| r.as_str()))
        .output();
    let _ = std::fs::remove_dir_all(&tmp);
    let Ok(out) = out else { return vec![] };
    let text = String::from_utf8_lossy(&out.stdout);
    let ignored: BTreeSet<&str> = text
        .lines()
        .filter_map(|l| {
            let (src, path) = l.split_once('\t')?;
            let mut parts = src.rsplitn(3, ':');
            let pattern = parts.next()?;
            let _line = parts.next()?;
            let source = parts.next()?;
            (!pattern.starts_with('!') && !source.ends_with("info/exclude")).then_some(path)
        })
        .collect();
    rels.into_iter().filter(|(_, r)| ignored.contains(r.as_str())).map(|(f, _)| f).collect()
}

/// Bir analiz kökünden IDE'de açık workspace adını tahmin eder:
/// `<repo>/.qualityagent/sessions/<id>/candidate` → `<repo>` adı.
pub fn workspace_name(root: &Path) -> Option<String> {
    let comps: Vec<_> = root.components().collect();
    let idx = comps.iter().position(|c| c.as_os_str() == ".qualityagent");
    let repo: PathBuf = match idx {
        Some(i) => comps[..i].iter().collect(),
        None => root.to_path_buf(),
    };
    repo.file_name().map(|n| n.to_string_lossy().into_owned())
}

impl SonarIdeProvider {
    pub fn new(cfg: SonarProviderConfig) -> Self {
        Self { cfg, clients: Mutex::new(HashMap::new()), ports: Mutex::new(HashMap::new()) }
    }

    pub fn config(&self) -> &SonarProviderConfig {
        &self.cfg
    }

    /// `probe`: pencereyi belirlemek için kullanılacak mutlak dosya yolu (birden fazla IDE
    /// penceresi açıksa, dosyayı kendi workspace'inde tanıyan pencere seçilir).
    async fn resolve_port(&self, root: Option<&Path>, probe: Option<&str>) -> Result<u16, ProviderError> {
        if let Some(p) = self.cfg.ide_port {
            return Ok(p);
        }
        let key = root.map(workspace_repo);
        if let Some(k) = &key {
            let cached = self.ports.lock().await.get(k).copied();
            if let Some(p) = cached {
                if discovery::is_alive(p).await {
                    return Ok(p);
                }
                // Pencere kapandı/yeniden açıldı: port değişmiş olabilir. Eski MCP süreci eski porta
                // bağlı başlatıldığı için o da atılır; aşağıda yeniden keşfedilir.
                self.forget_port(p, Some(k)).await;
            }
        }
        let found = discovery::discover().await;
        let ws = root.and_then(workspace_name);
        let port = match discovery::choose(&found, ws.as_deref()) {
            discovery::PortChoice::Chosen(i) => i.port,
            discovery::PortChoice::None => {
                return Err(ProviderError::Unavailable("SonarQube for IDE is not running in any IDE (no port in 64120-64130)".into()));
            }
            discovery::PortChoice::Ambiguous(all) => {
                let mut hit = None;
                if let Some(f) = probe {
                    // Yeni dosyalar VS Code dosya izleyicisi bildirene kadar tanınmaz: kısa tekrar.
                    'outer: for _ in 0..INDEX_RETRIES {
                        for i in &all {
                            if discovery::accepts_file(i.port, f, Duration::from_secs(self.cfg.timeout_seconds)).await {
                                hit = Some(i.port);
                                break 'outer;
                            }
                        }
                        request_open(f, true);
                        tokio::time::sleep(INDEX_RETRY_DELAY).await;
                    }
                    request_open(f, false);
                }
                hit.ok_or_else(|| {
                    ProviderError::Unavailable(format!(
                        "several IDE windows run SonarQube for IDE (ports {:?}) and none has this workspace open; open it in VS Code or set sonar.ideBridgePort",
                        all.iter().map(|i| i.port).collect::<Vec<_>>()
                    ))
                })?
            }
        };
        if let Some(k) = key {
            self.ports.lock().await.insert(k, port);
        }
        Ok(port)
    }

    /// Bir portu ve ona bağlı MCP istemcisini unutur (bir sonraki analizde yeniden keşif yapılır).
    async fn forget_port(&self, port: u16, key: Option<&PathBuf>) {
        {
            let mut ports = self.ports.lock().await;
            match key {
                Some(k) => {
                    ports.remove(k);
                }
                None => ports.retain(|_, p| *p != port),
            }
        }
        if let Some(c) = self.clients.lock().await.remove(&port) {
            let _ = c.cancel().await;
        }
    }

    /// Analiz hata ile bittiyse bu workspace'in önbellekteki portunu bırakır.
    async fn forget_workspace(&self, root: &Path) {
        let k = workspace_repo(root);
        let cached = self.ports.lock().await.get(&k).copied();
        if let Some(p) = cached {
            self.forget_port(p, Some(&k)).await;
        }
    }

    /// MCP server sürecini başlatır. Token yalnızca ortamdan okunur.
    pub async fn connect(&self, port: u16) -> Result<Client, ProviderError> {
        // Analiz yerel SonarQube for IDE köprüsünde yapılır; MCP Server yalnızca değişkenin varlığını
        // ister (Phase 0, gerçek ortam). Token varsa (connected mode) o kullanılır.
        let token = qa_ipc::secret(&self.cfg.token_env).unwrap_or_else(|| IDE_ONLY_TOKEN.to_owned());
        let env = self.cfg.env.clone();
        let cmd = tokio::process::Command::new(&self.cfg.command).configure(|c| {
            c.args(&self.cfg.args);
            c.envs(&env);
            c.env("SONARQUBE_TOKEN", &token);
            c.env("SONARQUBE_IDE_PORT", port.to_string());
            // Jar modunda zorunlu (Docker imajı kendisi ayarlar): sunucunun yerel deposu.
            if !env.contains_key("STORAGE_PATH") {
                c.env("STORAGE_PATH", qa_ipc::home_dir().join("sonar-mcp-storage"));
            }
            c.env_remove("SONARQUBE_TOOLSETS");
            c.env("SONARQUBE_TOOLSETS", env.get("SONARQUBE_TOOLSETS").map(String::as_str).unwrap_or("analysis"));
            c.stderr(std::process::Stdio::null());
        });
        let transport =
            TokioChildProcess::new(cmd).map_err(|e| ProviderError::Unavailable(format!("cannot start {}: {e}", self.cfg.command)))?;
        tokio::time::timeout(Duration::from_secs(60), ().serve(transport))
            .await
            .map_err(|_| ProviderError::Timeout(60))?
            .map_err(|e| ProviderError::Unavailable(format!("MCP handshake failed: {e}")))
    }

    async fn with_client<T, F>(&self, root: Option<&Path>, probe: Option<&str>, f: F) -> Result<T, ProviderError>
    where
        F: for<'a> FnOnce(&'a Client) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, ProviderError>> + Send + 'a>>,
    {
        let port = self.resolve_port(root, probe).await?;
        let mut clients = self.clients.lock().await;
        if let std::collections::hash_map::Entry::Vacant(e) = clients.entry(port) {
            e.insert(self.connect(port).await?);
        }
        let client = clients.get(&port).ok_or_else(|| ProviderError::Unavailable("client lost".into()))?;
        let r = f(client).await;
        if matches!(r, Err(ProviderError::Unavailable(_) | ProviderError::Protocol(_))) {
            // Bağlantı bozulmuş olabilir: bir sonraki çağrıda yeniden kur.
            if let Some(c) = clients.remove(&port) {
                let _ = c.cancel().await;
            }
        }
        r
    }

    pub async fn tool_names(&self, root: Option<&Path>) -> Result<Vec<String>, ProviderError> {
        self.with_client(root, None, |c| {
            Box::pin(async move {
                let tools = c.list_all_tools().await.map_err(|e| ProviderError::Protocol(e.to_string()))?;
                Ok(tools.into_iter().map(|t| t.name.to_string()).collect())
            })
        })
        .await
    }

    /// Ham MCP çağrısı (Phase 0 spike aracı çıktıyı olduğu gibi döker).
    pub async fn call_raw(
        &self,
        root: Option<&Path>,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<rmcp::model::CallToolResult, ProviderError> {
        let tool = tool.to_owned();
        let obj = args.as_object().cloned().unwrap_or_default();
        let secs = self.cfg.timeout_seconds;
        let probe = obj.get(ANALYZE_PARAM).and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_str()).map(str::to_owned);
        self.with_client(root, probe.as_deref(), move |c| {
            Box::pin(async move {
                let call = c.call_tool(CallToolRequestParams::new(tool).with_arguments(obj));
                tokio::time::timeout(Duration::from_secs(secs), call)
                    .await
                    .map_err(|_| ProviderError::Timeout(secs))?
                    .map_err(|e| ProviderError::Protocol(e.to_string()))
            })
        })
        .await
    }
}

/// MCP sonucunu domain `AnalysisResult`'a çevirir (testlenebilir saf fonksiyon).
pub fn to_analysis_result(
    req: &AnalysisRequest,
    assurance: AssuranceLevel,
    is_error: bool,
    structured: Option<&serde_json::Value>,
    texts: &[String],
    started_at: Timestamp,
) -> AnalysisResult {
    let root = Path::new(&req.root);
    let abs: Vec<String> = req.files.iter().map(|f| root.join(f).to_string_lossy().into_owned()).collect();
    let n = normalize::normalize(structured, texts, &abs);
    let raw = serde_json::json!({"isError": is_error, "structuredContent": structured, "text": texts});
    let completed = !is_error && n.recognized;
    let mut findings = vec![];
    let mut unmapped = 0usize;
    for i in n.issues {
        let path = match i.path.as_deref() {
            Some(p) => normalize::relativize(p, root, &req.files),
            None if req.files.len() == 1 => req.files.first().cloned(),
            None => None,
        };
        let Some(path) = path else {
            unmapped += 1;
            continue;
        };
        findings.push(Finding {
            id: String::new(),
            source: FindingSource { provider: PROVIDER_ID.into(), tool: "sonarqube-for-ide".into(), engine_version: None, rule_id: i.rule },
            category: i.category,
            severity: i.severity,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: false,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path, start_line: i.start_line, end_line: i.end_line },
            message: i.message,
            snapshot_id: Some(req.snapshot_id.clone()),
            provider_issue_id: i.key,
            remediation: RemediationHint::default(),
            raw: Some(i.raw),
        });
    }
    let mut skipped = vec![];
    if !completed {
        for f in &req.files {
            skipped.push(SkippedFile {
                path: f.clone(),
                reason: if is_error { "analyzer error".into() } else { "unrecognized analyzer output".into() },
                not_applicable: false,
            });
        }
    }
    let skipped_set: BTreeSet<&str> = skipped.iter().map(|s| s.path.as_str()).collect();
    AnalysisResult {
        analysis_id: AnalysisId::generate(),
        provider_id: PROVIDER_ID.into(),
        assurance_level: assurance,
        snapshot_id: req.snapshot_id.clone(),
        analyzed_files: req.files.iter().filter(|f| !skipped_set.contains(f.as_str())).cloned().collect(),
        skipped_files: skipped,
        findings,
        // Dosyaya eşlenemeyen bulgu varsa sonuç eksik sayılır (fail-closed).
        completed: completed && unmapped == 0,
        started_at,
        finished_at: Timestamp::now(),
        raw: Some(raw),
    }
}

/// Dosya başına sonuçları tek `AnalysisResult`'ta birleştirir; biri eksikse bütünü eksiktir.
fn merge_results(req: &AnalysisRequest, assurance: AssuranceLevel, parts: Vec<AnalysisResult>, started: Timestamp) -> AnalysisResult {
    let mut out = AnalysisResult {
        analysis_id: AnalysisId::generate(),
        provider_id: PROVIDER_ID.into(),
        assurance_level: assurance,
        snapshot_id: req.snapshot_id.clone(),
        analyzed_files: vec![],
        skipped_files: vec![],
        findings: vec![],
        completed: true,
        started_at: started,
        finished_at: Timestamp::now(),
        raw: None,
    };
    let mut raws = vec![];
    for p in parts {
        out.analyzed_files.extend(p.analyzed_files);
        out.skipped_files.extend(p.skipped_files);
        out.findings.extend(p.findings);
        out.completed &= p.completed;
        raws.extend(p.raw);
    }
    out.raw = Some(serde_json::Value::Array(raws));
    out
}

/// IDE'nin sessizce atladığı (gitignore'lu) dosyalar analiz edilmemiş sayılır → sonuç eksik (fail-closed).
fn mark_ignored(result: &mut AnalysisResult, ignored: &[String]) {
    if ignored.is_empty() {
        return;
    }
    for f in ignored {
        result.skipped_files.push(SkippedFile {
            path: f.clone(),
            reason: "ignored by the workspace .gitignore; SonarQube for IDE skips it silently".into(),
            not_applicable: false,
        });
    }
    result.completed = false;
}

#[async_trait]
impl AnalyzerProvider for SonarIdeProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "SonarQube for IDE".into(),
            tool: "sonarqube".into(),
            category: "code-quality".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        // Birden fazla pencere sağlıklıdır; doğru pencere analiz sırasında dosyayla seçilir.
        match self.cfg.ide_port {
            Some(_) => ProviderHealth::Healthy,
            None if discovery::discover().await.is_empty() => {
                ProviderHealth::Unhealthy { reason: "SonarQube for IDE is not running in any IDE (no port in 64120-64130)".into() }
            }
            None => ProviderHealth::Healthy,
        }
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["*".into()],
            assurance_level: self.cfg.assurance,
            // Phase 0 (gerçek ortam, 2026-12-08): köprü açık editör BUFFER'ını analiz eder, diski değil
            // (kaydedilmemiş `eval` bulundu, disk temizdi). Bu yüzden dirty-buffer engeli (AT-22) zorunludur.
            reads_disk_content: Tri::False,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started = Timestamp::now();
        let root = PathBuf::from(&req.root);
        let ignored = ide_ignored(&root, &req.files);
        let sub = AnalysisRequest { files: req.files.iter().filter(|f| !ignored.contains(f)).cloned().collect(), ..req.clone() };
        // Köprü, tanımadığı dosyaları çoklu istekte SESSİZCE atlar (Phase 0, gerçek ortam): bu yüzden
        // her dosya ayrı istenir; tanınmayan dosya hata döner ve analiz edilmemiş sayılır.
        let mut parts = vec![];
        for f in &sub.files {
            let one = AnalysisRequest { files: vec![f.clone()], ..sub.clone() };
            let abs = root.join(f).to_string_lossy().into_owned();
            let mut attempt = 0;
            let part = loop {
                // Köprü açık belgenin BUFFER'ını analiz eder: buffer diskle aynı olmadan analiz kanıt sayılmaz.
                if let Some(sha) = buffer_sync::file_sha256(Path::new(&abs)) {
                    let wait = Duration::from_secs(self.cfg.timeout_seconds.min(BUFFER_SYNC_TIMEOUT_SECS));
                    if buffer_sync::await_in_sync(Path::new(&abs), &sha, wait).await == buffer_sync::Outcome::NotInSync {
                        request_open(&abs, false);
                        let msg = format!("IDE buffer of {f} differs from disk (unsaved or not reloaded yet); not analyzed");
                        break to_analysis_result(&one, self.cfg.assurance, true, None, &[msg], started.clone());
                    }
                }
                let res = self.call_raw(Some(&root), ANALYZE_TOOL, serde_json::json!({ ANALYZE_PARAM: [abs.clone()] })).await;
                let res = match res {
                    Ok(r) => r,
                    Err(e) => {
                        request_open(&abs, false);
                        return Err(e);
                    }
                };
                let is_error = res.is_error.unwrap_or(false);
                attempt += 1;
                if is_error && attempt < INDEX_RETRIES {
                    // Büyük olasılıkla IDE dosyayı henüz tanımıyor: eklentiden açmasını iste, bekle.
                    request_open(&abs, true);
                    tokio::time::sleep(INDEX_RETRY_DELAY).await;
                    continue;
                }
                request_open(&abs, false);
                let texts: Vec<String> = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
                break to_analysis_result(&one, self.cfg.assurance, is_error, res.structured_content.as_ref(), &texts, started.clone());
            };
            parts.push(part);
        }
        let mut result = merge_results(&sub, self.cfg.assurance, parts, started);
        mark_ignored(&mut result, &ignored);
        if !result.completed && self.cfg.ide_port.is_none() {
            // Örn. "SonarQube for IDE availability check failed": bir sonraki turda doğru pencere yeniden aranır.
            self.forget_workspace(&root).await;
        }
        Ok(result)
    }

    async fn shutdown(&self) {
        let mut clients = self.clients.lock().await;
        for (_, c) in clients.drain() {
            let _ = c.cancel().await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn req() -> AnalysisRequest {
        AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("sha256:x".into()),
            root: "/repo/.qualityagent/sessions/qs_1/candidate".into(),
            files: vec!["src/a.js".into(), "b.js".into()],
            base_ref: None,
        }
    }

    #[test]
    fn workspace_name_from_candidate_root() {
        assert_eq!(workspace_name(Path::new("/w/billing-api/.qualityagent/sessions/qs_1/candidate")).as_deref(), Some("billing-api"));
        assert_eq!(workspace_name(Path::new("/w/web-ui")).as_deref(), Some("web-ui"));
    }

    #[test]
    fn mcp_result_maps_to_findings() {
        let v = serde_json::json!({"files": [{"filePath": "/repo/.qualityagent/sessions/qs_1/candidate/src/a.js",
            "issues": [{"ruleKey": "javascript:S1523", "message": "eval", "textRange": {"startLine": 2}, "severity": "CRITICAL"}]}]});
        let r = to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, Some(&v), &[], Timestamp::now());
        assert!(r.completed);
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].location.path, "src/a.js");
        assert_eq!(r.analyzed_files.len(), 2);
    }

    #[test]
    fn error_or_unknown_output_is_incomplete() {
        let r = to_analysis_result(&req(), AssuranceLevel::IdeLocal, true, None, &["boom".into()], Timestamp::now());
        assert!(!r.completed);
        assert_eq!(r.skipped_files.len(), 2);
        let r = to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, None, &["???".into()], Timestamp::now());
        assert!(!r.completed);
    }

    fn git(dir: &Path, args: &[&str]) {
        assert!(std::process::Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
    }

    /// Phase 0 (gerçek SonarQube for IDE): `.gitignore`'lu dosyalar sessizce 0 bulgu döner,
    /// `.git/info/exclude` ise dikkate alınmaz.
    #[test]
    fn gitignored_candidate_files_are_detected_but_info_exclude_is_not() {
        let t = std::env::temp_dir().join(format!("qa-ign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join(".qualityagent/sessions/qs_1/candidate/src")).unwrap();
        git(&t, &["init", "-q"]);
        let cand = t.join(".qualityagent/sessions/qs_1/candidate");
        let files = vec!["src/a.js".to_string(), "gen/out.js".to_string()];
        std::fs::write(t.join(".git/info/exclude"), ".qualityagent/\n").unwrap();
        assert!(ide_ignored(&cand, &files).is_empty(), "info/exclude is not honored by the IDE");
        std::fs::write(t.join(".gitignore"), "gen/\n").unwrap();
        assert_eq!(ide_ignored(&cand, &files), vec!["gen/out.js".to_string()]);
        std::fs::write(t.join(".gitignore"), ".qualityagent/\n").unwrap();
        assert_eq!(ide_ignored(&cand, &files).len(), 2);
        let mut r =
            to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, Some(&serde_json::json!({"findings": []})), &[], Timestamp::now());
        assert!(r.completed);
        mark_ignored(&mut r, &["b.js".to_string()]);
        let ok =
            to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, Some(&serde_json::json!({"findings": []})), &[], Timestamp::now());
        let bad = to_analysis_result(&req(), AssuranceLevel::IdeLocal, true, None, &["x".into()], Timestamp::now());
        let m = merge_results(&req(), AssuranceLevel::IdeLocal, vec![ok, bad], Timestamp::now());
        assert!(!m.completed, "one unanalyzed file makes the whole result incomplete");
        assert!(!r.completed);
        let _ = std::fs::remove_dir_all(&t);
    }

    #[test]
    fn unmapped_issue_makes_result_incomplete() {
        let v = serde_json::json!({"issues": [{"ruleKey": "x:S1", "message": "m", "filePath": "/elsewhere/z.js"}]});
        let r = to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, Some(&v), &[], Timestamp::now());
        assert!(!r.completed);
    }
}
