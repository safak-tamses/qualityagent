//! Threat model gate'i (platform Faz 5 "threat modeling agent'ı").
//!
//! Değişiklik güvenlik açısından hassassa (hassas bir yola dokunuyor ya da eklenen satırlarda
//! kimlik doğrulama, kripto, yeni endpoint gibi bir kalıp var) aynı değişiklikte threat model
//! belgesi de güncellenmelidir. Güncellenmemişse proje kapsamlı bir bulgu üretilir; mesaj, tetikleyen
//! satırları ve STRIDE kontrol listesini içerir. Böylece coding agent threat modeling'i aynı düzeltme
//! döngüsünde yapar; kararı yine gate verir.

use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use qa_domain::*;
use qa_policy::ThreatModelConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;

pub const PROVIDER_ID: &str = "threat-model";

/// Yerleşik hassas kalıplar: (etiket, regex).
pub const DEFAULT_PATTERNS: &[(&str, &str)] = &[
    ("authentication", r"(?i)\b(login|logout|authenticat\w*|passw(or)?d|session(id)?|jwt|oauth\w*|saml|openid|mfa|totp)\b"),
    ("authorization", r"(?i)\b(authori[sz]\w*|permission|is_?admin|role[s]?\b|acl|rbac|access_?control)\b"),
    (
        "cryptography",
        r"(?i)\b(crypto\w*|cipher|encrypt\w*|decrypt\w*|hmac|sha(1|256|512)|md5|bcrypt|argon2|pbkdf2|private_?key|secret_?key)\b",
    ),
    (
        "new entry point",
        r#"(?i)(@(Get|Post|Put|Delete|Patch|Request)Mapping|@app\.(route|get|post|put|delete)|\brouter\.(get|post|put|delete|patch|use)\s*\(|\bapp\.(get|post|put|delete|patch)\s*\(\s*['"]/|HandleFunc\s*\(|\[Http(Get|Post|Put|Delete)\])"#,
    ),
    (
        "command or file access",
        r"(?i)\b(exec(Sync|File)?|spawn|subprocess|os\.system|Runtime\.getRuntime|ProcessBuilder|child_process|fs\.(write|unlink|rm)\w*)\b",
    ),
    ("deserialization", r"(?i)\b(pickle\.loads?|yaml\.load\b|ObjectInputStream|BinaryFormatter|unserialize|Marshal\.load)\b"),
    ("cors / headers", r"(?i)(Access-Control-Allow-Origin|\bcors\s*\(|helmet\s*\(|Content-Security-Policy)"),
];

const STRIDE: &str = "Spoofing (who can call it, how identity is checked), Tampering (input validation, integrity), \
Repudiation (audit logging), Information disclosure (what data is exposed, to whom), Denial of service (limits, \
timeouts), Elevation of privilege (authorization on every path)";

pub struct ThreatModelProvider {
    cfg: ThreatModelConfig,
    paths: GlobSet,
    patterns: Vec<(String, Regex)>,
}

impl ThreatModelProvider {
    pub fn new(cfg: &ThreatModelConfig) -> Result<Self, ProviderError> {
        let mut b = GlobSetBuilder::new();
        for g in &cfg.sensitive_paths {
            b.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("threatModel.sensitivePaths {g}: {e}")))?);
        }
        let patterns = match &cfg.sensitive_patterns {
            Some(list) => list
                .iter()
                .map(|p| {
                    Regex::new(p)
                        .map(|r| (p.clone(), r))
                        .map_err(|e| ProviderError::Config(format!("threatModel.sensitivePatterns {p}: {e}")))
                })
                .collect::<Result<_, _>>()?,
            None => DEFAULT_PATTERNS
                .iter()
                .map(|(l, p)| Regex::new(p).map(|r| ((*l).to_owned(), r)).map_err(|e| ProviderError::Config(e.to_string())))
                .collect::<Result<_, _>>()?,
        };
        Ok(Self { cfg: cfg.clone(), paths: b.build().map_err(|e| ProviderError::Config(e.to_string()))?, patterns })
    }

    /// Dosya başına eklenen satırlar (satır no, metin). Taban yoksa ya da dosya tabanda yoksa tamamı.
    async fn added_lines(root: &Path, base: Option<&str>, files: &[String]) -> Result<BTreeMap<String, Vec<(u32, String)>>, ProviderError> {
        let mut out: BTreeMap<String, Vec<(u32, String)>> = BTreeMap::new();
        let whole = |f: &str| -> Vec<(u32, String)> {
            std::fs::read_to_string(root.join(f))
                .map(|c| c.lines().enumerate().map(|(i, l)| ((i + 1) as u32, l.to_owned())).collect())
                .unwrap_or_default()
        };
        let Some(base) = base else {
            for f in files {
                out.insert(f.clone(), whole(f));
            }
            return Ok(out);
        };
        let mut args = vec![
            "-C".to_owned(),
            root.to_string_lossy().into_owned(),
            "diff".into(),
            "-U0".into(),
            "--no-color".into(),
            "--no-ext-diff".into(),
        ];
        args.extend([base.to_owned(), "--".into()]);
        args.extend(files.iter().cloned());
        let o = tokio::process::Command::new("git").args(&args).output().await?;
        if !o.status.success() {
            return Err(ProviderError::Protocol(format!("git diff {base}: {}", String::from_utf8_lossy(&o.stderr).trim())));
        }
        let (mut file, mut line) = (None::<String>, 0u32);
        for l in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some(p) = l.strip_prefix("+++ ") {
                file = p.strip_prefix("b/").map(str::to_owned);
            } else if let Some(h) = l.strip_prefix("@@ ") {
                line = h.split_whitespace().find(|x| x.starts_with('+')).and_then(|p| p[1..].split(',').next()?.parse().ok()).unwrap_or(0);
            } else if let (Some(t), Some(f)) = (l.strip_prefix('+'), &file) {
                out.entry(f.clone()).or_default().push((line, t.to_owned()));
                line += 1;
            }
        }
        for f in files {
            if out.contains_key(f) {
                continue;
            }
            let spec = format!("{base}:{f}");
            let in_base =
                tokio::process::Command::new("git").arg("-C").arg(root).args(["cat-file", "-e", &spec]).output().await?.status.success();
            if !in_base {
                out.insert(f.clone(), whole(f));
            }
        }
        Ok(out)
    }

    /// Hassaslık tetikleyicileri: "yol: neden".
    pub fn triggers(&self, added: &BTreeMap<String, Vec<(u32, String)>>) -> Vec<String> {
        let mut out = vec![];
        for (f, lines) in added {
            if f == &self.cfg.document {
                continue;
            }
            if self.paths.is_match(f) && !lines.is_empty() {
                out.push(format!("{f}: sensitive path"));
                continue;
            }
            for (n, text) in lines {
                if let Some((label, _)) = self.patterns.iter().find(|(_, r)| r.is_match(text)) {
                    out.push(format!("{f}:{n}: {label} (`{}`)", text.trim().chars().take(80).collect::<String>()));
                    break;
                }
            }
        }
        out
    }
}

#[async_trait]
impl AnalyzerProvider for ThreatModelProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Threat model".into(),
            tool: "qualityagent-threat-model".into(),
            category: "project-check".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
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
        let added = Self::added_lines(root, req.base_ref.as_deref(), &req.files).await?;
        let doc_updated = added.get(&self.cfg.document).is_some_and(|l| !l.is_empty());
        let triggers = self.triggers(&added);
        let mut findings = vec![];
        if !triggers.is_empty() && !doc_updated {
            let shown: Vec<&String> = triggers.iter().take(10).collect();
            let more = triggers.len().saturating_sub(shown.len());
            findings.push(Finding {
                id: String::new(),
                source: FindingSource {
                    provider: PROVIDER_ID.into(),
                    tool: "qualityagent-threat-model".into(),
                    engine_version: None,
                    rule_id: "threat-model:not-updated".into(),
                },
                category: FindingCategory::Security,
                severity: Severity::Major,
                confidence: Confidence::Medium,
                status: FindingStatus::Open,
                is_new: true,
                baseline_match: BaselineMatch::Unknown,
                location: Location { path: PROJECT_SCOPE.into(), start_line: None, end_line: None },
                message: format!(
                    "This change is security-sensitive but {} was not updated.\nTriggers:\n- {}{}\nAdd a dated section to {} for this change covering: {STRIDE}.",
                    self.cfg.document,
                    shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("\n- "),
                    if more > 0 { format!("\n- … and {more} more") } else { String::new() },
                    self.cfg.document
                ),
                snapshot_id: Some(req.snapshot_id.clone()),
                provider_issue_id: None,
                remediation: RemediationHint {
                    allowed: true,
                    scope: "threat-model-document".into(),
                    guidance: Some(format!("Update {} with the threats and mitigations of this change. Do not remove the security-relevant code to avoid the check.", self.cfg.document)),
                },
                raw: None,
            });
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
            display_name: "Threat model".into(),
            tool: "qualityagent-threat-model".into(),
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

pub fn build(cfg: &ThreatModelConfig) -> std::sync::Arc<dyn AnalyzerProvider> {
    match ThreatModelProvider::new(cfg) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cfg() -> ThreatModelConfig {
        ThreatModelConfig { document: "docs/threat-model.md".into(), sensitive_paths: vec!["src/auth/**".into()], sensitive_patterns: None }
    }

    fn added(files: &[(&str, &[&str])]) -> BTreeMap<String, Vec<(u32, String)>> {
        files.iter().map(|(f, ls)| (f.to_string(), ls.iter().enumerate().map(|(i, l)| ((i + 1) as u32, l.to_string())).collect())).collect()
    }

    #[test]
    fn triggers_from_paths_and_patterns() {
        let p = ThreatModelProvider::new(&cfg()).unwrap();
        let t = p.triggers(&added(&[
            ("src/auth/session.ts", &["export const x = 1;"]),
            ("src/api/orders.ts", &["const a = 1;", "router.post('/orders', handler);"]),
            ("src/util/math.ts", &["export const add = (a, b) => a + b;"]),
            ("src/jobs/run.py", &["subprocess.run(cmd)"]),
        ]));
        assert_eq!(t.len(), 3, "{t:?}");
        assert!(t[0].starts_with("src/api/orders.ts:2: new entry point"), "{t:?}");
        assert!(t.iter().any(|x| x == "src/auth/session.ts: sensitive path"));
        assert!(t.iter().any(|x| x.contains("command or file access")));
        assert!(p.triggers(&added(&[("src/util/math.ts", &["const total = price * qty;"])])).is_empty());
    }

    #[tokio::test]
    async fn sensitive_change_needs_a_threat_model_update() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let git = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(r)
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(a)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(r.join("docs")).unwrap();
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::write(r.join("docs/threat-model.md"), "# Threat model\n").unwrap();
        std::fs::write(r.join("src/app.js"), "const app = express();\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(r.join("src/app.js"), "const app = express();\napp.post('/admin/reset', reset);\n").unwrap();
        let req = |files: &[&str]| AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: r.to_string_lossy().into(),
            files: files.iter().map(|f| f.to_string()).collect(),
            base_ref: Some("HEAD".into()),
        };
        let p = ThreatModelProvider::new(&cfg()).unwrap();
        let res = p.analyze(&req(&["src/app.js"])).await.unwrap();
        assert_eq!(res.findings.len(), 1);
        assert!(res.findings[0].message.contains("src/app.js:2: new entry point") && res.findings[0].message.contains("Spoofing"));
        std::fs::write(r.join("docs/threat-model.md"), "# Threat model\n\n## 2026-12-13 admin reset endpoint\n...\n").unwrap();
        assert!(p.analyze(&req(&["src/app.js", "docs/threat-model.md"])).await.unwrap().findings.is_empty());
    }
}
