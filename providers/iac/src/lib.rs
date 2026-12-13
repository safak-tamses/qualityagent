//! Container ve IaC yanlış yapılandırma taraması (platform Faz 5 "container/IaC").
//!
//! Motor [Trivy](https://trivy.dev)'nin `trivy config` komutudur: Dockerfile/Containerfile,
//! Kubernetes manifestleri, Helm chart'ları, Terraform, CloudFormation, Azure ARM. Analiz kökü
//! taranır, sonuçlar değişen dosyalara süzülür; bulgular baseline'a göre değerlendirilir (tabandaki
//! yapılandırma hatası değişikliği engellemez).
//!
//! İkili: `QA_TRIVY_BIN`, yoksa `~/.qualityagent/bin/trivy`, yoksa PATH. Ek argümanlar:
//! `QA_TRIVY_ARGS` (ör. `--skip-check-update` ile çevrimdışı kullanım).

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROVIDER_ID: &str = "iac";

#[derive(Clone, Debug, Default)]
pub struct IacConfig {
    pub binary: Option<PathBuf>,
    pub extra_args: Vec<String>,
    pub timeout: Option<Duration>,
    pub home: Option<PathBuf>,
}

impl IacConfig {
    pub fn from_env(mut self) -> Self {
        if let Some(b) = std::env::var_os("QA_TRIVY_BIN") {
            self.binary = Some(PathBuf::from(b));
        }
        if let Ok(a) = std::env::var("QA_TRIVY_ARGS") {
            self.extra_args = a.split_whitespace().map(str::to_owned).collect();
        }
        self
    }
}

pub fn find_engine(cfg: &IacConfig) -> Option<PathBuf> {
    if let Some(b) = &cfg.binary {
        return b.is_file().then(|| b.clone());
    }
    let mut dirs: Vec<PathBuf> = cfg.home.iter().map(|h| h.join("bin")).collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.iter().map(|d| d.join("trivy")).find(|p| p.is_file())
}

/// Trivy'nin yapılandırma taraması yapabildiği dosyalar.
pub fn is_iac(rel: &str) -> bool {
    let name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    name.starts_with("dockerfile")
        || name.starts_with("containerfile")
        || name.ends_with(".dockerfile")
        || matches!(ext.as_str(), "tf" | "tfvars" | "hcl" | "yaml" | "yml" | "json" | "bicep")
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TrivyOutput {
    #[serde(default)]
    pub results: Vec<TrivyResult>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct TrivyResult {
    pub target: String,
    #[serde(default)]
    pub misconfigurations: Vec<Misconfig>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Misconfig {
    #[serde(rename = "ID", default)]
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub resolution: String,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub primary_url: String,
    #[serde(default)]
    pub cause_metadata: Cause,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Cause {
    #[serde(default)]
    pub start_line: Option<u32>,
    #[serde(default)]
    pub end_line: Option<u32>,
}

pub fn severity(s: &str) -> Severity {
    match s.to_ascii_uppercase().as_str() {
        "CRITICAL" => Severity::Critical,
        "HIGH" => Severity::Major,
        "MEDIUM" => Severity::Minor,
        _ => Severity::Info,
    }
}

/// Trivy çıktısı → bulgular (yalnızca `files` içindeki hedefler, yalnızca FAIL durumu).
pub fn findings(out: &TrivyOutput, files: &[String], req: &AnalysisRequest, version: Option<String>) -> Vec<Finding> {
    let mut v = vec![];
    for r in &out.results {
        let target = r.target.trim_start_matches("./").to_owned();
        if !files.contains(&target) {
            continue;
        }
        for m in r.misconfigurations.iter().filter(|m| m.status.is_empty() || m.status.eq_ignore_ascii_case("FAIL")) {
            let mut guidance = m.resolution.clone();
            if !m.primary_url.is_empty() {
                guidance = format!("{guidance} ({})", m.primary_url);
            }
            v.push(Finding {
                id: String::new(),
                source: FindingSource {
                    provider: PROVIDER_ID.into(),
                    tool: "trivy".into(),
                    engine_version: version.clone(),
                    rule_id: m.id.clone(),
                },
                category: FindingCategory::Security,
                severity: severity(&m.severity),
                confidence: Confidence::High,
                status: FindingStatus::Open,
                is_new: false,
                baseline_match: BaselineMatch::Unknown,
                location: Location {
                    path: target.clone(),
                    start_line: m.cause_metadata.start_line,
                    end_line: m.cause_metadata.end_line.or(m.cause_metadata.start_line),
                },
                message: if m.message.is_empty() { m.title.clone() } else { format!("{}: {}", m.title, m.message) },
                snapshot_id: Some(req.snapshot_id.clone()),
                provider_issue_id: None,
                remediation: RemediationHint {
                    allowed: true,
                    scope: "finding-location-and-required-dependencies".into(),
                    guidance: (!guidance.trim().is_empty()).then_some(guidance),
                },
                raw: None,
            });
        }
    }
    v
}

pub struct IacProvider {
    cfg: IacConfig,
    engine: Option<PathBuf>,
}

impl IacProvider {
    pub fn new(cfg: IacConfig) -> Self {
        let engine = find_engine(&cfg);
        Self { cfg, engine }
    }

    pub fn engine_available(&self) -> bool {
        self.engine.is_some()
    }

    async fn version(bin: &Path) -> Option<String> {
        let o = tokio::process::Command::new(bin).arg("--version").output().await.ok()?;
        String::from_utf8_lossy(&o.stdout).lines().next().map(|l| l.trim_start_matches("Version:").trim().to_owned())
    }
}

#[async_trait]
impl AnalyzerProvider for IacProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Container & IaC (Trivy)".into(),
            tool: "trivy".into(),
            category: "security".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        match &self.engine {
            Some(_) => ProviderHealth::Healthy,
            None => ProviderHealth::Unhealthy { reason: "trivy not found: install it or put it in ~/.qualityagent/bin".into() },
        }
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["dockerfile".into(), "kubernetes".into(), "terraform".into(), "cloudformation".into(), "helm".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let (targets, skipped): (Vec<String>, Vec<String>) = req.files.iter().cloned().partition(|f| is_iac(f) && root.join(f).is_file());
        let mut result = AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: targets.clone(),
            skipped_files: skipped
                .into_iter()
                .map(|f| SkippedFile { path: f, reason: "not a container or IaC file".into(), not_applicable: true })
                .collect(),
            findings: vec![],
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        };
        if targets.is_empty() {
            return Ok(result);
        }
        let bin = self.engine.clone().ok_or_else(|| ProviderError::Unavailable("trivy not found".into()))?;
        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args(["config", "--format", "json", "--quiet", "--exit-code", "0"])
            .args(&self.cfg.extra_args)
            .arg(".")
            .current_dir(root)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true);
        let fut = cmd.output();
        let out = match self.cfg.timeout {
            Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?,
            None => fut.await,
        }
        .map_err(|e| ProviderError::Unavailable(format!("{}: {e}", bin.display())))?;
        if !out.status.success() {
            return Err(ProviderError::Protocol(format!(
                "trivy exited with {:?}: {}",
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).lines().rev().take(3).collect::<Vec<_>>().join(" | ")
            )));
        }
        let parsed: TrivyOutput =
            serde_json::from_slice(&out.stdout).map_err(|e| ProviderError::Protocol(format!("invalid trivy JSON: {e}")))?;
        result.findings = findings(&parsed, &targets, req, Self::version(&bin).await);
        result.finished_at = Timestamp::now();
        Ok(result)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const OUT: &str = r#"{"SchemaVersion":2,"Results":[
      {"Target":"Dockerfile","Class":"config","Type":"dockerfile","Misconfigurations":[
        {"Type":"Dockerfile Security Check","ID":"DS002","AVDID":"AVD-DS-0002","Title":"Image user should not be 'root'",
         "Message":"Specify at least 1 USER command in Dockerfile with non-root user as argument","Resolution":"Add 'USER <non root user name>' line to the Dockerfile",
         "Severity":"HIGH","PrimaryURL":"https://avd.aquasec.com/misconfig/ds002","Status":"FAIL","CauseMetadata":{"Provider":"Dockerfile","StartLine":1,"EndLine":3}},
        {"ID":"DS026","Title":"No HEALTHCHECK defined","Severity":"LOW","Status":"PASS","CauseMetadata":{}}]},
      {"Target":"k8s/old.yaml","Misconfigurations":[{"ID":"KSV001","Title":"x","Severity":"MEDIUM","Status":"FAIL","CauseMetadata":{"StartLine":4}}]}
    ]}"#;

    #[test]
    fn trivy_output_maps_to_findings_for_changed_files_only() {
        let req =
            AnalysisRequest { session_id: None, snapshot_id: SnapshotId("s".into()), root: "/r".into(), files: vec![], base_ref: None };
        let out: TrivyOutput = serde_json::from_str(OUT).unwrap();
        let f = findings(&out, &["Dockerfile".into()], &req, Some("0.58.0".into()));
        assert_eq!(f.len(), 1, "PASS durumları ve değişmemiş dosyalar alınmaz");
        assert_eq!(
            (f[0].source.rule_id.as_str(), f[0].severity, f[0].location.start_line, f[0].location.end_line),
            ("DS002", Severity::Major, Some(1), Some(3))
        );
        assert!(f[0].remediation.guidance.as_deref().unwrap().contains("USER"));
    }

    #[test]
    fn iac_files_are_recognized() {
        for f in ["Dockerfile", "docker/Dockerfile.prod", "api.dockerfile", "infra/main.tf", "k8s/deploy.yaml", "Containerfile"] {
            assert!(is_iac(f), "{f}");
        }
        assert!(!is_iac("src/main.rs"));
    }

    /// Gerçek Trivy ile (QA_TRIVY_BIN tanımlıysa).
    #[tokio::test]
    async fn real_trivy_finds_root_user_in_dockerfile() {
        let Some(bin) = std::env::var_os("QA_TRIVY_BIN") else { return };
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("Dockerfile"), "FROM alpine:3.20\nRUN apk add curl\n").unwrap();
        let p = IacProvider::new(IacConfig { binary: Some(bin.into()), ..Default::default() });
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: d.path().to_string_lossy().into(),
            files: vec!["Dockerfile".into()],
            base_ref: None,
        };
        let r = p.analyze(&req).await.unwrap();
        assert!(r.findings.iter().any(|f| f.source.rule_id == "DS002" || f.source.rule_id == "DS-0002"), "{:?}", r.findings);
    }
}
