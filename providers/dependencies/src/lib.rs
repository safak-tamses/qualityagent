//! Bağımlılık kabul policy'si (platform §6.6 "Dependency Policy Agent", §6.3 "SBOM & License").
//!
//! Agent'ın bir manifest'e eklediği her yeni doğrudan bağımlılık (taban sürüme göre) şu
//! sırayla denetlenir:
//!
//! 1. `deny` listesindeyse engellenir; `allow` listesi boş değilse ve eşleşmiyorsa engellenir.
//!    `allow` ile eşleşen paket güvenilir sayılır, diğer kontroller atlanır.
//! 2. Popüler bir paketten tek bir düzenlemeyle ayrılıyorsa (typosquat) engellenir.
//! 3. Registry'de yoksa engellenir: AI agent'ları var olmayan paket adları uydurabilir ve
//!    saldırganlar bu adları kaydeder (slopsquatting).
//! 4. İlk yayımı `minAgeDays`'ten yeniyse engellenir: zararlı paketlerin çoğu ilk günlerinde
//!    yakalanıp kaldırılır.
//!
//! Registry'ye ulaşılamazsa analiz hata verir; gate bunu başarı saymaz (fail-closed).

pub mod manifest;
pub mod registry;
pub mod typosquat;

use async_trait::async_trait;
use globset::{Glob, GlobMatcher};
use manifest::Ecosystem;
use qa_domain::*;
use qa_policy::DependencyPolicyConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

pub const PROVIDER_ID: &str = "dependency-policy";
const TOOL: &str = "qualityagent-dependency-policy";
const DEFAULT_MIN_AGE_DAYS: u32 = 14;

struct Pattern {
    eco: Option<String>,
    glob: GlobMatcher,
}

impl Pattern {
    fn parse(s: &str) -> Result<Self, String> {
        let (eco, name) = match s.split_once(':') {
            Some((e, n)) if ["npm", "pypi", "crates", "go"].contains(&e) => (Some(e.to_owned()), n),
            _ => (None, s),
        };
        let glob = Glob::new(name).map_err(|e| format!("{s}: {e}"))?.compile_matcher();
        Ok(Self { eco, glob })
    }

    fn matches(&self, eco: Ecosystem, name: &str) -> bool {
        self.eco.as_deref().is_none_or(|e| e == eco.key())
            && (self.glob.is_match(name) || (eco == Ecosystem::PyPi && self.glob.is_match(manifest::pep503(name))))
    }
}

pub struct DependencyPolicyProvider {
    cfg: DependencyPolicyConfig,
    allow: Vec<Pattern>,
    deny: Vec<Pattern>,
    timeout: Duration,
}

/// Yeni bir bağımlılık ve hangi manifest'e eklendiği.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Added {
    pub eco: Ecosystem,
    pub manifest: String,
    pub name: String,
    pub line: Option<u32>,
}

impl DependencyPolicyProvider {
    pub fn new(cfg: DependencyPolicyConfig) -> Result<Self, ProviderError> {
        let parse = |v: &[String], what: &str| -> Result<Vec<Pattern>, ProviderError> {
            v.iter().map(|s| Pattern::parse(s).map_err(|e| ProviderError::Config(format!("dependencies.{what}: {e}")))).collect()
        };
        Ok(Self { allow: parse(&cfg.allow, "allow")?, deny: parse(&cfg.deny, "deny")?, cfg, timeout: Duration::from_secs(15) })
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = t;
        self
    }

    fn registry_base(&self, eco: Ecosystem) -> String {
        self.cfg.registries.get(eco.key()).cloned().unwrap_or_else(|| registry::default_base(eco).to_owned())
    }

    /// Taban sürüme göre eklenen bağımlılıklar.
    pub async fn added(root: &Path, base: Option<&str>, files: &[String]) -> Vec<Added> {
        let mut out = vec![];
        for f in files {
            let Some(eco) = manifest::ecosystem_of(f) else { continue };
            let Ok(now) = tokio::fs::read_to_string(root.join(f)).await else { continue };
            let before = match base {
                Some(b) => {
                    let o = tokio::process::Command::new("git").arg("-C").arg(root).args(["show", &format!("{b}:{f}")]).output().await;
                    match o {
                        Ok(o) if o.status.success() => manifest::parse(eco, f, &String::from_utf8_lossy(&o.stdout)),
                        _ => BTreeSet::new(),
                    }
                }
                None => BTreeSet::new(),
            };
            for name in manifest::parse(eco, f, &now).difference(&before) {
                out.push(Added { eco, manifest: f.clone(), name: name.clone(), line: manifest::line_of(&now, name) });
            }
        }
        out.sort();
        out
    }

    /// Bir bağımlılığın ağ gerektirmeyen kontrolleri. `Ok(true)`: güvenilir (allow), registry
    /// kontrolüne gerek yok.
    fn static_checks(&self, a: &Added) -> Result<bool, (String, Severity, String, String)> {
        if self.deny.iter().any(|p| p.matches(a.eco, &a.name)) {
            return Err((
                "dependency:denied".into(),
                Severity::Blocker,
                format!("{} is on the organization's deny list for {}.", a.name, a.eco.key()),
                "Remove the dependency and use an approved alternative.".into(),
            ));
        }
        if !self.allow.is_empty() {
            if self.allow.iter().any(|p| p.matches(a.eco, &a.name)) {
                return Ok(true);
            }
            return Err((
                "dependency:not-allowed".into(),
                Severity::Critical,
                format!("{} is not on the approved dependency list for {}.", a.name, a.eco.key()),
                "Use an approved package, or ask the owners of the QualityAgent policy to add this one to dependencies.allow.".into(),
            ));
        }
        if self.cfg.typosquat.unwrap_or(true)
            && let Some(p) = typosquat::imitates(a.eco, &a.name)
        {
            return Err((
                "dependency:typosquat".into(),
                Severity::Critical,
                format!("{} differs by one character from the popular package {p}; it may be a typosquat.", a.name),
                format!("If you meant {p}, use that name. If {} is really intended, add it to dependencies.allow.", a.name),
            ));
        }
        Ok(false)
    }

    async fn check(&self, a: &Added) -> Result<Option<(String, Severity, String, String)>, ProviderError> {
        match self.static_checks(a) {
            Err(f) => return Ok(Some(f)),
            Ok(true) => return Ok(None),
            Ok(false) => {}
        }
        if !self.cfg.registry.unwrap_or(true) {
            return Ok(None);
        }
        let (eco, base, name, timeout) = (a.eco, self.registry_base(a.eco), a.name.clone(), self.timeout);
        let r = tokio::task::spawn_blocking(move || registry::lookup(eco, &base, &name, timeout))
            .await
            .map_err(|e| ProviderError::Protocol(e.to_string()))?
            .map_err(ProviderError::Unavailable)?;
        Ok(match r {
            registry::Lookup::NotFound => Some((
                "dependency:not-found".into(),
                Severity::Blocker,
                format!(
                    "{} is not published on {}. AI agents sometimes invent package names, and attackers register them (slopsquatting).",
                    a.name,
                    a.eco.label()
                ),
                "Use an existing, well-known package for this purpose, or implement the code without the dependency.".into(),
            )),
            registry::Lookup::Published(Some(first)) => {
                let min = self.cfg.min_age_days.unwrap_or(DEFAULT_MIN_AGE_DAYS);
                let age = (::time::OffsetDateTime::now_utc() - first).whole_days();
                (min > 0 && age < i64::from(min)).then(|| {
                    (
                        "dependency:too-new".into(),
                        Severity::Critical,
                        format!("{} was first published {age} day(s) ago; the policy requires at least {min}.", a.name),
                        "Pick an established package. Malicious packages are usually caught and removed within days of publication.".into(),
                    )
                })
            }
            registry::Lookup::Published(None) => None,
        })
    }
}

fn finding(req: &AnalysisRequest, a: &Added, (rule, severity, message, guidance): (String, Severity, String, String)) -> Finding {
    Finding {
        id: String::new(),
        source: FindingSource { provider: PROVIDER_ID.into(), tool: TOOL.into(), engine_version: None, rule_id: rule },
        category: FindingCategory::Vulnerability,
        severity,
        confidence: Confidence::High,
        status: FindingStatus::Open,
        is_new: true,
        baseline_match: BaselineMatch::None,
        location: Location { path: a.manifest.clone(), start_line: a.line, end_line: a.line },
        message,
        snapshot_id: Some(req.snapshot_id.clone()),
        provider_issue_id: None,
        remediation: RemediationHint { allowed: true, scope: "dependency-manifest-and-lockfile".into(), guidance: Some(guidance) },
        raw: None,
    }
}

#[async_trait]
impl AnalyzerProvider for DependencyPolicyProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Dependency policy".into(),
            tool: TOOL.into(),
            category: "project-check".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec![],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let added = Self::added(root, req.base_ref.as_deref(), &req.files).await;
        let mut findings = vec![];
        for a in &added {
            if let Some(f) = self.check(a).await? {
                findings.push(finding(req, a, f));
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: req.files.clone(),
            skipped_files: vec![],
            findings,
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

/// Konfigürasyon geçersizse her analiz hata verir (fail-closed).
struct Invalid(String);

#[async_trait]
impl AnalyzerProvider for Invalid {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Dependency policy".into(),
            tool: TOOL.into(),
            category: "project-check".into(),
        }
    }
    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Unhealthy { reason: self.0.clone() }
    }
    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Err(ProviderError::Config(self.0.clone()))
    }
    async fn analyze(&self, _req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        Err(ProviderError::Config(self.0.clone()))
    }
}

pub fn build(cfg: &DependencyPolicyConfig, timeout: Duration) -> std::sync::Arc<dyn AnalyzerProvider> {
    match DependencyPolicyProvider::new(cfg.clone()) {
        Ok(p) => std::sync::Arc::new(p.with_timeout(timeout)),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
