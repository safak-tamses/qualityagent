//! SAST provider'ı (platform §6.3 "SAST Agent", Tier 1): OpenGrep veya Semgrep CLI.
//!
//! - Motor bir alt süreç olarak çalıştırılır (`<bin> scan --json`); kütüphane olarak
//!   bağlanmaz. OpenGrep önceliklidir, yoksa Semgrep kullanılır.
//! - Varsayılan kural paketi QualityAgent'a aittir (`rules/qualityagent.yaml`, ikiliye
//!   gömülü). Semgrep Registry kuralları paketlenmez; kurum kendi kural setlerini
//!   `extra_configs` ile ekler.
//! - Motor bulunamazsa provider `Unhealthy` döner; zorunlu tutulduğu policy'lerde gate
//!   UNKNOWN verir (fail-closed). `auto` modu provider'ı yalnızca motor varsa kaydeder.
//! - Telemetri kapatılır (`SEMGREP_SEND_METRICS=off`, `--disable-version-check`).

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde::Deserialize;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROVIDER_ID: &str = "sast";
pub const BUILTIN_RULES: &str = include_str!("../rules/qualityagent.yaml");

/// Yerleşik kural paketinin kapsadığı dosya uzantıları. Kurum ek kural verdiyse
/// (`extra_configs`) bütün metin dosyaları kapsamda sayılır.
const BUILTIN_EXTENSIONS: &[&str] = &["js", "jsx", "mjs", "cjs", "ts", "tsx", "mts", "cts", "py", "java"];

#[derive(Clone, Debug, Default)]
pub struct SastConfig {
    /// Motor ikilisi; `None` ise PATH ve `~/.qualityagent/bin` aranır.
    pub binary: Option<PathBuf>,
    /// Yerleşik pakete ek kural dosyaları/dizinleri (`--config`).
    pub extra_configs: Vec<String>,
    /// Yerleşik paketi devre dışı bırakır (yalnızca `extra_configs`).
    pub disable_builtin: bool,
    pub timeout: Option<Duration>,
    /// `~/.qualityagent` (yerel ikili araması için).
    pub home: Option<PathBuf>,
}

pub struct SastProvider {
    cfg: SastConfig,
    engine: Option<(PathBuf, &'static str)>,
}

/// PATH ve `~/.qualityagent/bin` içinde OpenGrep, sonra Semgrep arar.
pub fn find_engine(cfg: &SastConfig) -> Option<(PathBuf, &'static str)> {
    if let Some(b) = &cfg.binary {
        let tool = if b.file_name().is_some_and(|n| n.to_string_lossy().contains("semgrep")) { "semgrep" } else { "opengrep" };
        return b.is_file().then(|| (b.clone(), tool));
    }
    let mut dirs: Vec<PathBuf> = cfg.home.iter().map(|h| h.join("bin")).collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    for tool in ["opengrep", "semgrep"] {
        for d in &dirs {
            let p = d.join(tool);
            if p.is_file() {
                return Some((p, tool));
            }
        }
    }
    None
}

impl SastProvider {
    pub fn new(cfg: SastConfig) -> Self {
        let engine = find_engine(&cfg);
        Self { cfg, engine }
    }

    pub fn engine_available(&self) -> bool {
        self.engine.is_some()
    }

    fn in_scope(&self, rel: &str) -> bool {
        if !self.cfg.extra_configs.is_empty() {
            return true;
        }
        let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        BUILTIN_EXTENSIONS.contains(&ext.as_str())
    }
}

struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

// ---------------------------------------------------------------- JSON çıktısı

#[derive(Debug, Deserialize)]
pub struct ScanOutput {
    #[serde(default)]
    pub results: Vec<ScanResult>,
    #[serde(default)]
    pub errors: Vec<ScanError>,
    #[serde(default)]
    pub paths: Option<ScanPaths>,
    #[serde(default)]
    pub version: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ScanPaths {
    #[serde(default)]
    pub scanned: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
pub struct ScanResult {
    pub check_id: String,
    pub path: String,
    pub start: Pos,
    pub end: Pos,
    pub extra: Extra,
}

#[derive(Debug, Deserialize)]
pub struct Pos {
    pub line: u32,
}

#[derive(Debug, Deserialize)]
pub struct Extra {
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[derive(Debug, Deserialize)]
pub struct ScanError {
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default, rename = "type")]
    pub kind: serde_json::Value,
    #[serde(default)]
    pub level: Option<String>,
}

fn severity_of(s: &str) -> Severity {
    match s.to_ascii_uppercase().as_str() {
        "ERROR" | "CRITICAL" => Severity::Critical,
        "WARNING" | "HIGH" => Severity::Major,
        "MEDIUM" => Severity::Major,
        "INFO" | "LOW" => Severity::Minor,
        _ => Severity::Major,
    }
}

fn category_of(meta: &serde_json::Value) -> FindingCategory {
    match meta.get("qa-category").and_then(|v| v.as_str()).or_else(|| meta.get("category").and_then(|v| v.as_str())) {
        Some("security-hotspot") => FindingCategory::SecurityHotspot,
        Some("bug" | "correctness") => FindingCategory::Bug,
        Some("maintainability" | "best-practice") => FindingCategory::Maintainability,
        _ => FindingCategory::Vulnerability,
    }
}

/// Semgrep/OpenGrep kural kimliğinin başına kural dosyasının yolunu ekler
/// (`private.var.folders...qa.weak-hash.js`). Yerleşik kurallar `qa.` ile başlar; yol
/// öneki atılarak kimlik ortamdan bağımsız ve baseline'da kararlı hâle getirilir.
fn rule_id(check_id: &str) -> String {
    if check_id.starts_with("qa.") {
        return check_id.to_owned();
    }
    match check_id.find(".qa.") {
        Some(i) => check_id[i + 1..].to_owned(),
        None => check_id.to_owned(),
    }
}

/// Motorun JSON çıktısını normalize eder. Yollar `root`'a göreli hâle getirilir.
pub fn normalize(req: &AnalysisRequest, tool: &str, out: ScanOutput, requested: &[String]) -> AnalysisResult {
    let root = Path::new(&req.root);
    let rel = |p: &str| -> String {
        let pb = Path::new(p);
        pb.strip_prefix(root).unwrap_or(pb).to_string_lossy().trim_start_matches("./").to_string()
    };
    let findings: Vec<Finding> = out
        .results
        .into_iter()
        .map(|r| {
            let cwe = r.extra.metadata.get("cwe").and_then(|v| v.as_str().map(str::to_owned));
            let message = match &cwe {
                Some(c) if !r.extra.message.contains(c.as_str()) => format!("{} [{c}]", r.extra.message.trim()),
                _ => r.extra.message.trim().to_owned(),
            };
            Finding {
                id: String::new(),
                source: FindingSource {
                    provider: PROVIDER_ID.into(),
                    tool: tool.into(),
                    engine_version: out.version.clone(),
                    rule_id: rule_id(&r.check_id),
                },
                category: category_of(&r.extra.metadata),
                severity: severity_of(&r.extra.severity),
                confidence: Confidence::Medium,
                status: FindingStatus::Open,
                is_new: false,
                baseline_match: BaselineMatch::Unknown,
                location: Location { path: rel(&r.path), start_line: Some(r.start.line), end_line: Some(r.end.line) },
                message,
                snapshot_id: Some(req.snapshot_id.clone()),
                provider_issue_id: None,
                remediation: RemediationHint { allowed: true, scope: "finding-location-and-required-dependencies".into(), guidance: None },
                raw: Some(serde_json::json!({"cwe": cwe})),
            }
        })
        .collect();

    // Ayrıştırma hatası olan dosyalar kanıt eksiğidir; geri kalanlar analiz edilmiştir.
    let errored: BTreeSet<String> = out.errors.iter().filter_map(|e| e.path.as_deref().map(&rel)).collect();
    let scanned: Option<BTreeSet<String>> = out.paths.and_then(|p| p.scanned).map(|v| v.iter().map(|p| rel(p)).collect());
    let mut analyzed = vec![];
    let mut skipped = vec![];
    for f in requested {
        if errored.contains(f) {
            let why = out.errors.iter().find(|e| e.path.as_deref().map(&rel).as_deref() == Some(f.as_str()));
            let reason = why.and_then(|e| e.message.clone()).unwrap_or_else(|| "analyzer error".into());
            skipped.push(SkippedFile { path: f.clone(), reason, not_applicable: false });
        } else if scanned.as_ref().is_some_and(|s| !s.contains(f)) {
            skipped.push(SkippedFile { path: f.clone(), reason: format!("{tool} did not scan the file"), not_applicable: false });
        } else {
            analyzed.push(f.clone());
        }
    }
    // Dosyaya bağlı olmayan, seviyesi "error" olan hatalar (ör. kural hatası) bütün analizi geçersiz kılar.
    let fatal = out.errors.iter().any(|e| e.path.is_none() && e.level.as_deref().is_none_or(|l| l.eq_ignore_ascii_case("error")));
    AnalysisResult {
        analysis_id: AnalysisId::generate(),
        provider_id: PROVIDER_ID.into(),
        assurance_level: AssuranceLevel::ServerAnalysis,
        snapshot_id: req.snapshot_id.clone(),
        analyzed_files: analyzed,
        skipped_files: skipped,
        findings,
        completed: !fatal,
        started_at: Timestamp::now(),
        finished_at: Timestamp::now(),
        raw: None,
    }
}

#[async_trait]
impl AnalyzerProvider for SastProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "SAST (OpenGrep / Semgrep)".into(),
            tool: self.engine.as_ref().map_or("opengrep", |(_, t)| t).into(),
            category: "security".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        match &self.engine {
            Some(_) => ProviderHealth::Healthy,
            None => ProviderHealth::Unhealthy {
                reason: "no SAST engine found: install OpenGrep or Semgrep, or put it in ~/.qualityagent/bin".into(),
            },
        }
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["javascript".into(), "typescript".into(), "python".into(), "java".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let Some((bin, tool)) = &self.engine else {
            return Err(ProviderError::Unavailable("no SAST engine found".into()));
        };
        let root = Path::new(&req.root);
        let mut targets = vec![];
        let mut skipped = vec![];
        for f in &req.files {
            if !root.join(f).is_file() {
                skipped.push(SkippedFile { path: f.clone(), reason: "file does not exist".into(), not_applicable: true });
            } else if !self.in_scope(f) {
                skipped.push(SkippedFile { path: f.clone(), reason: "no SAST rules for this file type".into(), not_applicable: true });
            } else {
                targets.push(f.clone());
            }
        }
        let mut result = if targets.is_empty() {
            normalize(req, tool, ScanOutput { results: vec![], errors: vec![], paths: None, version: None }, &[])
        } else {
            // Her analiz kendi kural dosyasını yazar: eşzamanlı analizler birbirinin dosyasına dokunmaz.
            let builtin = std::env::temp_dir().join(format!("qa-sast-{}-{}.yaml", std::process::id(), AnalysisId::generate().0));
            std::fs::write(&builtin, BUILTIN_RULES).map_err(ProviderError::Io)?;
            let _cleanup = RemoveOnDrop(builtin.clone());

            let mut cmd = tokio::process::Command::new(bin);
            cmd.current_dir(root)
                .env("SEMGREP_SEND_METRICS", "off")
                .env("SEMGREP_ENABLE_VERSION_CHECK", "0")
                .args(["scan", "--json", "--quiet", "--disable-version-check", "--no-git-ignore"])
                .kill_on_drop(true);
            if !self.cfg.disable_builtin {
                cmd.arg("--config").arg(&builtin);
            }
            for c in &self.cfg.extra_configs {
                cmd.arg("--config").arg(c);
            }
            cmd.arg("--").args(&targets);
            let fut = cmd.output();
            let out = match self.cfg.timeout {
                Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?,
                None => fut.await,
            }
            .map_err(|e| ProviderError::Unavailable(format!("{tool}: {e}")))?;
            // 0 = bulgu yok/var, 1 = bulgu var (--error ile); diğerleri motor hatasıdır.
            let code = out.status.code().unwrap_or(-1);
            let parsed: Option<ScanOutput> = serde_json::from_slice(&out.stdout).ok();
            match parsed {
                Some(p) if code == 0 || code == 1 => normalize(req, tool, p, &targets),
                _ => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let tail: String = stderr.lines().rev().take(5).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
                    return Err(ProviderError::Protocol(format!("{tool} exited with {code}: {tail}")));
                }
            }
        };
        result.skipped_files.extend(skipped);
        result.started_at = started_at;
        result.finished_at = Timestamp::now();
        Ok(result)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn req() -> AnalysisRequest {
        AnalysisRequest { session_id: None, snapshot_id: SnapshotId("s".into()), root: "/repo".into(), files: vec![], base_ref: None }
    }

    const SAMPLE: &str = r#"{
      "version": "1.99.0",
      "results": [{
        "check_id": "private.var.folders.x.T.qa-sast-1-abc.qa.sql-injection.js-string-built-query",
        "path": "/repo/src/db.js",
        "start": {"line": 4, "col": 3}, "end": {"line": 4, "col": 60},
        "extra": {"message": "SQL query is built from strings.", "severity": "ERROR",
                  "metadata": {"cwe": "CWE-89", "qa-category": "vulnerability"}}
      }],
      "errors": [{"path": "src/broken.py", "message": "Syntax error", "level": "warn", "type": "Syntax error"}],
      "paths": {"scanned": ["src/db.js", "src/broken.py"]}
    }"#;

    #[test]
    fn json_output_is_normalized() {
        let out: ScanOutput = serde_json::from_str(SAMPLE).unwrap();
        let files = vec!["src/db.js".to_string(), "src/broken.py".to_string()];
        let r = normalize(&req(), "semgrep", out, &files);
        assert!(r.completed);
        assert_eq!(r.analyzed_files, vec!["src/db.js".to_string()]);
        assert_eq!(r.skipped_files.len(), 1);
        assert!(!r.skipped_files[0].not_applicable, "ayrıştırılamayan dosya kanıt eksiğidir");
        let f = &r.findings[0];
        assert_eq!(f.location.path, "src/db.js");
        assert_eq!(f.location.start_line, Some(4));
        assert_eq!(f.severity, Severity::Critical);
        assert_eq!(f.category, FindingCategory::Vulnerability);
        assert!(f.message.contains("CWE-89"));
        assert_eq!(f.source.engine_version.as_deref(), Some("1.99.0"));
        assert_eq!(f.source.rule_id, "qa.sql-injection.js-string-built-query", "yol öneki atılır");
    }

    #[test]
    fn rule_level_error_invalidates_the_run() {
        let out: ScanOutput =
            serde_json::from_str(r#"{"results": [], "errors": [{"message": "invalid rule", "level": "error"}]}"#).unwrap();
        let r = normalize(&req(), "opengrep", out, &["a.js".to_string()]);
        assert!(!r.completed);
    }

    #[test]
    fn builtin_rules_are_valid_yaml_with_ids() {
        let v: serde_json::Value = serde_yaml::from_str(BUILTIN_RULES).unwrap();
        let rules = v["rules"].as_array().unwrap();
        assert!(rules.len() >= 10);
        for r in rules {
            assert!(r["id"].as_str().unwrap().starts_with("qa."));
            assert!(r["metadata"]["cwe"].as_str().unwrap().starts_with("CWE-"));
        }
    }

    #[tokio::test]
    async fn missing_engine_is_unhealthy_not_silent() {
        let p = SastProvider::new(SastConfig { binary: Some("/nonexistent/opengrep".into()), ..Default::default() });
        assert!(!p.engine_available());
        assert!(matches!(p.health().await, ProviderHealth::Unhealthy { .. }));
    }

    /// Gerçek motorla uçtan uca test. Motor yoksa atlanır; CI'da `QA_SAST_BIN` ile çalıştırılır.
    #[tokio::test]
    async fn real_engine_finds_sql_injection_and_md5() {
        let cfg = SastConfig { binary: std::env::var_os("QA_SAST_BIN").map(PathBuf::from), ..Default::default() };
        let p = SastProvider::new(cfg);
        if !p.engine_available() {
            eprintln!("SAST motoru yok, test atlandı");
            return;
        }
        let dir = std::env::temp_dir().join(format!("qa-sast-it-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("db.js"),
            "const crypto = require('crypto');\nfunction f(db, n) {\n  return db.query(\"SELECT * FROM u WHERE n = '\" + n + \"'\");\n}\n\
             function g(db, n) {\n  return db.query(\"SELECT * FROM u WHERE n = ?\", [n]);\n}\n\
             const h = crypto.createHash('md5');\n",
        )
        .unwrap();
        std::fs::write(dir.join("logo.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: dir.to_string_lossy().into(),
            files: vec!["db.js".into(), "logo.png".into()],
            base_ref: None,
        };
        let r = p.analyze(&req).await.unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(r.completed);
        assert_eq!(r.analyzed_files, vec!["db.js".to_string()]);
        assert!(r.skipped_files.iter().all(|s| s.not_applicable));
        let mut got: Vec<(String, u32)> = r.findings.iter().map(|f| (f.source.rule_id.clone(), f.location.start_line.unwrap())).collect();
        got.sort();
        assert_eq!(got, vec![("qa.sql-injection.js-string-built-query".into(), 3), ("qa.weak-hash.js".into(), 8)]);
    }
}
