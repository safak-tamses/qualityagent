//! Mimari uyum (platform Faz 4): deponun `architecture.rules` kurallarına göre değişen dosyaların
//! import'ları denetlenir. Örn. "domain katmanı altyapıya bağımlı olamaz".
//!
//! Desteklenen import biçimleri: JS/TS (`import … from`, `export … from`, `require()`, `import()`),
//! Python (`import a.b`, `from a.b import c`), Java/Kotlin/Scala (`import a.b.C`), Go (`import "x"`
//! ve blok), Rust (`use crate::…`, `mod`), C# (`using A.B;`).
//!
//! Göreli import'lar (`./x`, `../x`) depo yoluna çözülür ve yol glob'larıyla eşlenir; diğerleri
//! `pkg:` önekli hedeflerle, import'un yazıldığı biçimde eşlenir. Bulgular normal baseline
//! karşılaştırmasından geçer: tabanda zaten olan ihlaller bu değişikliği engellemez.

use async_trait::async_trait;
use globset::{Glob, GlobMatcher, GlobSet, GlobSetBuilder};
use qa_domain::*;
use qa_policy::{ArchitectureConfig, ArchitectureRule};
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::path::{Component, Path, PathBuf};

pub const PROVIDER_ID: &str = "architecture";

struct Compiled {
    rule: ArchitectureRule,
    from: GlobSet,
    forbid_paths: Vec<(String, GlobMatcher)>,
    forbid_pkgs: Vec<(String, GlobMatcher)>,
    allow_paths: GlobSet,
    allow_pkgs: GlobSet,
}

pub struct ArchitectureProvider {
    rules: Vec<Compiled>,
    patterns: Vec<(Lang, Regex)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Lang {
    Js,
    Python,
    Jvm,
    Go,
    Rust,
    CSharp,
}

fn lang_of(path: &str) -> Option<Lang> {
    let ext = Path::new(path).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts" | "vue" | "svelte" => Lang::Js,
        "py" => Lang::Python,
        "java" | "kt" | "kts" | "scala" | "groovy" => Lang::Jvm,
        "go" => Lang::Go,
        "rs" => Lang::Rust,
        "cs" => Lang::CSharp,
        _ => return None,
    })
}

fn glob(g: &str) -> Result<GlobMatcher, ProviderError> {
    Glob::new(g).map(|g| g.compile_matcher()).map_err(|e| ProviderError::Config(format!("architecture glob {g}: {e}")))
}

fn set(gs: &[&str]) -> Result<GlobSet, ProviderError> {
    let mut b = GlobSetBuilder::new();
    for g in gs {
        b.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("architecture glob {g}: {e}")))?);
    }
    b.build().map_err(|e| ProviderError::Config(e.to_string()))
}

/// `dir` + göreli yol → normalize depo yolu (`..` kökten çıkarsa `None`).
fn resolve(dir: &Path, spec: &str) -> Option<String> {
    let mut out = PathBuf::new();
    for c in dir.join(spec).components() {
        match c {
            Component::Normal(x) => out.push(x),
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            _ => {}
        }
    }
    Some(out.to_string_lossy().replace('\\', "/"))
}

/// Bir import: satır, yazıldığı biçim, depo yolu (göreli ise).
#[derive(Debug, PartialEq, Eq)]
pub struct Import {
    pub line: u32,
    pub spec: String,
    pub path: Option<String>,
}

impl ArchitectureProvider {
    pub fn new(cfg: &ArchitectureConfig) -> Result<Self, ProviderError> {
        let mut rules = vec![];
        for r in &cfg.rules {
            let split = |v: &[String]| -> (Vec<String>, Vec<String>) {
                let (p, f): (Vec<&String>, Vec<&String>) = v.iter().partition(|x| x.starts_with("pkg:"));
                (f.into_iter().cloned().collect(), p.into_iter().map(|x| x.trim_start_matches("pkg:").to_owned()).collect())
            };
            let (fp, fk) = split(&r.forbid);
            let (ap, ak) = split(&r.allow);
            rules.push(Compiled {
                from: set(&r.from.iter().map(String::as_str).collect::<Vec<_>>())?,
                forbid_paths: fp.iter().map(|g| glob(g).map(|m| (g.clone(), m))).collect::<Result<_, _>>()?,
                forbid_pkgs: fk.iter().map(|g| glob(g).map(|m| (format!("pkg:{g}"), m))).collect::<Result<_, _>>()?,
                allow_paths: set(&ap.iter().map(String::as_str).collect::<Vec<_>>())?,
                allow_pkgs: set(&ak.iter().map(String::as_str).collect::<Vec<_>>())?,
                rule: r.clone(),
            });
        }
        let re = |s: &str| Regex::new(s).map_err(|e| ProviderError::Config(e.to_string()));
        let patterns = vec![
            (Lang::Js, re(r#"(?:^|[^\w$.])(?:import|export)\s[^'"`;]*?\bfrom\s*['"]([^'"]+)['"]"#)?),
            (Lang::Js, re(r#"(?:^|[^\w$.])import\s*['"]([^'"]+)['"]"#)?),
            (Lang::Js, re(r#"(?:^|[^\w$.])(?:require|import)\s*\(\s*['"]([^'"]+)['"]\s*\)"#)?),
            (Lang::Python, re(r"^\s*from\s+([.\w]+)\s+import\b")?),
            (Lang::Python, re(r"^\s*import\s+([\w.]+(?:\s*,\s*[\w.]+)*)")?),
            (Lang::Jvm, re(r"^\s*import\s+(?:static\s+)?([\w.]+(?:\.\*)?)")?),
            (Lang::Go, re(r#"^\s*(?:import\s+)?(?:[\w.]+\s+)?"([^"]+)"\s*$"#)?),
            (Lang::Rust, re(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([\w:]+)")?),
            (Lang::CSharp, re(r"^\s*(?:global\s+)?using\s+(?:static\s+)?([\w.]+)\s*;")?),
        ];
        Ok(Self { rules, patterns })
    }

    /// Bir dosyanın import'ları.
    pub fn imports(&self, path: &str, text: &str) -> Vec<Import> {
        let Some(lang) = lang_of(path) else { return vec![] };
        let dir = Path::new(path).parent().unwrap_or(Path::new(""));
        let mut out = vec![];
        let mut in_go_block = false;
        for (i, raw) in text.lines().enumerate() {
            let line = (i + 1) as u32;
            let l = raw.trim_end();
            if lang == Lang::Go {
                // Go: `import (` … `)` bloğu dışında tek başına bir dize import değildir.
                let t = l.trim();
                if t.starts_with("import (") {
                    in_go_block = true;
                    continue;
                }
                if in_go_block && t == ")" {
                    in_go_block = false;
                    continue;
                }
                if !in_go_block && !t.starts_with("import ") {
                    continue;
                }
            }
            for (pl, re) in &self.patterns {
                if *pl != lang {
                    continue;
                }
                for c in re.captures_iter(l) {
                    let specs: Vec<String> = if lang == Lang::Python && !c[0].trim_start().starts_with("from") {
                        c[1].split(',').map(|s| s.trim().to_owned()).collect()
                    } else {
                        vec![c[1].to_owned()]
                    };
                    for spec in specs {
                        let path = match lang {
                            Lang::Js if spec.starts_with('.') => resolve(dir, &spec),
                            Lang::Python if spec.starts_with('.') => {
                                // from ..a.b import c → üst dizin sayısı nokta sayısı - 1.
                                let dots = spec.chars().take_while(|c| *c == '.').count();
                                let rest = spec[dots..].replace('.', "/");
                                let up = "../".repeat(dots.saturating_sub(1));
                                resolve(dir, &format!("./{up}{rest}"))
                            }
                            _ => None,
                        };
                        out.push(Import { line, spec, path });
                    }
                }
            }
        }
        out.sort_by(|a, b| (a.line, &a.spec).cmp(&(b.line, &b.spec)));
        out.dedup();
        out
    }

    /// İhlaller: (kural, ihlal edilen hedef, import).
    fn violations<'a>(&'a self, path: &str, imports: &'a [Import]) -> Vec<(&'a ArchitectureRule, String, &'a Import)> {
        let mut out = vec![];
        for r in self.rules.iter().filter(|r| r.from.is_match(path)) {
            for imp in imports {
                let hit = match &imp.path {
                    // Göreli import: dosya yolu (uzantısız da olabilir) yol glob'larıyla eşlenir.
                    Some(p) => (!r.allow_paths.is_match(p))
                        .then(|| r.forbid_paths.iter().find(|(_, m)| m.is_match(p)).map(|(g, _)| g.clone()))
                        .flatten(),
                    None => (!r.allow_pkgs.is_match(&imp.spec))
                        .then(|| r.forbid_pkgs.iter().find(|(_, m)| m.is_match(&imp.spec)).map(|(g, _)| g.clone()))
                        .flatten(),
                };
                if let Some(target) = hit {
                    out.push((&r.rule, target, imp));
                }
            }
        }
        out
    }
}

#[async_trait]
impl AnalyzerProvider for ArchitectureProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Architecture rules".into(),
            tool: "qualityagent-architecture".into(),
            category: "architecture".into(),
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
                "js".into(),
                "ts".into(),
                "py".into(),
                "java".into(),
                "kt".into(),
                "go".into(),
                "rs".into(),
                "cs".into(),
            ],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let mut analyzed = vec![];
        let mut skipped = vec![];
        let mut findings = vec![];
        for f in &req.files {
            if lang_of(f).is_none() {
                skipped.push(SkippedFile {
                    path: f.clone(),
                    reason: "no import syntax known for this file type".into(),
                    not_applicable: true,
                });
                continue;
            }
            let Ok(text) = std::fs::read_to_string(root.join(f)) else {
                // Silinmiş ya da ikili dosya: import'u yok.
                skipped.push(SkippedFile { path: f.clone(), reason: "not readable as text".into(), not_applicable: true });
                continue;
            };
            analyzed.push(f.clone());
            let imports = self.imports(f, &text);
            for (rule, target, imp) in self.violations(f, &imports) {
                let why = rule.message.clone().unwrap_or_else(|| format!("files matching {:?} must not depend on {target}", rule.from));
                findings.push(Finding {
                    id: String::new(),
                    source: FindingSource {
                        provider: PROVIDER_ID.into(),
                        tool: "qualityagent-architecture".into(),
                        engine_version: None,
                        rule_id: format!("architecture:{}", rule.name),
                    },
                    category: FindingCategory::Maintainability,
                    severity: Severity::Major,
                    confidence: Confidence::High,
                    status: FindingStatus::Open,
                    is_new: false,
                    baseline_match: BaselineMatch::Unknown,
                    location: Location { path: f.clone(), start_line: Some(imp.line), end_line: Some(imp.line) },
                    message: format!("Forbidden dependency `{}` ({target}): {why}.", imp.spec),
                    snapshot_id: Some(req.snapshot_id.clone()),
                    provider_issue_id: None,
                    remediation: RemediationHint {
                        allowed: true,
                        scope: "finding-location-and-required-dependencies".into(),
                        guidance: Some(
                            "Remove the dependency: move the code to the right layer or depend on an abstraction that is allowed here. Do not change the architecture rules."
                                .into(),
                        ),
                    },
                    raw: None,
                });
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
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

    fn provider() -> ArchitectureProvider {
        let cfg: ArchitectureConfig = ArchitectureConfig {
            rules: vec![ArchitectureRule {
                name: "domain-is-pure".into(),
                from: vec!["src/domain/**".into()],
                forbid: vec![
                    "src/infra/**".into(),
                    "pkg:axios".into(),
                    "pkg:java.sql.*".into(),
                    "pkg:crate::infra::**".into(),
                    "pkg:app.infra*".into(),
                ],
                allow: vec!["src/infra/types*".into()],
                message: Some("the domain layer must stay free of I/O".into()),
            }],
        };
        ArchitectureProvider::new(&cfg).unwrap()
    }

    #[test]
    fn imports_are_parsed_per_language() {
        let p = provider();
        let js = "import { a } from '../infra/db';\nimport x from \"axios\";\nconst y = require('./z');\nexport * from '../infra/types';\nawait import('lodash');\n";
        let i = p.imports("src/domain/order.ts", js);
        let specs: Vec<(&str, Option<&str>)> = i.iter().map(|x| (x.spec.as_str(), x.path.as_deref())).collect();
        assert_eq!(
            specs,
            vec![
                ("../infra/db", Some("src/infra/db")),
                ("axios", None),
                ("./z", Some("src/domain/z")),
                ("../infra/types", Some("src/infra/types")),
                ("lodash", None)
            ]
        );
        let py = p.imports("app/domain/x.py", "import os, app.infra.db\nfrom ..infra import db\nfrom app.infra.cache import C\n");
        assert_eq!(py.iter().map(|x| x.spec.as_str()).collect::<Vec<_>>(), ["app.infra.db", "os", "..infra", "app.infra.cache"]);
        assert_eq!(py[2].path.as_deref(), Some("app/infra"));
        let go = p.imports("x.go", "package x\nimport (\n  \"fmt\"\n  db \"acme/infra/db\"\n)\nvar s = \"not an import\"\n");
        assert_eq!(go.iter().map(|x| x.spec.as_str()).collect::<Vec<_>>(), ["fmt", "acme/infra/db"]);
        assert_eq!(p.imports("A.java", "import java.sql.Connection;\nimport static a.B.c;\n")[0].spec, "java.sql.Connection");
        assert_eq!(p.imports("lib.rs", "use crate::infra::db::Pool;\npub use std::fmt;\n")[0].spec, "crate::infra::db::Pool");
        assert_eq!(p.imports("A.cs", "using Acme.Infra;\n")[0].spec, "Acme.Infra");
    }

    #[tokio::test]
    async fn violations_respect_from_forbid_and_allow() {
        let d = tempfile::tempdir().unwrap();
        let w = |f: &str, c: &str| {
            std::fs::create_dir_all(d.path().join(f).parent().unwrap()).unwrap();
            std::fs::write(d.path().join(f), c).unwrap();
        };
        w("src/domain/order.ts", "import { db } from '../infra/db';\nimport { T } from '../infra/types';\nimport axios from 'axios';\n");
        w("src/ui/page.ts", "import { db } from '../infra/db';\n");
        w("src/domain/repo.rs", "use crate::infra::db::Pool;\n");
        w("README.md", "import x from '../infra/db'\n");
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: d.path().to_string_lossy().into(),
            files: vec!["src/domain/order.ts".into(), "src/ui/page.ts".into(), "src/domain/repo.rs".into(), "README.md".into()],
            base_ref: None,
        };
        let r = provider().analyze(&req).await.unwrap();
        let got: Vec<(&str, u32)> = r.findings.iter().map(|f| (f.location.path.as_str(), f.location.start_line.unwrap())).collect();
        assert_eq!(got, vec![("src/domain/order.ts", 1), ("src/domain/order.ts", 3), ("src/domain/repo.rs", 1)]);
        assert_eq!(r.findings[0].source.rule_id, "architecture:domain-is-pure");
        assert!(r.findings[0].message.contains("free of I/O"));
        assert!(r.skipped_files.iter().any(|s| s.path == "README.md" && s.not_applicable));
    }
}

/// Konfigürasyon geçersizse analiz her seferinde hata verir: kural yazım hatası gate'i sessizce
/// açmaz (fail-closed).
struct Invalid(String);

#[async_trait]
impl AnalyzerProvider for Invalid {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Architecture rules".into(),
            tool: "qualityagent-architecture".into(),
            category: "architecture".into(),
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

pub fn build(cfg: &ArchitectureConfig) -> std::sync::Arc<dyn AnalyzerProvider> {
    match ArchitectureProvider::new(cfg) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}
