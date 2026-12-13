//! Operasyonel hazırlık gate'i (platform Faz 6 "SLO ve runbook agent'ları").
//!
//! Değişiklikte eklenen satırlardan üç şeyi çıkarır ve belgelerle karşılaştırır:
//! - yeni okunan bir ortam değişkeni runbook'ta geçmeli (`operations:env-undocumented`);
//! - yeni bir HTTP endpoint'in yolu SLO dosyasında geçmeli (`operations:endpoint-without-slo`);
//! - yeni bir Kubernetes iş yükü (Deployment, CronJob…) eklenince runbook aynı değişiklikte
//!   güncellenmeli (`operations:runbook-not-updated`).
//!
//! Denetimler bilinçli olarak sözdizimseldir: belgenin doğruluğunu değil, varlığını zorlar.

use async_trait::async_trait;
use qa_domain::*;
use qa_policy::OperationsConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::path::Path;

pub const PROVIDER_ID: &str = "operations";
const TOOL: &str = "qualityagent-operations";

pub struct Extractors {
    env: Regex,
    endpoint: Regex,
    workload: Regex,
}

impl Default for Extractors {
    fn default() -> Self {
        Self::new()
    }
}

impl Extractors {
    #[allow(clippy::unwrap_used)] // sabit, testli kalıplar
    pub fn new() -> Self {
        const N: &str = r"([A-Z][A-Z0-9_]*[A-Z0-9])";
        let env = [
            format!(r"process\.env\.{N}\b"),
            format!(r#"process\.env\[\s*['"]{N}['"]"#),
            format!(r"import\.meta\.env\.{N}\b"),
            format!(r#"os\.environ(?:\.get)?\s*[\[(]\s*['"]{N}['"]"#),
            format!(r#"os\.getenv\(\s*['"]{N}['"]"#),
            format!(r#"System\.getenv\(\s*"{N}""#),
            format!(r#"os\.(?:Getenv|LookupEnv)\(\s*"{N}""#),
            format!(r#"env::var(?:_os)?\(\s*"{N}""#),
            format!(r#"GetEnvironmentVariable\(\s*"{N}""#),
            format!(r#"ENV\[\s*['"]{N}['"]"#),
        ]
        .join("|");
        let endpoint = [
            r#"\b(?:app|router|api|server)\.(?:get|post|put|delete|patch)\s*\(\s*['"`](/[^'"`]*)"#,
            r#"@\w+\.(?:route|get|post|put|delete|patch)\(\s*['"](/[^'"]*)"#,
            r#"@(?:Get|Post|Put|Delete|Patch|Request)Mapping\(\s*(?:(?:value|path)\s*=\s*)?"(/[^"]*)""#,
            r#"\bHandleFunc\(\s*"(/[^"]*)""#,
            r#"\.(?:GET|POST|PUT|DELETE|PATCH)\(\s*"(/[^"]*)""#,
            r#"\[Http(?:Get|Post|Put|Delete|Patch)\(\s*"(/?[^"]*)""#,
        ]
        .join("|");
        Self {
            env: Regex::new(&env).unwrap(),
            endpoint: Regex::new(&endpoint).unwrap(),
            workload: Regex::new(r"^\s*kind:\s*(Deployment|StatefulSet|DaemonSet|CronJob|Job)\s*$").unwrap(),
        }
    }

    fn first(re: &Regex, line: &str) -> Vec<String> {
        re.captures_iter(line).filter_map(|c| c.iter().skip(1).flatten().next().map(|m| m.as_str().to_owned())).collect()
    }

    pub fn env_vars(&self, line: &str) -> Vec<String> {
        Self::first(&self.env, line)
    }

    pub fn endpoints(&self, line: &str) -> Vec<String> {
        Self::first(&self.endpoint, line)
    }

    pub fn workload(&self, path: &str, line: &str) -> Option<String> {
        let yaml = path.ends_with(".yaml") || path.ends_with(".yml");
        yaml.then(|| self.workload.captures(line).map(|c| c[1].to_owned())).flatten()
    }
}

/// İhlal: (kural, dosya, satır, mesaj).
pub type Violation = (&'static str, String, u32, String);

pub fn check(
    cfg: &OperationsConfig,
    x: &Extractors,
    added: &qa_provider::diff::AddedLines,
    runbook: Option<&str>,
    slo: Option<&str>,
) -> Vec<Violation> {
    let mut out = vec![];
    let runbook_updated = cfg.runbook.as_ref().is_some_and(|r| added.get(r).is_some_and(|l| !l.is_empty()));
    let word = |text: &str, w: &str| {
        text.match_indices(w).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + w.len()..].chars().next();
            let ident = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
            !ident(before) && !ident(after)
        })
    };
    for (f, lines) in added {
        if Some(f) == cfg.runbook.as_ref() || Some(f) == cfg.slo.as_ref() {
            continue;
        }
        for (n, l) in lines {
            if let (Some(rb), Some(text)) = (&cfg.runbook, runbook) {
                for v in x.env_vars(l) {
                    if !word(text, &v) {
                        out.push(("operations:env-undocumented", f.clone(), *n, format!("New environment variable {v} is not described in {rb}. Add what it configures, its default and who sets it in each environment.")));
                    }
                }
            }
            if let (Some(sf), Some(text)) = (&cfg.slo, slo) {
                for e in x.endpoints(l) {
                    if !text.contains(e.as_str()) {
                        out.push((
                            "operations:endpoint-without-slo",
                            f.clone(),
                            *n,
                            format!("New endpoint {e} has no SLO in {sf}. Add an availability and latency objective that names {e}."),
                        ));
                    }
                }
            }
            if let (Some(rb), Some(kind)) = (&cfg.runbook, x.workload(f, l))
                && !runbook_updated
            {
                out.push((
                    "operations:runbook-not-updated",
                    f.clone(),
                    *n,
                    format!("New {kind} added but {rb} was not updated. Describe how to deploy, scale, roll back and debug it."),
                ));
            }
        }
    }
    out
}

pub struct OperationsProvider {
    cfg: OperationsConfig,
    x: Extractors,
}

impl OperationsProvider {
    pub fn new(cfg: OperationsConfig) -> Self {
        Self { cfg, x: Extractors::new() }
    }
}

#[async_trait]
impl AnalyzerProvider for OperationsProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Operational readiness".into(),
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
            supported_languages: vec!["*".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let added = qa_provider::diff::added_lines(root, req.base_ref.as_deref(), &req.files).await?;
        let read = |p: &Option<String>| p.as_ref().map(|p| std::fs::read_to_string(root.join(p)).unwrap_or_default());
        let (runbook, slo) = (read(&self.cfg.runbook), read(&self.cfg.slo));
        let findings = check(&self.cfg, &self.x, &added, runbook.as_deref(), slo.as_deref())
            .into_iter()
            .map(|(rule, path, line, message)| Finding {
                id: String::new(),
                source: FindingSource { provider: PROVIDER_ID.into(), tool: TOOL.into(), engine_version: None, rule_id: rule.into() },
                category: FindingCategory::Reliability,
                severity: Severity::Major,
                confidence: Confidence::Medium,
                status: FindingStatus::Open,
                is_new: true,
                baseline_match: BaselineMatch::Unknown,
                location: Location { path, start_line: Some(line), end_line: Some(line) },
                message: message.clone(),
                snapshot_id: Some(req.snapshot_id.clone()),
                provider_issue_id: None,
                remediation: RemediationHint { allowed: true, scope: "operations-docs".into(), guidance: Some(message) },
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn extractors() {
        let x = Extractors::new();
        assert_eq!(x.env_vars("const u = process.env.DATABASE_URL ?? process.env['REDIS_HOST'];"), ["DATABASE_URL", "REDIS_HOST"]);
        assert_eq!(x.env_vars("key = os.environ.get('API_KEY'); t = os.getenv(\"TIMEOUT_MS\")"), ["API_KEY", "TIMEOUT_MS"]);
        assert_eq!(x.env_vars("String s = System.getenv(\"SMTP_HOST\"); v := os.Getenv(\"PORT\")"), ["SMTP_HOST", "PORT"]);
        assert!(x.env_vars("process.env.NODE_ENV_lower").is_empty() || x.env_vars("process.env.NODE_ENV_lower") == ["NODE_ENV"]);
        assert_eq!(x.endpoints("router.post('/orders/:id/cancel', cancel)"), ["/orders/:id/cancel"]);
        assert_eq!(x.endpoints("@app.get(\"/health\")"), ["/health"]);
        assert_eq!(x.endpoints("@PostMapping(value = \"/api/v1/pay\")"), ["/api/v1/pay"]);
        assert_eq!(x.endpoints("http.HandleFunc(\"/metrics\", h)"), ["/metrics"]);
        assert!(x.endpoints("const route = '/not/an/endpoint';").is_empty());
        assert_eq!(x.workload("k8s/worker.yaml", "kind: CronJob"), Some("CronJob".into()));
        assert_eq!(x.workload("k8s/worker.yaml", "kind: ConfigMap"), None);
    }

    #[test]
    fn missing_docs_are_reported_per_line() {
        let cfg = OperationsConfig { runbook: Some("docs/runbook.md".into()), slo: Some("slo.yaml".into()) };
        let mut added = qa_provider::diff::AddedLines::new();
        added.insert(
            "src/app.ts".into(),
            vec![
                (3, "const url = process.env.PAYMENTS_URL;".into()),
                (4, "const p = process.env.PORT;".into()),
                (9, "app.post('/refunds', refund);".into()),
            ],
        );
        added.insert("deploy/worker.yaml".into(), vec![(1, "kind: Deployment".into())]);
        let runbook = "## Configuration\n- `PORT`: listen port\n";
        let slo = "objectives:\n  - name: checkout\n    path: /checkout\n";
        let v = check(&cfg, &Extractors::new(), &added, Some(runbook), Some(slo));
        let got: Vec<(&str, &str, u32)> = v.iter().map(|(r, f, l, _)| (*r, f.as_str(), *l)).collect();
        assert_eq!(
            got,
            vec![
                ("operations:runbook-not-updated", "deploy/worker.yaml", 1),
                ("operations:env-undocumented", "src/app.ts", 3),
                ("operations:endpoint-without-slo", "src/app.ts", 9)
            ]
        );
        added.insert("docs/runbook.md".into(), vec![(3, "- `PAYMENTS_URL`: payments API base URL".into())]);
        let runbook2 = format!("{runbook}- `PAYMENTS_URL`: payments API base URL\n");
        let v = check(&cfg, &Extractors::new(), &added, Some(&runbook2), Some(&format!("{slo}  - path: /refunds\n")));
        assert!(v.is_empty(), "{v:?}");
    }
}
