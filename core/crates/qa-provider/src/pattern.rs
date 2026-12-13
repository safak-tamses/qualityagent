//! Kural tabanlı deterministik provider. Her kural bir regex'tir; eşleşen her
//! satır bir bulgu üretir. Satır sonuna `qa-ignore` yazmak bir şeyi bastırmaz
//! (agent'ın bulguyu susturmasını engellemek için bilinçli olarak desteklenmez).

use crate::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use async_trait::async_trait;
use qa_domain::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternRule {
    pub rule_id: String,
    pub pattern: String,
    pub message: String,
    pub severity: Severity,
    /// Yalnızca bu uzantılara uygulanır (boş = hepsi).
    #[serde(default)]
    pub extensions: Vec<String>,
}

pub struct PatternProvider {
    id: String,
    rules: Vec<(PatternRule, Regex)>,
}

impl PatternProvider {
    pub fn new(id: impl Into<String>, rules: Vec<PatternRule>) -> Result<Self, ProviderError> {
        let rules = rules
            .into_iter()
            .map(|r| {
                let re = Regex::new(&r.pattern).map_err(|e| ProviderError::Config(format!("{}: {e}", r.rule_id)))?;
                Ok((r, re))
            })
            .collect::<Result<_, ProviderError>>()?;
        Ok(Self { id: id.into(), rules })
    }

    /// Demo ve testler için küçük, dil bağımsız bir kural seti.
    pub fn demo() -> Self {
        let r = |id: &str, p: &str, m: &str, s| PatternRule {
            rule_id: id.into(),
            pattern: p.into(),
            message: m.into(),
            severity: s,
            extensions: vec![],
        };
        Self::new(
            "pattern",
            vec![
                r("qa:no-todo", r"\bTODO\b", "Complete the task associated to this 'TODO' comment.", Severity::Info),
                r("qa:no-eval", r"\b(eval|Function)\s*\(", "Make sure that this dynamic code execution is safe.", Severity::Critical),
                r(
                    "qa:no-hardcoded-password",
                    r#"(?i)password\s*[:=]\s*["'][^"']+["']"#,
                    "Remove this hard-coded password.",
                    Severity::Blocker,
                ),
                r("qa:no-console", r"\bconsole\.log\s*\(", "Remove this logging statement.", Severity::Minor),
            ],
        )
        .expect("demo kuralları geçerli")
    }
}

#[async_trait]
impl AnalyzerProvider for PatternProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: self.id.clone(),
            display_name: "Pattern rules".into(),
            tool: "qualityagent-pattern".into(),
            category: "code-quality".into(),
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
            supported_languages: vec!["*".into()],
            assurance_level: AssuranceLevel::IdeLocal,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let mut findings = vec![];
        let mut analyzed = vec![];
        let mut skipped = vec![];
        for rel in &req.files {
            let content = match std::fs::read(root.join(rel)) {
                Ok(b) => match String::from_utf8(b) {
                    Ok(s) => s,
                    Err(_) => {
                        skipped.push(SkippedFile { path: rel.clone(), reason: "binary".into(), not_applicable: false });
                        continue;
                    }
                },
                Err(e) => {
                    skipped.push(SkippedFile { path: rel.clone(), reason: e.to_string(), not_applicable: false });
                    continue;
                }
            };
            let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("");
            for (rule, re) in &self.rules {
                if !rule.extensions.is_empty() && !rule.extensions.iter().any(|e| e == ext) {
                    continue;
                }
                for (i, line) in content.lines().enumerate() {
                    if re.is_match(line) {
                        let n = i as u32 + 1;
                        findings.push(Finding {
                            id: String::new(),
                            source: FindingSource {
                                provider: self.id.clone(),
                                tool: "qualityagent-pattern".into(),
                                engine_version: Some(env!("CARGO_PKG_VERSION").into()),
                                rule_id: rule.rule_id.clone(),
                            },
                            category: FindingCategory::CodeQuality,
                            severity: rule.severity,
                            confidence: Confidence::High,
                            status: FindingStatus::Open,
                            is_new: false,
                            baseline_match: BaselineMatch::Unknown,
                            location: Location { path: rel.clone(), start_line: Some(n), end_line: Some(n) },
                            message: rule.message.clone(),
                            snapshot_id: Some(req.snapshot_id.clone()),
                            provider_issue_id: None,
                            remediation: RemediationHint::default(),
                            raw: None,
                        });
                    }
                }
            }
            analyzed.push(rel.clone());
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: self.id.clone(),
            assurance_level: AssuranceLevel::IdeLocal,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: analyzed,
            skipped_files: skipped,
            findings,
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn finds_rules_and_reports_missing_files_as_skipped() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.js"), "ok();\neval(x);\nconst password = \"hunter2\";\n").unwrap();
        let p = PatternProvider::demo();
        let r = p
            .analyze(&AnalysisRequest {
                session_id: None,
                snapshot_id: SnapshotId("sha256:x".into()),
                root: d.path().to_string_lossy().into(),
                files: vec!["a.js".into(), "missing.js".into()],
                base_ref: None,
            })
            .await
            .unwrap();
        let rules: Vec<_> = r.findings.iter().map(|f| (f.source.rule_id.as_str(), f.location.start_line)).collect();
        assert_eq!(rules, vec![("qa:no-eval", Some(2)), ("qa:no-hardcoded-password", Some(3))]);
        assert_eq!(r.analyzed_files, vec!["a.js".to_string()]);
        assert_eq!(r.skipped_files[0].path, "missing.js");
    }
}
