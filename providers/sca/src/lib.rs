//! SCA provider'ı (platform §6.3 "Dependency / SCA Agent"): OSV-Scanner ile bağımlılık açıkları.
//!
//! - Yalnızca değişen **lockfile'lar** taranır (`osv-scanner scan source -L <lockfile> --format json`).
//!   Diğer dosyalar kapsam dışıdır (`not_applicable`): bağımlılık değişmediyse yeni açık da yoktur.
//! - Her (paket, açık grubu) için bir bulgu üretilir. Kural kimliği `osv:<GHSA/CVE…>`, konum lockfile'dır;
//!   mesaj paket@sürümü içerir, böylece aynı açık taban lockfile'da da varsa yeni sayılmaz.
//! - OSV-Scanner paket adlarını ve sürümlerini `api.osv.dev`'e sorar. Ağsız ortamlarda
//!   `QA_OSV_ARGS="--offline-vulnerabilities --download-offline-databases"` (ya da önceden indirilmiş
//!   veritabanı) kullanılır.
//! - Motor bulunamazsa provider `Unhealthy` döner; `auto` modu provider'ı yalnızca motor varsa kaydeder.
//! - `sbom` modülü dış araç gerektirmeden lockfile'lardan CycloneDX SBOM üretir.

pub mod sbom;

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROVIDER_ID: &str = "sca";

/// OSV-Scanner'ın tanıdığı lockfile/manifest adları.
pub const LOCKFILES: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lock",
    "poetry.lock",
    "uv.lock",
    "Pipfile.lock",
    "pdm.lock",
    "requirements.txt",
    "go.mod",
    "Gemfile.lock",
    "composer.lock",
    "pom.xml",
    "gradle.lockfile",
    "buildscript-gradle.lockfile",
    "packages.lock.json",
    "pubspec.lock",
    "mix.lock",
    "renv.lock",
    "conan.lock",
];

pub fn is_lockfile(rel: &str) -> bool {
    Path::new(rel).file_name().and_then(|n| n.to_str()).is_some_and(|n| LOCKFILES.contains(&n))
}

#[derive(Clone, Debug, Default)]
pub struct ScaConfig {
    /// `osv-scanner` ikilisi; `None` ise PATH ve `~/.qualityagent/bin` aranır.
    pub binary: Option<PathBuf>,
    /// Ek argümanlar (ör. çevrimdışı veritabanı).
    pub extra_args: Vec<String>,
    pub timeout: Option<Duration>,
    pub home: Option<PathBuf>,
}

impl ScaConfig {
    /// `QA_OSV_BIN` ve `QA_OSV_ARGS` ortam değişkenlerini uygular.
    pub fn from_env(mut self) -> Self {
        if let Some(b) = std::env::var_os("QA_OSV_BIN") {
            self.binary = Some(PathBuf::from(b));
        }
        if let Ok(a) = std::env::var("QA_OSV_ARGS") {
            self.extra_args = a.split_whitespace().map(str::to_owned).collect();
        }
        self
    }
}

pub fn find_engine(cfg: &ScaConfig) -> Option<PathBuf> {
    if let Some(b) = &cfg.binary {
        return b.is_file().then(|| b.clone());
    }
    let mut dirs: Vec<PathBuf> = cfg.home.iter().map(|h| h.join("bin")).collect();
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs.iter().map(|d| d.join("osv-scanner")).find(|p| p.is_file())
}

pub struct ScaProvider {
    cfg: ScaConfig,
    engine: Option<PathBuf>,
}

impl ScaProvider {
    pub fn new(cfg: ScaConfig) -> Self {
        let engine = find_engine(&cfg);
        Self { cfg, engine }
    }

    pub fn engine_available(&self) -> bool {
        self.engine.is_some()
    }
}

// ---------------------------------------------------------------- JSON çıktısı

#[derive(Debug, Default, Deserialize)]
pub struct OsvOutput {
    #[serde(default)]
    pub results: Vec<OsvResult>,
}

#[derive(Debug, Deserialize)]
pub struct OsvResult {
    pub source: OsvSource,
    #[serde(default)]
    pub packages: Vec<OsvPackage>,
}

#[derive(Debug, Deserialize)]
pub struct OsvSource {
    pub path: String,
}

#[derive(Debug, Deserialize)]
pub struct OsvPackage {
    pub package: OsvPkgInfo,
    #[serde(default)]
    pub vulnerabilities: Vec<serde_json::Value>,
    #[serde(default)]
    pub groups: Vec<OsvGroup>,
}

#[derive(Debug, Deserialize)]
pub struct OsvPkgInfo {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub ecosystem: String,
}

#[derive(Debug, Deserialize)]
pub struct OsvGroup {
    pub ids: Vec<String>,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub max_severity: String,
}

fn severity_of(cvss: &str) -> Severity {
    match cvss.parse::<f32>() {
        Ok(s) if s >= 9.0 => Severity::Blocker,
        Ok(s) if s >= 7.0 => Severity::Critical,
        Ok(s) if s >= 4.0 => Severity::Major,
        Ok(_) => Severity::Minor,
        // Puanı olmayan açıklar da engeller: bilinmeyen önem düşük sayılmaz.
        Err(_) => Severity::Major,
    }
}

/// Açığın bu paket için düzeltildiği sürümler.
fn fixed_versions(vulns: &[serde_json::Value], ids: &[String], pkg: &str) -> Vec<String> {
    let mut out = vec![];
    for v in vulns.iter().filter(|v| v.get("id").and_then(|i| i.as_str()).is_some_and(|i| ids.iter().any(|x| x == i))) {
        for a in v.get("affected").and_then(|a| a.as_array()).into_iter().flatten() {
            if a.pointer("/package/name").and_then(|n| n.as_str()) != Some(pkg) {
                continue;
            }
            for r in a.get("ranges").and_then(|r| r.as_array()).into_iter().flatten() {
                for e in r.get("events").and_then(|e| e.as_array()).into_iter().flatten() {
                    if let Some(f) = e.get("fixed").and_then(|f| f.as_str()) {
                        out.push(f.to_owned());
                    }
                }
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn informational_only(vulns: &[serde_json::Value], ids: &[String]) -> bool {
    let in_group: Vec<_> =
        vulns.iter().filter(|v| v.get("id").and_then(|i| i.as_str()).is_some_and(|i| ids.iter().any(|x| x == i))).collect();
    !in_group.is_empty()
        && in_group.iter().all(|v| {
            v.get("affected")
                .and_then(|a| a.as_array())
                .into_iter()
                .flatten()
                .any(|a| a.pointer("/database_specific/informational").and_then(|i| i.as_str()).is_some_and(|i| i == "unmaintained"))
        })
}

fn summary_of(vulns: &[serde_json::Value], ids: &[String]) -> Option<String> {
    vulns
        .iter()
        .find(|v| v.get("id").and_then(|i| i.as_str()).is_some_and(|i| ids.iter().any(|x| x == i)))
        .and_then(|v| v.get("summary").and_then(|s| s.as_str()))
        .map(str::to_owned)
}

fn rel_path(root: &Path, p: &str) -> String {
    let p = Path::new(p);
    let canon_root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_owned());
    let canon = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    canon.strip_prefix(&canon_root).or_else(|_| p.strip_prefix(root)).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

pub fn normalize(req: &AnalysisRequest, out: OsvOutput, targets: &[String]) -> AnalysisResult {
    let root = Path::new(&req.root);
    let mut findings = vec![];
    for r in out.results {
        let path = rel_path(root, &r.source.path);
        for p in r.packages {
            for g in &p.groups {
                let Some(primary) = g.ids.first() else { continue };
                // "Bakımsız" gibi bilgilendirme kayıtları açık değildir; gate'i engellemez.
                if informational_only(&p.vulnerabilities, &g.ids) {
                    continue;
                }
                let cve = g.aliases.iter().find(|a| a.starts_with("CVE-")).cloned();
                let fixed = fixed_versions(&p.vulnerabilities, &g.ids, &p.package.name);
                let summary = summary_of(&p.vulnerabilities, &g.ids).unwrap_or_else(|| "known vulnerability".into());
                let label = cve.as_deref().map_or_else(|| primary.clone(), |c| format!("{primary}, {c}"));
                // OSV `MAL-` kayıtları zararlı paketlerdir (OpenSSF malicious-packages): sürüm
                // yükseltmek çözüm değildir, paket kaldırılır.
                let malicious = g.ids.iter().chain(&g.aliases).any(|i| i.starts_with("MAL-"));
                let guidance = if malicious {
                    format!(
                        "{} is a known malicious package. Remove it from the manifest and lockfile, do not run its install scripts, and rotate any credentials the environment exposed.",
                        p.package.name
                    )
                } else if fixed.is_empty() {
                    format!("No fixed version of {} is published: replace the dependency or remove the vulnerable usage.", p.package.name)
                } else {
                    format!(
                        "Upgrade {} to {} or later (update the manifest and regenerate {path}); do not ignore the advisory.",
                        p.package.name,
                        fixed.join(" / ")
                    )
                };
                findings.push(Finding {
                    id: String::new(),
                    source: FindingSource {
                        provider: PROVIDER_ID.into(),
                        tool: "osv-scanner".into(),
                        engine_version: None,
                        rule_id: if malicious { "osv:malicious-package".into() } else { format!("osv:{primary}") },
                    },
                    category: FindingCategory::Vulnerability,
                    severity: if malicious { Severity::Blocker } else { severity_of(&g.max_severity) },
                    confidence: Confidence::High,
                    status: FindingStatus::Open,
                    is_new: false,
                    baseline_match: BaselineMatch::Unknown,
                    location: Location { path: path.clone(), start_line: None, end_line: None },
                    message: format!("{}@{} ({}): {summary} [{label}]", p.package.name, p.package.version, p.package.ecosystem),
                    snapshot_id: Some(req.snapshot_id.clone()),
                    provider_issue_id: Some(primary.clone()),
                    remediation: RemediationHint {
                        allowed: true,
                        scope: "dependency-manifest-and-lockfile".into(),
                        guidance: Some(guidance),
                    },
                    raw: None,
                });
            }
        }
    }
    AnalysisResult {
        analysis_id: AnalysisId::generate(),
        provider_id: PROVIDER_ID.into(),
        assurance_level: AssuranceLevel::ServerAnalysis,
        snapshot_id: req.snapshot_id.clone(),
        analyzed_files: targets.to_vec(),
        skipped_files: vec![],
        findings,
        completed: true,
        started_at: Timestamp::now(),
        finished_at: Timestamp::now(),
        raw: None,
    }
}

#[async_trait]
impl AnalyzerProvider for ScaProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Dependencies (OSV-Scanner)".into(),
            tool: "osv-scanner".into(),
            category: "security".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        match &self.engine {
            Some(_) => ProviderHealth::Healthy,
            None => ProviderHealth::Unhealthy { reason: "osv-scanner not found: install it or put it in ~/.qualityagent/bin".into() },
        }
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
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
        let mut targets = vec![];
        let mut skipped = vec![];
        for f in &req.files {
            if !is_lockfile(f) {
                skipped.push(SkippedFile { path: f.clone(), reason: "not a dependency lockfile".into(), not_applicable: true });
            } else if !root.join(f).is_file() {
                skipped.push(SkippedFile { path: f.clone(), reason: "file does not exist".into(), not_applicable: true });
            } else {
                targets.push(f.clone());
            }
        }
        let mut result = if targets.is_empty() {
            normalize(req, OsvOutput::default(), &[])
        } else {
            let Some(bin) = &self.engine else {
                return Err(ProviderError::Unavailable("osv-scanner not found".into()));
            };
            let mut cmd = tokio::process::Command::new(bin);
            cmd.current_dir(root).args(["scan", "source", "--format", "json"]).args(&self.cfg.extra_args).kill_on_drop(true);
            for t in &targets {
                cmd.arg("-L").arg(t);
            }
            let fut = cmd.output();
            let out = match self.cfg.timeout {
                Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?,
                None => fut.await,
            }
            .map_err(|e| ProviderError::Unavailable(format!("osv-scanner: {e}")))?;
            // 0 = açık yok, 1 = açık var, 128 = paket bulunamadı; diğerleri hata.
            match out.status.code().unwrap_or(-1) {
                0 | 1 => {
                    let parsed: OsvOutput = serde_json::from_slice(&out.stdout)
                        .map_err(|e| ProviderError::Protocol(format!("osv-scanner: invalid JSON output: {e}")))?;
                    normalize(req, parsed, &targets)
                }
                128 => normalize(req, OsvOutput::default(), &targets),
                code => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    let tail: Vec<&str> = stderr.lines().rev().take(5).collect();
                    return Err(ProviderError::Protocol(format!(
                        "osv-scanner exited with {code}: {}",
                        tail.into_iter().rev().collect::<Vec<_>>().join("\n")
                    )));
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

    fn req(root: &Path, files: &[&str]) -> AnalysisRequest {
        AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: root.to_string_lossy().into(),
            files: files.iter().map(|s| s.to_string()).collect(),
            base_ref: None,
        }
    }

    const SAMPLE: &str = r#"{"results":[{"source":{"path":"ROOT/web/package-lock.json","type":"lockfile"},"packages":[
      {"package":{"name":"lodash","version":"4.17.15","ecosystem":"npm"},
       "vulnerabilities":[{"id":"GHSA-35jh-r3h4-6jhm","summary":"Command Injection in lodash",
         "affected":[{"package":{"name":"lodash","ecosystem":"npm"},"ranges":[{"type":"SEMVER","events":[{"introduced":"0"},{"fixed":"4.17.21"}]}]}]}],
       "groups":[{"ids":["GHSA-35jh-r3h4-6jhm"],"aliases":["CVE-2021-23337","GHSA-35jh-r3h4-6jhm"],"max_severity":"7.2"},
                 {"ids":["GHSA-x"],"aliases":[],"max_severity":""},
                 {"ids":["RUSTSEC-0"],"aliases":[],"max_severity":""}]},
      {"package":{"name":"lodahs","version":"1.0.0","ecosystem":"npm"},
       "vulnerabilities":[{"id":"MAL-2025-1","summary":"Malicious code in lodahs (npm)"}],
       "groups":[{"ids":["MAL-2025-1"],"aliases":[],"max_severity":""}]},
      {"package":{"name":"chrono","version":"0.4.45","ecosystem":"crates.io"},
       "vulnerabilities":[{"id":"RUSTSEC-1","summary":"chrono is unmaintained","affected":[{"package":{"name":"chrono"},"database_specific":{"informational":"unmaintained"}}]}],
       "groups":[{"ids":["RUSTSEC-1"],"aliases":[],"max_severity":""}]}]}]}"#;

    #[test]
    fn osv_output_is_normalized() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("web")).unwrap();
        std::fs::write(dir.path().join("web/package-lock.json"), "{}").unwrap();
        let json = SAMPLE.replace("ROOT", serde_json::to_string(&dir.path().to_string_lossy()).unwrap().trim_matches('"'));
        let r = normalize(
            &req(dir.path(), &["web/package-lock.json"]),
            serde_json::from_str(&json).unwrap(),
            &["web/package-lock.json".into()],
        );
        assert_eq!(r.findings.len(), 4, "bakımsız paket uyarısı bulgu değildir");
        let mal = r.findings.iter().find(|f| f.message.starts_with("lodahs@")).unwrap();
        assert_eq!((mal.source.rule_id.as_str(), mal.severity), ("osv:malicious-package", Severity::Blocker));
        assert!(mal.remediation.guidance.as_deref().unwrap().contains("Remove it"));
        let f = &r.findings[0];
        assert_eq!(f.source.rule_id, "osv:GHSA-35jh-r3h4-6jhm");
        assert_eq!(f.location.path, "web/package-lock.json");
        assert_eq!(f.severity, Severity::Critical);
        assert!(
            f.message.starts_with("lodash@4.17.15 (npm): Command Injection in lodash [GHSA-35jh-r3h4-6jhm, CVE-2021-23337]"),
            "{}",
            f.message
        );
        assert!(f.remediation.guidance.as_deref().unwrap().contains("4.17.21"));
        assert_eq!(r.findings[1].severity, Severity::Major, "puansız açık düşük sayılmaz");
    }

    #[tokio::test]
    async fn non_lockfiles_are_out_of_scope_and_missing_engine_is_unhealthy() {
        let dir = tempfile::tempdir().unwrap();
        let p = ScaProvider::new(ScaConfig { binary: Some(dir.path().join("nope")), ..Default::default() });
        assert!(matches!(p.health().await, ProviderHealth::Unhealthy { .. }));
        // Lockfile değişmediyse motor gerekmez: bütün dosyalar kapsam dışı.
        let r = p.analyze(&req(dir.path(), &["src/a.js"])).await.unwrap();
        assert!(r.findings.is_empty() && r.analyzed_files.is_empty());
        assert!(r.skipped_files.iter().all(|s| s.not_applicable));
        std::fs::write(dir.path().join("Cargo.lock"), "").unwrap();
        assert!(p.analyze(&req(dir.path(), &["Cargo.lock"])).await.is_err());
    }

    /// `QA_OSV_BIN` verildiğinde gerçek OSV-Scanner ile (ağ gerekir).
    #[tokio::test]
    async fn real_engine_finds_vulnerable_lodash() {
        let Some(bin) = std::env::var_os("QA_OSV_BIN") else { return };
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package-lock.json"),
            r#"{"name":"d","version":"1.0.0","lockfileVersion":3,"requires":true,"packages":{"":{"name":"d","version":"1.0.0"},"node_modules/lodash":{"version":"4.17.15","resolved":"https://registry.npmjs.org/lodash/-/lodash-4.17.15.tgz"}}}"#,
        )
        .unwrap();
        let p = ScaProvider::new(ScaConfig { binary: Some(bin.into()), ..Default::default() });
        let r = p.analyze(&req(dir.path(), &["package-lock.json", "README.md"])).await.unwrap();
        assert!(r.completed);
        assert_eq!(r.analyzed_files, vec!["package-lock.json".to_string()]);
        assert!(r.findings.iter().any(|f| f.source.rule_id == "osv:GHSA-35jh-r3h4-6jhm"), "{:#?}", r.findings);
        assert!(r.findings.iter().all(|f| f.location.path == "package-lock.json"));
    }
}
