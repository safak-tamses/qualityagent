//! Test zorunluluğu (platform Faz 6 "test agent'ları").
//!
//! Değişen her kaynak dosyaya doğrudan ya da dolaylı bağımlı en az bir test dosyası olmalıdır
//! (depo import grafiği, `qa_impact`). Yoksa dosyaya bağlı bir bulgu agent'tan test yazmasını ister.
//! Testin geçmesi ayrı bir doğrulayıcının işidir (`validators`, `coverage`); bu kural test
//! ağının var olduğunu zorlar.

use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use qa_domain::*;
use qa_policy::TestRequirementConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use std::path::Path;

pub const PROVIDER_ID: &str = "test-required";
const TOOL: &str = "qualityagent-test-required";

pub struct TestRequiredProvider {
    sources: GlobSet,
    tests: GlobSet,
}

impl TestRequiredProvider {
    pub fn new(cfg: &TestRequirementConfig) -> Result<Self, ProviderError> {
        let mut b = GlobSetBuilder::new();
        for g in &cfg.sources {
            b.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("testRequirement.sources {g}: {e}")))?);
        }
        for g in &cfg.tests {
            Glob::new(g).map_err(|e| ProviderError::Config(format!("testRequirement.tests {g}: {e}")))?;
        }
        Ok(Self { sources: b.build().map_err(|e| ProviderError::Config(e.to_string()))?, tests: qa_impact::test_set(&cfg.tests) })
    }

    /// Testi olmayan değişen kaynak dosyalar.
    pub fn untested(&self, graph: &qa_impact::Graph, changed: &[String], exists: impl Fn(&str) -> bool) -> Vec<String> {
        changed
            .iter()
            .filter(|f| self.sources.is_match(f.as_str()) && !self.tests.is_match(f.as_str()) && exists(f))
            .filter(|f| graph.impact(std::slice::from_ref(*f), &self.tests).tests.is_empty())
            .cloned()
            .collect()
    }
}

#[async_trait]
impl AnalyzerProvider for TestRequiredProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Test requirement".into(),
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
            supported_languages: vec![
                "javascript".into(),
                "typescript".into(),
                "python".into(),
                "java".into(),
                "kotlin".into(),
                "go".into(),
            ],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root).to_owned();
        let changed = req.files.clone();
        let sources = self.sources.clone();
        let tests = self.tests.clone();
        let untested = tokio::task::spawn_blocking(move || {
            let p = TestRequiredProvider { sources, tests };
            p.untested(&qa_impact::graph_of(&root), &changed, |f| root.join(f).is_file())
        })
        .await
        .map_err(|e| ProviderError::Protocol(e.to_string()))?;
        let findings = untested
            .into_iter()
            .map(|f| Finding {
                id: String::new(),
                source: FindingSource { provider: PROVIDER_ID.into(), tool: TOOL.into(), engine_version: None, rule_id: "test-required:no-test".into() },
                category: FindingCategory::Test,
                severity: Severity::Major,
                confidence: Confidence::Medium,
                status: FindingStatus::Open,
                is_new: true,
                baseline_match: BaselineMatch::Unknown,
                location: Location { path: f.clone(), start_line: None, end_line: None },
                message: format!("{f} changed but no test imports it, directly or through other modules. Add a test that exercises the changed behaviour."),
                snapshot_id: Some(req.snapshot_id.clone()),
                provider_issue_id: None,
                remediation: RemediationHint {
                    allowed: true,
                    scope: "tests".into(),
                    guidance: Some("Write a test file next to the code (e.g. *.test.ts, test_*.py, *_test.go, *Test.java) that imports this module and asserts the new behaviour.".into()),
                },
                raw: None,
            })
            .collect();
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
            display_name: "Test requirement".into(),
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

pub fn build(cfg: &TestRequirementConfig) -> std::sync::Arc<dyn AnalyzerProvider> {
    match TestRequiredProvider::new(cfg) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn changed_sources_need_a_dependent_test() {
        let files: BTreeMap<&str, &str> = [
            ("src/price.ts", "export const p = 1;\n"),
            ("src/cart.ts", "import { p } from './price';\n"),
            ("src/cart.test.ts", "import { c } from './cart';\n"),
            ("src/report.ts", "export const r = 1;\n"),
        ]
        .into();
        let names: Vec<String> = files.keys().map(|s| s.to_string()).collect();
        let g = qa_impact::Graph::build(&names, |f| files.get(f).map(|s| s.to_string()));
        let p = TestRequiredProvider::new(&TestRequirementConfig { sources: vec!["src/**/*.ts".into()], tests: vec![] }).unwrap();
        let changed: Vec<String> =
            ["src/price.ts", "src/report.ts", "src/cart.test.ts", "README.md"].iter().map(|s| s.to_string()).collect();
        assert_eq!(p.untested(&g, &changed, |_| true), ["src/report.ts"]);
        assert!(p.untested(&g, &changed, |f| f != "src/report.ts").is_empty(), "deleted files need no test");
    }
}
