//! SonarQube for IDE bridge provider (MVP §5, platform §6 "Sonar Quality Agent").
//!
//! Resmi SonarQube MCP Server'ı (Java / Docker) bir alt süreç olarak başlatır,
//! stdio üzerinden MCP istemcisi olarak bağlanır ve `analyze_file_list`
//! aracıyla değişen dosyaları IDE'deki SonarQube for IDE'ye analiz ettirir.
//! Core bu crate'i yalnızca `AnalyzerProvider` trait'i üzerinden görür; ana
//! üründe server/cloud analizi yapan bir provider aynı trait ile eklenir.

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
        Self { cfg, clients: Mutex::new(HashMap::new()) }
    }

    pub fn config(&self) -> &SonarProviderConfig {
        &self.cfg
    }

    async fn resolve_port(&self, root: Option<&Path>) -> Result<u16, ProviderError> {
        if let Some(p) = self.cfg.ide_port {
            return Ok(p);
        }
        let found = discovery::discover().await;
        let ws = root.and_then(workspace_name);
        match discovery::choose(&found, ws.as_deref()) {
            discovery::PortChoice::Chosen(i) => Ok(i.port),
            discovery::PortChoice::None => {
                Err(ProviderError::Unavailable("SonarQube for IDE is not running in any IDE (no port in 64120-64130)".into()))
            }
            discovery::PortChoice::Ambiguous(all) => Err(ProviderError::Unavailable(format!(
                "several IDE windows run SonarQube for IDE (ports {:?}); set sonar.ideBridgePort",
                all.iter().map(|i| i.port).collect::<Vec<_>>()
            ))),
        }
    }

    /// MCP server sürecini başlatır. Token yalnızca ortamdan okunur.
    pub async fn connect(&self, port: u16) -> Result<Client, ProviderError> {
        let token = qa_ipc::secret(&self.cfg.token_env).ok_or_else(|| {
            ProviderError::Config(format!("Sonar token {} not found in environment or OS credential store", self.cfg.token_env))
        })?;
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

    async fn with_client<T, F>(&self, root: Option<&Path>, f: F) -> Result<T, ProviderError>
    where
        F: for<'a> FnOnce(&'a Client) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, ProviderError>> + Send + 'a>>,
    {
        let port = self.resolve_port(root).await?;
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
        self.with_client(root, |c| {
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
        self.with_client(root, move |c| {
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
        if qa_ipc::secret(&self.cfg.token_env).is_none() {
            return ProviderHealth::Unhealthy { reason: format!("{} not set", self.cfg.token_env) };
        }
        match self.resolve_port(None).await {
            Err(e) => ProviderHealth::Unhealthy { reason: e.to_string() },
            Ok(_) => ProviderHealth::Healthy,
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
            // Phase 0'da doğrulanacak (MVP §6.4): IDE açık buffer'ı mı diski mi okuyor?
            reads_disk_content: Tri::Unknown,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started = Timestamp::now();
        let root = PathBuf::from(&req.root);
        let abs: Vec<String> = req.files.iter().map(|f| root.join(f).to_string_lossy().into_owned()).collect();
        let res = self.call_raw(Some(&root), ANALYZE_TOOL, serde_json::json!({ ANALYZE_PARAM: abs })).await?;
        let texts: Vec<String> = res.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
        Ok(to_analysis_result(req, self.cfg.assurance, res.is_error.unwrap_or(false), res.structured_content.as_ref(), &texts, started))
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

    #[test]
    fn unmapped_issue_makes_result_incomplete() {
        let v = serde_json::json!({"issues": [{"ruleKey": "x:S1", "message": "m", "filePath": "/elsewhere/z.js"}]});
        let r = to_analysis_result(&req(), AssuranceLevel::IdeLocal, false, Some(&v), &[], Timestamp::now());
        assert!(!r.completed);
    }
}
