//! Komut tabanlı doğrulayıcılar ve provider SDK'sı (platform §6.3 Build/Unit Test agent'ları, §25 SDK).
//!
//! Deponun `.qualityagent/config.yaml` dosyasındaki `validators` listesinden oluşturulur:
//!
//! - **`exit-code`** (varsayılan): proje düzeyinde bir komut (`npm run build`, `cargo test`…).
//!   Sıfır dışı çıkış, proje kapsamlı tek bir engelleyen bulgu üretir. Proje düzeyindeki bulgu
//!   baseline'a göre değil, "şimdi geçmeli" kuralıyla değerlendirilir (bkz. `qa_findings`);
//!   taban zaten kırıksa waiver ile kabul edilebilir.
//! - **`qualityagent-v1`**: harici doğrulayıcı sözleşmesi. Komut stdin'den bir JSON istek alır,
//!   stdout'a JSON sonuç yazar ([`Request`], [`Response`]). Herhangi bir dilde yazılabilir.
//! - **`sarif`**: SARIF 2.1.0 üreten herhangi bir araç (Fortify, CodeQL, Checkmarx, Snyk, ZAP…).
//!   Komut raporu stdout'a ya da `report` dosyasına yazar; sonuçlar değişen dosyalara süzülür.
//! - **`mcp`**: harici MCP sunucusu. `command` sunucuyu stdio ile başlatır; `tool` aracı
//!   [`Request`] alanlarıyla (ve `arguments` ile) çağrılır. Araç [`Response`]'u
//!   `structuredContent` olarak ya da JSON metin içerik olarak döndürür.
//!
//! Komutlar analiz edilen kökte (candidate) çalışır, kabuk kullanılmaz (`command` bir argüman
//! listesidir); zaman sınırını orchestrator uygular ve zaman aşımında süreç öldürülür.

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Proje kapsamlı bulguların yolu (dosyaya bağlı olmayan, ör. derleme hatası).
pub use qa_domain::PROJECT_SCOPE;
pub const PROTOCOL: &str = "qualityagent-provider/v1";

pub use qa_policy::{ValidatorConfig, ValidatorProtocol as Protocol};

/// `qualityagent-v1` isteği (stdin).
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Request {
    pub protocol: String,
    /// Analiz edilecek kök (mutlak yol); komut da burada çalışır.
    pub root: String,
    /// Köke göre değişen dosyalar.
    pub files: Vec<String>,
    pub snapshot_id: String,
}

/// `qualityagent-v1` yanıtı (stdout).
#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// `false`: analiz tamamlanmadı (gate UNKNOWN verir).
    #[serde(default = "yes")]
    pub completed: bool,
    /// Analiz edilen dosyalar. Verilmezse istekteki bütün dosyalar analiz edilmiş sayılır.
    #[serde(default)]
    pub analyzed_files: Option<Vec<String>>,
    #[serde(default)]
    pub skipped_files: Vec<SkippedFile>,
    #[serde(default)]
    pub findings: Vec<ResponseFinding>,
    #[serde(default)]
    pub tool_version: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResponseFinding {
    pub rule_id: String,
    pub message: String,
    /// Köke göre yol; proje kapsamlı bulgu için `.`.
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
    #[serde(default = "default_resp_severity")]
    pub severity: Severity,
    #[serde(default = "default_resp_category")]
    pub category: FindingCategory,
    /// Agent'a verilecek düzeltme ipucu.
    #[serde(default)]
    pub remediation: Option<String>,
}

fn default_resp_severity() -> Severity {
    Severity::Major
}
fn default_resp_category() -> FindingCategory {
    FindingCategory::CodeQuality
}

pub struct CommandProvider {
    cfg: ValidatorConfig,
    timeout: Option<Duration>,
}

impl CommandProvider {
    pub fn new(cfg: ValidatorConfig) -> Self {
        Self { cfg, timeout: None }
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = Some(t);
        self
    }

    fn program(&self) -> Option<PathBuf> {
        let p = self.cfg.command.first()?;
        let path = Path::new(p);
        if path.components().count() > 1 {
            // Göreli yol (./tools/x) köke göre çözülür; analiz anında kontrol edilir.
            return Some(path.to_owned());
        }
        find_on_path(p)
    }

    fn applies_to(&self, files: &[String]) -> bool {
        self.cfg.when_changed.is_empty()
            || files.iter().any(|f| {
                let ext = Path::new(f).extension().and_then(|e| e.to_str()).unwrap_or("");
                self.cfg.when_changed.iter().any(|w| w.trim_start_matches('.').eq_ignore_ascii_case(ext))
            })
    }

    fn finding(&self, req: &AnalysisRequest, rule: String, path: String, line: Option<u32>, end: Option<u32>) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: self.cfg.id.clone(), tool: self.tool(), engine_version: None, rule_id: rule },
            category: self.cfg.category.clone(),
            severity: self.cfg.severity,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: false,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path, start_line: line, end_line: end },
            message: String::new(),
            snapshot_id: Some(req.snapshot_id.clone()),
            provider_issue_id: None,
            remediation: RemediationHint { allowed: true, scope: "finding-location-and-required-dependencies".into(), guidance: None },
            raw: None,
        }
    }

    fn tool(&self) -> String {
        self.cfg
            .command
            .first()
            .map(|c| Path::new(c).file_name().map_or(c.clone(), |n| n.to_string_lossy().into_owned()))
            .unwrap_or_default()
    }

    async fn exec(&self, root: &Path, files: &[String], stdin: Option<Vec<u8>>) -> Result<std::process::Output, ProviderError> {
        use tokio::io::AsyncWriteExt;
        let argv = expand(&self.cfg.command, root, files);
        let Some((prog, args)) = argv.split_first() else {
            return Err(ProviderError::Config(format!("validator {}: empty command", self.cfg.id)));
        };
        let prog = resolve(prog, root);
        let mut cmd = tokio::process::Command::new(&prog);
        if let Some(allow) = &self.cfg.env_allow {
            // Plugin: ortam temizlenir, yalnızca izin verilen değişkenler geçer.
            cmd.env_clear();
            for k in ["PATH", "HOME", "LANG", "TMPDIR", "SYSTEMROOT"].iter().map(|s| (*s).to_owned()).chain(allow.iter().cloned()) {
                if let Some(v) = std::env::var_os(&k) {
                    cmd.env(k, v);
                }
            }
        }
        cmd.args(args)
            .current_dir(root)
            .envs(&self.cfg.env)
            .env("QUALITYAGENT_VALIDATOR", &self.cfg.id)
            .stdin(if stdin.is_some() { std::process::Stdio::piped() } else { std::process::Stdio::null() })
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd.spawn().map_err(|e| ProviderError::Unavailable(format!("{}: {e}", prog.display())))?;
        if let (Some(input), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(&input).await?;
            drop(pipe);
        }
        let fut = child.wait_with_output();
        match self.timeout {
            Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?.map_err(ProviderError::Io),
            None => fut.await.map_err(ProviderError::Io),
        }
    }
}

impl CommandProvider {
    /// MCP sunucusunu başlatır, aracı bir kez çağırır ve kapatır.
    async fn call_mcp(&self, root: &Path, req: &AnalysisRequest) -> Result<Response, ProviderError> {
        use rmcp::ServiceExt;
        use rmcp::model::CallToolRequestParams;
        use rmcp::transport::{ConfigureCommandExt, TokioChildProcess};
        let id = &self.cfg.id;
        let tool =
            self.cfg.tool.clone().ok_or_else(|| ProviderError::Config(format!("validator {id}: `tool` is required for protocol mcp")))?;
        let Some((prog, args)) = self.cfg.command.split_first() else {
            return Err(ProviderError::Config(format!("validator {id}: empty command")));
        };
        let prog = resolve(prog, root);
        let cmd = tokio::process::Command::new(&prog).configure(|c| {
            c.args(args).current_dir(root).envs(&self.cfg.env).env("QUALITYAGENT_VALIDATOR", id).stderr(std::process::Stdio::null());
        });
        let mut arguments = self.cfg.arguments.as_ref().and_then(|a| a.as_object().cloned()).unwrap_or_default();
        let request = serde_json::to_value(Request {
            protocol: PROTOCOL.into(),
            root: req.root.clone(),
            files: req.files.clone(),
            snapshot_id: req.snapshot_id.0.clone(),
        })
        .map_err(|e| ProviderError::Protocol(e.to_string()))?;
        if let serde_json::Value::Object(o) = request {
            arguments.extend(o);
        }
        let work = async {
            let transport = TokioChildProcess::new(cmd).map_err(|e| ProviderError::Unavailable(format!("{}: {e}", prog.display())))?;
            let client = ().serve(transport).await.map_err(|e| ProviderError::Unavailable(format!("{id}: MCP handshake failed: {e}")))?;
            let r = client.call_tool(CallToolRequestParams::new(tool.clone()).with_arguments(arguments)).await;
            let _ = client.cancel().await;
            r.map_err(|e| ProviderError::Protocol(format!("{id}: {e}")))
        };
        let out = match self.timeout {
            Some(t) => tokio::time::timeout(t, work).await.map_err(|_| ProviderError::Timeout(t.as_secs()))??,
            None => work.await?,
        };
        let texts: Vec<String> = out.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
        if out.is_error == Some(true) {
            return Err(ProviderError::Protocol(format!("{id}: tool {tool} failed: {}", texts.join(" "))));
        }
        let value = match out.structured_content {
            Some(v) => v,
            None => texts
                .iter()
                .find_map(|t| serde_json::from_str::<serde_json::Value>(t).ok())
                .ok_or_else(|| ProviderError::Protocol(format!("{id}: tool {tool} returned no JSON result")))?,
        };
        serde_json::from_value(value).map_err(|e| ProviderError::Protocol(format!("{id}: invalid {PROTOCOL} response: {e}")))
    }
}

/// SARIF 2.1.0 → `qualityagent-v1` yanıtı. Yalnızca istenen dosyalardaki sonuçlar alınır.
pub fn sarif_to_response(text: &str, root: &Path, files: &[String]) -> Result<Response, String> {
    use serde_json::Value;
    let v: Value = serde_json::from_str(text).map_err(|e| format!("invalid SARIF: {e}"))?;
    let runs = v.get("runs").and_then(Value::as_array).ok_or("invalid SARIF: no runs")?;
    let canon_root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let roots = [norm_path(&canon_root.to_string_lossy()), norm_path(&root.to_string_lossy())];
    let rel = |uri: &str| -> String {
        let u = uri.strip_prefix("file://").unwrap_or(uri).replace("%20", " ");
        // `file:///C:/x` → `C:/x`
        let u = match u.as_bytes() {
            [b'/', d, b':', ..] if d.is_ascii_alphabetic() => u[1..].to_owned(),
            _ => u,
        };
        let n = norm_path(&u);
        roots
            .iter()
            .find_map(|r| {
                n.strip_prefix(r.as_str())
                    .and_then(|x| x.strip_prefix('/'))
                    .map(|x| u.get(u.len() - x.len()..).unwrap_or(x).replace('\\', "/"))
            })
            .unwrap_or_else(|| u.replace('\\', "/").trim_start_matches("./").to_owned())
    };
    let mut findings = vec![];
    let mut version = None;
    for run in runs {
        let driver = &run["tool"]["driver"];
        version = version.or_else(|| {
            driver["semanticVersion"]
                .as_str()
                .or(driver["version"].as_str())
                .map(|s| format!("{} {s}", driver["name"].as_str().unwrap_or("")))
        });
        let rules: std::collections::HashMap<&str, &Value> =
            driver["rules"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str().map(|id| (id, r))).collect();
        for r in run["results"].as_array().into_iter().flatten() {
            if r["suppressions"].as_array().is_some_and(|s| !s.is_empty()) || r["baselineState"].as_str() == Some("absent") {
                continue;
            }
            let rule_id = r["ruleId"].as_str().or(r["rule"]["id"].as_str()).unwrap_or("sarif").to_owned();
            let rule = rules.get(rule_id.as_str());
            let loc = &r["locations"][0]["physicalLocation"];
            let Some(uri) = loc["artifactLocation"]["uri"].as_str() else { continue };
            let path = rel(uri);
            if !files.contains(&path) {
                continue;
            }
            let sec = r["properties"]["security-severity"]
                .as_str()
                .or_else(|| rule.and_then(|x| x["properties"]["security-severity"].as_str()))
                .and_then(|s| s.parse::<f64>().ok());
            let level = r["level"].as_str().or_else(|| rule.and_then(|x| x["defaultConfiguration"]["level"].as_str())).unwrap_or("warning");
            let severity = match sec {
                Some(s) if s >= 9.0 => Severity::Blocker,
                Some(s) if s >= 7.0 => Severity::Critical,
                Some(s) if s >= 4.0 => Severity::Major,
                Some(_) => Severity::Minor,
                None => match level {
                    "error" => Severity::Major,
                    "warning" => Severity::Minor,
                    _ => Severity::Info,
                },
            };
            let category = if sec.is_some() { FindingCategory::Vulnerability } else { FindingCategory::CodeQuality };
            let message = r["message"]["text"].as_str().or(r["message"]["markdown"].as_str()).unwrap_or(&rule_id).to_owned();
            let line = loc["region"]["startLine"].as_u64().map(|l| l as u32);
            findings.push(ResponseFinding {
                rule_id,
                message,
                path,
                line,
                end_line: loc["region"]["endLine"].as_u64().map(|l| l as u32),
                severity,
                category,
                remediation: rule.and_then(|x| x["help"]["text"].as_str().or(x["fullDescription"]["text"].as_str())).map(str::to_owned),
            });
        }
    }
    Ok(Response { completed: true, analyzed_files: None, skipped_files: vec![], findings, tool_version: version })
}

/// Argüman yer tutucuları (yalnızca argümanın tamamıysa):
/// - `{changedFiles}`: değişen dosyalar;
/// - `{affectedTests}`: değişen ya da değişikliğin etkilediği test dosyaları (bkz. `qa_impact`).
///
/// Liste boşsa yer tutucu kaldırılır: çoğu test aracı o zaman bütün testleri çalıştırır (güvenli taraf).
pub fn expand(command: &[String], root: &Path, files: &[String]) -> Vec<String> {
    if !command.iter().any(|a| a == "{affectedTests}" || a == "{changedFiles}") {
        return command.to_vec();
    }
    let tests = if command.iter().any(|a| a == "{affectedTests}") {
        qa_impact::graph_of(root).impact(files, &qa_impact::test_set(&[])).tests
    } else {
        vec![]
    };
    command
        .iter()
        .flat_map(|a| match a.as_str() {
            "{affectedTests}" => tests.clone(),
            "{changedFiles}" => files.to_vec(),
            _ => vec![a.clone()],
        })
        .collect()
}

/// Komut çıktısının son satırları (agent'a gösterilir).
pub fn tail(out: &[u8], err: &[u8], lines: usize, max_chars: usize) -> String {
    let text = format!("{}{}", String::from_utf8_lossy(out), String::from_utf8_lossy(err));
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let mut t = all[all.len().saturating_sub(lines)..].join("\n");
    if t.chars().count() > max_chars {
        t = t.chars().rev().take(max_chars).collect::<Vec<_>>().into_iter().rev().collect();
    }
    t
}

#[async_trait]
impl AnalyzerProvider for CommandProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: self.cfg.id.clone(),
            display_name: self.cfg.name.clone().unwrap_or_else(|| self.cfg.id.clone()),
            tool: self.tool(),
            category: match self.cfg.protocol {
                Protocol::ExitCode => "project-check".into(),
                Protocol::QualityAgentV1 | Protocol::Mcp | Protocol::Sarif => "external".into(),
            },
        }
    }

    async fn health(&self) -> ProviderHealth {
        match self.program() {
            Some(_) => ProviderHealth::Healthy,
            None => {
                ProviderHealth::Unhealthy { reason: format!("command `{}` not found", self.cfg.command.first().map_or("", String::as_str)) }
            }
        }
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: self.cfg.protocol != Protocol::ExitCode,
            project_analysis: true,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["*".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let mut result = AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: self.cfg.id.clone(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: req.files.clone(),
            skipped_files: vec![],
            findings: vec![],
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        };
        if !self.applies_to(&req.files) {
            // İlgili dosya türü değişmedi: doğrulayıcının kapsamı dışında.
            result.analyzed_files.clear();
            result.skipped_files = req
                .files
                .iter()
                .map(|f| SkippedFile {
                    path: f.clone(),
                    reason: format!("{} runs only when {:?} files change", self.cfg.id, self.cfg.when_changed),
                    not_applicable: true,
                })
                .collect();
            return Ok(result);
        }
        match self.cfg.protocol {
            Protocol::ExitCode => {
                let out = self.exec(root, &req.files, None).await?;
                if !out.status.success() {
                    let code = out.status.code().map_or("signal".into(), |c| c.to_string());
                    let mut f = self.finding(req, format!("{}:failed", self.cfg.id), PROJECT_SCOPE.into(), None, None);
                    f.message = format!(
                        "`{}` failed (exit {code}). Fix the cause; do not skip, disable or delete the check.\n{}",
                        self.cfg.command.join(" "),
                        tail(&out.stdout, &out.stderr, 30, 3000)
                    );
                    result.findings.push(f);
                }
            }
            Protocol::QualityAgentV1 => {
                let input = serde_json::to_vec(&Request {
                    protocol: PROTOCOL.into(),
                    root: req.root.clone(),
                    files: req.files.clone(),
                    snapshot_id: req.snapshot_id.0.clone(),
                })
                .map_err(|e| ProviderError::Protocol(e.to_string()))?;
                let out = self.exec(root, &req.files, Some(input)).await?;
                if !out.status.success() {
                    return Err(ProviderError::Protocol(format!(
                        "{} exited with {:?}: {}",
                        self.cfg.id,
                        out.status.code(),
                        tail(&[], &out.stderr, 5, 500)
                    )));
                }
                let resp: Response = serde_json::from_slice(&out.stdout)
                    .map_err(|e| ProviderError::Protocol(format!("{}: invalid {PROTOCOL} response: {e}", self.cfg.id)))?;
                result = normalize(self, req, resp, result);
            }
            Protocol::Mcp => {
                let resp = self.call_mcp(root, req).await?;
                result = normalize(self, req, resp, result);
            }
            Protocol::Sarif => {
                if let Some(r) = &self.cfg.report {
                    // Eski rapor yeni sonuç sanılmasın.
                    let _ = std::fs::remove_file(root.join(r));
                }
                let out = self.exec(root, &req.files, None).await?;
                let text = match &self.cfg.report {
                    Some(r) => std::fs::read_to_string(root.join(r)).map_err(|e| {
                        ProviderError::Protocol(format!(
                            "{}: SARIF report {r} not written (exit {:?}): {e}. {}",
                            self.cfg.id,
                            out.status.code(),
                            tail(&[], &out.stderr, 5, 500)
                        ))
                    })?,
                    None => String::from_utf8_lossy(&out.stdout).into_owned(),
                };
                let resp =
                    sarif_to_response(&text, root, &req.files).map_err(|e| ProviderError::Protocol(format!("{}: {e}", self.cfg.id)))?;
                result = normalize(self, req, resp, result);
            }
        }
        result.finished_at = Timestamp::now();
        Ok(result)
    }
}

fn normalize(p: &CommandProvider, req: &AnalysisRequest, resp: Response, mut result: AnalysisResult) -> AnalysisResult {
    result.completed = resp.completed;
    if let Some(a) = resp.analyzed_files {
        // Yalnızca istenen dosyalar sayılır: harici araç kapsamı genişletemez.
        result.analyzed_files = a.into_iter().filter(|f| req.files.contains(f)).collect();
    }
    result.skipped_files = resp.skipped_files;
    result.findings = resp
        .findings
        .into_iter()
        .map(|rf| {
            let mut f = p.finding(req, rf.rule_id, rf.path, rf.line, rf.end_line.or(rf.line));
            f.source.engine_version = resp.tool_version.clone();
            f.severity = rf.severity;
            f.category = rf.category;
            f.message = rf.message;
            f.remediation.guidance = rf.remediation;
            f
        })
        .collect();
    result
}

/// Yol karşılaştırması için: `\\` → `/`, Windows'ta `\\?\\` öneki atılır ve büyük/küçük harf yok sayılır.
/// Uzunluk korunur (önek dışında), böylece eşleşen kısmın özgün yazımı geri alınabilir.
fn norm_path(p: &str) -> String {
    let p = p.strip_prefix(r"\\?\").unwrap_or(p);
    let p = p.replace('\\', "/");
    let p = p.trim_end_matches('/').to_owned();
    if cfg!(windows) { p.to_ascii_lowercase() } else { p }
}

/// PATH'te bir program. Windows'ta `PATHEXT` uzantıları (`.exe`, `.cmd`, `.bat`…) da denenir:
/// `npm` aslında `npm.cmd`'dir ve `Command` yalnızca `.exe` ekler.
fn find_on_path(name: &str) -> Option<PathBuf> {
    let exts: Vec<String> = if cfg!(windows) && Path::new(name).extension().is_none() {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|e| !e.is_empty())
            .map(|e| e.to_ascii_lowercase())
            .collect()
    } else {
        vec![String::new()]
    };
    let dirs = std::env::var_os("PATH")?;
    std::env::split_paths(&dirs).find_map(|d| exts.iter().map(|e| d.join(format!("{name}{e}"))).find(|c| c.is_file()))
}

/// Çalıştırılacak program: göreli yol (`./tools/x`) köke göre, çıplak ad PATH'te çözülür.
fn resolve(prog: &str, root: &Path) -> PathBuf {
    let p = Path::new(prog);
    if p.components().count() > 1 {
        return if p.is_relative() { root.join(p) } else { p.to_owned() };
    }
    find_on_path(prog).unwrap_or_else(|| PathBuf::from(prog))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cfg(id: &str, command: &[&str], protocol: Protocol) -> ValidatorConfig {
        ValidatorConfig {
            id: id.into(),
            command: command.iter().map(|s| s.to_string()).collect(),
            plugin: None,
            env_allow: None,
            protocol,
            name: None,
            severity: Severity::Blocker,
            category: FindingCategory::Bug,
            when_changed: vec![],
            env: Default::default(),
            tool: None,
            arguments: None,
            report: None,
        }
    }

    fn req(root: &Path, files: &[&str]) -> AnalysisRequest {
        AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: root.to_string_lossy().into(),
            files: files.iter().map(|s| s.to_string()).collect(),
            base_ref: None,
        }
    }

    #[tokio::test]
    async fn exit_code_failure_is_one_project_finding_with_output_tail() {
        let dir = tempfile::tempdir().unwrap();
        let p = CommandProvider::new(cfg(
            "build",
            &["sh", "-c", "echo compiling; echo 'error: x is undefined' >&2; exit 2"],
            Protocol::ExitCode,
        ));
        assert_eq!(p.health().await, ProviderHealth::Healthy);
        let r = p.analyze(&req(dir.path(), &["a.ts"])).await.unwrap();
        assert!(r.completed);
        assert_eq!(r.analyzed_files, vec!["a.ts".to_string()]);
        assert_eq!(r.findings.len(), 1);
        let f = &r.findings[0];
        assert_eq!(f.source.rule_id, "build:failed");
        assert_eq!(f.location.path, PROJECT_SCOPE);
        assert!(f.message.contains("exit 2") && f.message.contains("x is undefined"), "{}", f.message);

        let ok = CommandProvider::new(cfg("build", &["true"], Protocol::ExitCode));
        assert!(ok.analyze(&req(dir.path(), &["a.ts"])).await.unwrap().findings.is_empty());
    }

    #[tokio::test]
    async fn when_changed_limits_scope() {
        let dir = tempfile::tempdir().unwrap();
        let mut c = cfg("tsc", &["false"], Protocol::ExitCode);
        c.when_changed = vec!["ts".into()];
        let r = CommandProvider::new(c).analyze(&req(dir.path(), &["README.md"])).await.unwrap();
        assert!(r.findings.is_empty() && r.analyzed_files.is_empty());
        assert!(r.skipped_files.iter().all(|s| s.not_applicable));
    }

    /// En küçük MCP sunucusu (satır başına JSON-RPC): `lint` aracı `.py` dosyalarında `print` arar.
    const MCP_SERVER: &str = r#"
import json, sys, os
def send(m): sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m: continue
    meth = m["method"]
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": m["id"], "result": {"protocolVersion": m["params"]["protocolVersion"], "capabilities": {"tools": {}}, "serverInfo": {"name": "acme-lint", "version": "0.1"}}})
    elif meth == "tools/call":
        a = m["params"]["arguments"]
        assert a["protocol"] == "qualityagent-provider/v1" and a["level"] == "strict"
        found = []
        for f in a["files"]:
            for i, l in enumerate(open(os.path.join(a["root"], f)).read().splitlines()):
                if "print(" in l: found.append({"ruleId": "acme:no-print", "message": "print found", "path": f, "line": i + 1, "severity": "major"})
        res = {"toolVersion": "0.1", "findings": found}
        if os.environ.get("MODE") == "text":
            send({"jsonrpc": "2.0", "id": m["id"], "result": {"content": [{"type": "text", "text": json.dumps(res)}]}})
        elif os.environ.get("MODE") == "error":
            send({"jsonrpc": "2.0", "id": m["id"], "result": {"content": [{"type": "text", "text": "boom"}], "isError": True}})
        else:
            send({"jsonrpc": "2.0", "id": m["id"], "result": {"content": [], "structuredContent": res}})
    else:
        send({"jsonrpc": "2.0", "id": m["id"], "result": {}})
"#;

    #[tokio::test]
    async fn mcp_validator_calls_an_external_mcp_tool() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("srv.py"), MCP_SERVER).unwrap();
        std::fs::write(dir.path().join("a.py"), "x = 1\nprint(x)\n").unwrap();
        let mut c = cfg("acme-mcp", &["python3", "srv.py"], Protocol::Mcp);
        c.tool = Some("lint".into());
        c.arguments = Some(serde_json::json!({"level": "strict"}));
        for mode in ["structured", "text"] {
            c.env.insert("MODE".into(), mode.into());
            let p = CommandProvider::new(c.clone()).with_timeout(Duration::from_secs(30));
            let r = p.analyze(&req(dir.path(), &["a.py"])).await.unwrap();
            assert_eq!(r.findings.len(), 1, "{mode}");
            assert_eq!((r.findings[0].source.rule_id.as_str(), r.findings[0].location.start_line), ("acme:no-print", Some(2)));
            assert_eq!(r.findings[0].source.engine_version.as_deref(), Some("0.1"));
        }
        c.env.insert("MODE".into(), "error".into());
        assert!(CommandProvider::new(c.clone()).analyze(&req(dir.path(), &["a.py"])).await.is_err(), "araç hatası PASS sayılmaz");
        c.tool = None;
        assert!(matches!(CommandProvider::new(c).analyze(&req(dir.path(), &["a.py"])).await, Err(ProviderError::Config(_))));
    }

    const SARIF: &str = r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"Fortify","version":"23.2",
      "rules":[{"id":"SQLi","properties":{"security-severity":"9.8"},"help":{"text":"Use bind parameters"}},{"id":"Style"}]}},
      "results":[
        {"ruleId":"SQLi","level":"error","message":{"text":"SQL injection"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/db.js"},"region":{"startLine":7}}}]},
        {"ruleId":"Style","level":"note","message":{"text":"long line"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"file://ROOT/src/db.js"},"region":{"startLine":2}}}]},
        {"ruleId":"SQLi","level":"error","message":{"text":"elsewhere"},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/other.js"},"region":{"startLine":1}}}]},
        {"ruleId":"SQLi","level":"error","message":{"text":"suppressed"},"suppressions":[{"kind":"inSource"}],"locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/db.js"},"region":{"startLine":9}}}]}
      ]}]}"#;

    #[tokio::test]
    async fn sarif_validator_reads_a_report_file_and_keeps_changed_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::write(
            root.join("out.sarif.tpl"),
            SARIF.replace("ROOT", serde_json::to_string(&root.to_string_lossy()).unwrap().trim_matches('"')),
        )
        .unwrap();
        let mut c = cfg("fortify", &["cp", "out.sarif.tpl", "out.sarif"], Protocol::Sarif);
        c.report = Some("out.sarif".into());
        let r = CommandProvider::new(c.clone()).analyze(&req(&root, &["src/db.js"])).await.unwrap();
        let got: Vec<(&str, Option<u32>, Severity)> =
            r.findings.iter().map(|f| (f.source.rule_id.as_str(), f.location.start_line, f.severity)).collect();
        assert_eq!(got, vec![("SQLi", Some(7), Severity::Blocker), ("Style", Some(2), Severity::Info)]);
        assert_eq!(r.findings[0].remediation.guidance.as_deref(), Some("Use bind parameters"));
        assert_eq!(r.findings[0].source.engine_version.as_deref(), Some("Fortify 23.2"));
        // Rapor yazılmazsa PASS değil.
        c.command = vec!["true".into()];
        assert!(CommandProvider::new(c).analyze(&req(&root, &["src/db.js"])).await.is_err());
    }

    #[tokio::test]
    async fn affected_tests_placeholder_selects_regression_tests() {
        let dir = tempfile::tempdir().unwrap();
        let r = dir.path();
        assert!(std::process::Command::new("git").arg("-C").arg(r).args(["init", "-q"]).status().unwrap().success());
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::write(r.join("src/price.ts"), "export const p = 1;\n").unwrap();
        std::fs::write(r.join("src/price.test.ts"), "import { p } from './price';\n").unwrap();
        std::fs::write(r.join("src/other.test.ts"), "import { o } from './other';\n").unwrap();
        std::fs::write(r.join("src/other.ts"), "export const o = 1;\n").unwrap();
        let cmd: Vec<String> = ["vitest", "run", "{affectedTests}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(expand(&cmd, r, &["src/price.ts".into()]), ["vitest", "run", "src/price.test.ts"]);
        assert_eq!(expand(&cmd, r, &["README.md".into()]), ["vitest", "run"], "etkilenen test yoksa hepsi çalışır");
        let c2: Vec<String> = ["lint", "{changedFiles}"].iter().map(|s| s.to_string()).collect();
        assert_eq!(expand(&c2, r, &["a.ts".into(), "b.ts".into()]), ["lint", "a.ts", "b.ts"]);
    }

    #[tokio::test]
    async fn sdk_protocol_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        // Harici doğrulayıcı: isteği okur, her dosya için bir bulgu yazar.
        let script = r#"
import json, sys
req = json.load(sys.stdin)
assert req["protocol"] == "qualityagent-provider/v1"
print(json.dumps({"toolVersion": "1.2", "findings": [
  {"ruleId": "acme:no-print", "message": "print found", "path": f, "line": 3, "severity": "critical", "remediation": "use logging"}
  for f in req["files"]]}))
"#;
        std::fs::write(dir.path().join("v.py"), script).unwrap();
        let p = CommandProvider::new(cfg("acme", &["python3", "v.py"], Protocol::QualityAgentV1));
        let r = p.analyze(&req(dir.path(), &["a.py", "b.py"])).await.unwrap();
        assert!(r.completed);
        assert_eq!(r.analyzed_files.len(), 2);
        assert_eq!(r.findings.len(), 2);
        let f = &r.findings[0];
        assert_eq!((f.source.rule_id.as_str(), f.location.start_line, f.severity), ("acme:no-print", Some(3), Severity::Critical));
        assert_eq!(f.source.engine_version.as_deref(), Some("1.2"));
        assert_eq!(f.remediation.guidance.as_deref(), Some("use logging"));
    }

    #[tokio::test]
    async fn sdk_errors_are_provider_errors_not_passes() {
        let dir = tempfile::tempdir().unwrap();
        let bad_json = CommandProvider::new(cfg("x", &["echo", "not json"], Protocol::QualityAgentV1));
        assert!(bad_json.analyze(&req(dir.path(), &["a"])).await.is_err());
        let crash = CommandProvider::new(cfg("x", &["sh", "-c", "exit 3"], Protocol::QualityAgentV1));
        assert!(crash.analyze(&req(dir.path(), &["a"])).await.is_err());
        let missing = CommandProvider::new(cfg("x", &["definitely-not-a-command-qa"], Protocol::ExitCode));
        assert!(matches!(missing.health().await, ProviderHealth::Unhealthy { .. }));
    }

    #[test]
    fn config_parses_from_yaml() {
        let v: Vec<ValidatorConfig> = serde_yaml::from_str(
            "- id: build\n  command: [npm, run, build]\n  whenChanged: [ts]\n- id: acme\n  protocol: qualityagent-v1\n  command: [./tools/acme]\n  severity: major\n",
        )
        .unwrap();
        assert_eq!(v[0].protocol, Protocol::ExitCode);
        assert_eq!(v[0].severity, Severity::Blocker);
        assert_eq!(v[1].protocol, Protocol::QualityAgentV1);
    }
}
