//! Veritabanı migration güvenliği (platform Faz 6 "DB/migration agent'ı").
//!
//! Değişiklikte eklenen SQL ifadelerini okur ve şunları engeller:
//! - yıkıcı değişiklikler (tablo/kolon silme, `TRUNCATE`, koşulsuz `DELETE`);
//! - çalışan uygulama sürümünü kıran değişiklikler (yeniden adlandırma, kolon tipi değişikliği,
//!   varsayılanı olmayan `NOT NULL` kolon);
//! - tabloyu uzun süre kilitleyen değişiklikler (Postgres: `CONCURRENTLY` olmadan index,
//!   `SET NOT NULL`);
//! - uygulanmış bir migration dosyasının değiştirilmesi.
//!
//! Her bulgu satırına bağlıdır ve agent'a güvenli yolu (expand/contract) anlatır. Bilinçli bir
//! yıkıcı değişiklik süreli bir waiver ile kabul edilir.

use async_trait::async_trait;
use globset::{Glob, GlobSet, GlobSetBuilder};
use qa_domain::*;
use qa_policy::{MigrationsConfig, SqlDialect};
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::path::Path;

pub const PROVIDER_ID: &str = "migrations";
const TOOL: &str = "qualityagent-migrations";

pub const DEFAULT_PATHS: &[&str] =
    &["**/migrations/**/*.sql", "**/migration/**/*.sql", "**/db/migrate/**/*.sql", "**/db/changelog/**/*.sql"];

struct Rule {
    id: &'static str,
    severity: Severity,
    re: Regex,
    /// Eşleşmeyi geçersiz kılan kalıp (ör. `DEFAULT` varsa NOT NULL sorun değildir).
    unless: Option<Regex>,
    dialects: &'static [SqlDialect],
    advice: &'static str,
}

const ALL: &[SqlDialect] = &[SqlDialect::Postgres, SqlDialect::Mysql, SqlDialect::Generic];
const PG: &[SqlDialect] = &[SqlDialect::Postgres];

#[allow(clippy::unwrap_used)] // sabit, testli kalıplar
fn rules() -> Vec<Rule> {
    let re = |s: &str| Regex::new(&format!("(?is){s}")).unwrap();
    vec![
        Rule {
            id: "migration:drop-table",
            severity: Severity::Critical,
            re: re(r"\bDROP\s+TABLE\b"),
            unless: None,
            dialects: ALL,
            advice: "Dropping a table deletes data and breaks the running application version. Stop using the table in code first, release, then drop it in a later migration after a backup.",
        },
        Rule {
            id: "migration:drop-column",
            severity: Severity::Critical,
            re: re(r"\bALTER\s+TABLE\b.*\bDROP\s+(COLUMN\s+)?(IF\s+EXISTS\s+)?[`\x22\w]+"),
            unless: Some(re(r"\bDROP\s+(CONSTRAINT|INDEX|KEY|PRIMARY|FOREIGN|DEFAULT|NOT\s+NULL|CHECK|PARTITION)\b")),
            dialects: ALL,
            advice: "Dropping a column deletes data and breaks the running application version (expand/contract): stop reading and writing the column in code, release, then drop it in a later migration.",
        },
        Rule {
            id: "migration:truncate",
            severity: Severity::Critical,
            re: re(r"\bTRUNCATE\b|\bDELETE\s+FROM\s+[`\x22\w.]+\s*;?\s*$"),
            unless: Some(re(r"\bWHERE\b")),
            dialects: ALL,
            advice: "This deletes every row. Schema migrations should not remove data; use a reviewed data migration with a WHERE clause and a backup.",
        },
        Rule {
            id: "migration:rename",
            severity: Severity::Major,
            re: re(r"\bRENAME\s+(COLUMN|TO|TABLE)\b|\bsp_rename\b"),
            unless: None,
            dialects: ALL,
            advice: "A rename breaks the application version that is still running during the deploy. Add the new column or table, write to both, backfill, switch reads, then remove the old one later.",
        },
        Rule {
            id: "migration:column-type",
            severity: Severity::Major,
            re: re(
                r"\bALTER\s+COLUMN\s+[`\x22\w]+\s+(SET\s+DATA\s+)?TYPE\b|\bMODIFY\s+(COLUMN\s+)?[`\x22\w]+\s+\w|\bCHANGE\s+(COLUMN\s+)?[`\x22\w]+\s+[`\x22\w]+\s+\w",
            ),
            unless: None,
            dialects: ALL,
            advice: "Changing a column type can rewrite and lock the table and break readers. Add a new column with the new type, backfill in batches, switch the code, then drop the old column later.",
        },
        Rule {
            id: "migration:not-null-without-default",
            severity: Severity::Major,
            re: re(r"\bALTER\s+TABLE\b.*\bADD\s+(COLUMN\s+)?(IF\s+NOT\s+EXISTS\s+)?[`\x22\w]+\s+[^;]*\bNOT\s+NULL\b"),
            unless: Some(re(r"\bDEFAULT\b")),
            dialects: ALL,
            advice: "Adding a NOT NULL column without a default fails on existing rows and breaks inserts from the running version. Add it nullable or with a DEFAULT, backfill, then add the constraint.",
        },
        Rule {
            id: "migration:set-not-null",
            severity: Severity::Major,
            re: re(r"\bALTER\s+COLUMN\s+[`\x22\w]+\s+SET\s+NOT\s+NULL\b"),
            unless: None,
            dialects: PG,
            advice: "SET NOT NULL scans the whole table under an ACCESS EXCLUSIVE lock. Add a CHECK (col IS NOT NULL) NOT VALID constraint, VALIDATE it in a separate migration, then set NOT NULL.",
        },
        Rule {
            id: "migration:index-without-concurrently",
            severity: Severity::Major,
            re: re(r"\bCREATE\s+(UNIQUE\s+)?INDEX\b"),
            unless: Some(re(r"\bCONCURRENTLY\b")),
            dialects: PG,
            advice: "CREATE INDEX blocks writes to the table while it builds. Use CREATE INDEX CONCURRENTLY (outside a transaction).",
        },
    ]
}

/// Bir dosyanın eklenen satırlarından ifadeler: (ilk satır, yorumsuz metin). `;` ifadeyi bitirir.
pub fn statements(lines: &[(u32, String)]) -> Vec<(u32, String)> {
    let mut out = vec![];
    let mut cur: Option<(u32, String)> = None;
    let mut prev_line = 0u32;
    for (n, raw) in lines {
        // Ardışık olmayan eklenen satırlar ayrı ifadelerdir.
        if *n != prev_line + 1
            && let Some(c) = cur.take()
        {
            out.push(c);
        }
        prev_line = *n;
        let text = raw.split("--").next().unwrap_or("");
        for (i, part) in text.split(';').enumerate() {
            if i > 0
                && let Some((l, s)) = cur.take()
            {
                out.push((l, format!("{s};")));
            }
            if part.trim().is_empty() {
                continue;
            }
            match &mut cur {
                Some((_, s)) => {
                    s.push(' ');
                    s.push_str(part.trim());
                }
                None => cur = Some((*n, part.trim().to_owned())),
            }
        }
    }
    out.extend(cur);
    out
}

pub struct MigrationsProvider {
    cfg: MigrationsConfig,
    paths: GlobSet,
    rules: Vec<Rule>,
}

impl MigrationsProvider {
    pub fn new(cfg: &MigrationsConfig) -> Result<Self, ProviderError> {
        let mut b = GlobSetBuilder::new();
        let defaults: Vec<String> = DEFAULT_PATHS.iter().map(|s| (*s).to_owned()).collect();
        for g in if cfg.paths.is_empty() { &defaults } else { &cfg.paths } {
            b.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("migrations.paths {g}: {e}")))?);
        }
        let rules: Vec<Rule> =
            rules().into_iter().filter(|r| r.dialects.contains(&cfg.dialect) && !cfg.disable.iter().any(|d| d == r.id)).collect();
        Ok(Self { cfg: cfg.clone(), paths: b.build().map_err(|e| ProviderError::Config(e.to_string()))?, rules })
    }

    pub fn is_migration(&self, path: &str) -> bool {
        self.paths.is_match(path)
    }

    /// Bir dosyanın eklenen satırlarındaki ihlaller: (kural kimliği, önem, satır, ifade, öneri).
    pub fn check(&self, lines: &[(u32, String)]) -> Vec<(&'static str, Severity, u32, String, &'static str)> {
        let mut out = vec![];
        for (line, stmt) in statements(lines) {
            for r in &self.rules {
                if r.re.is_match(&stmt) && !r.unless.as_ref().is_some_and(|u| u.is_match(&stmt)) {
                    out.push((r.id, r.severity, line, stmt.chars().take(120).collect(), r.advice));
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn finding(
        &self,
        req: &AnalysisRequest,
        rule: &str,
        severity: Severity,
        path: &str,
        line: Option<u32>,
        message: String,
        guidance: &str,
    ) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: PROVIDER_ID.into(), tool: TOOL.into(), engine_version: None, rule_id: rule.into() },
            category: FindingCategory::Reliability,
            severity,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: true,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path: path.into(), start_line: line, end_line: line },
            message,
            snapshot_id: Some(req.snapshot_id.clone()),
            provider_issue_id: None,
            remediation: RemediationHint { allowed: true, scope: "migration".into(), guidance: Some(guidance.into()) },
            raw: None,
        }
    }
}

#[async_trait]
impl AnalyzerProvider for MigrationsProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Database migrations".into(),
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
            supported_languages: vec!["sql".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let files: Vec<String> = req.files.iter().filter(|f| self.is_migration(f)).cloned().collect();
        let mut findings = vec![];
        if !files.is_empty() {
            let added = qa_provider::diff::added_lines(root, req.base_ref.as_deref(), &files).await?;
            for f in &files {
                // Tabanda olan bir migration değiştiyse: uygulanmış migration'lar değiştirilmez.
                if let Some(base) = &req.base_ref
                    && !self.cfg.disable.iter().any(|d| d == "migration:edited-applied")
                    && root.join(f).exists()
                {
                    let spec = format!("{base}:{f}");
                    let in_base = tokio::process::Command::new("git")
                        .arg("-C")
                        .arg(root)
                        .args(["cat-file", "-e", &spec])
                        .output()
                        .await?
                        .status
                        .success();
                    let changed = tokio::process::Command::new("git")
                        .arg("-C")
                        .arg(root)
                        .args(["diff", "--quiet", base, "--", f])
                        .status()
                        .await?
                        .code()
                        == Some(1);
                    if in_base && changed {
                        findings.push(self.finding(
                            req,
                            "migration:edited-applied",
                            Severity::Critical,
                            f,
                            None,
                            format!(
                                "{f} already exists on the base branch and may have been applied; editing it makes environments diverge."
                            ),
                            "Revert the edit and put the change in a new migration file.",
                        ));
                        continue;
                    }
                }
                for (rule, severity, line, stmt, advice) in self.check(added.get(f).map(Vec::as_slice).unwrap_or_default()) {
                    findings.push(self.finding(req, rule, severity, f, Some(line), format!("`{stmt}`: {advice}"), advice));
                }
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: files,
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
            display_name: "Database migrations".into(),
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

pub fn build(cfg: &MigrationsConfig) -> std::sync::Arc<dyn AnalyzerProvider> {
    match MigrationsProvider::new(cfg) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => std::sync::Arc::new(Invalid(e.to_string())),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<(u32, String)> {
        text.lines().enumerate().map(|(i, l)| ((i + 1) as u32, l.to_owned())).collect()
    }

    fn rules_hit(dialect: SqlDialect, sql: &str) -> Vec<(&'static str, u32)> {
        let p = MigrationsProvider::new(&MigrationsConfig { paths: vec![], dialect, disable: vec![] }).unwrap();
        p.check(&lines(sql)).into_iter().map(|(r, _, l, _, _)| (r, l)).collect()
    }

    #[test]
    fn statements_span_lines_and_ignore_comments() {
        let s = statements(&lines("-- add users\nALTER TABLE users\n  ADD COLUMN age int NOT NULL; CREATE INDEX i ON t(a);\nSELECT 1"));
        assert_eq!(
            s,
            vec![
                (2, "ALTER TABLE users ADD COLUMN age int NOT NULL;".into()),
                (3, "CREATE INDEX i ON t(a);".into()),
                (4, "SELECT 1".into())
            ]
        );
    }

    #[test]
    fn dangerous_statements_are_flagged() {
        let sql = "DROP TABLE legacy;\n\
                   ALTER TABLE users DROP COLUMN email;\n\
                   ALTER TABLE users DROP CONSTRAINT users_pk;\n\
                   ALTER TABLE users RENAME COLUMN name TO full_name;\n\
                   ALTER TABLE users ALTER COLUMN age TYPE bigint;\n\
                   ALTER TABLE users ADD COLUMN tier text NOT NULL;\n\
                   ALTER TABLE users ADD COLUMN plan text NOT NULL DEFAULT 'free';\n\
                   CREATE INDEX users_age ON users(age);\n\
                   CREATE INDEX CONCURRENTLY users_tier ON users(tier);\n\
                   DELETE FROM sessions;\n\
                   DELETE FROM sessions WHERE expired;\n\
                   ALTER TABLE users ALTER COLUMN tier SET NOT NULL;\n\
                   CREATE TABLE audit (id bigint PRIMARY KEY);";
        assert_eq!(
            rules_hit(SqlDialect::Postgres, sql),
            vec![
                ("migration:drop-table", 1),
                ("migration:drop-column", 2),
                ("migration:rename", 4),
                ("migration:column-type", 5),
                ("migration:not-null-without-default", 6),
                ("migration:index-without-concurrently", 8),
                ("migration:truncate", 10),
                ("migration:set-not-null", 12),
            ]
        );
        let my = rules_hit(SqlDialect::Mysql, "CREATE INDEX a ON t(x);\nALTER TABLE t MODIFY COLUMN x bigint;\n");
        assert_eq!(my, vec![("migration:column-type", 2)], "MySQL: online index is not flagged");
    }

    #[tokio::test]
    async fn new_and_edited_migrations() {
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
        std::fs::create_dir_all(r.join("db/migrations")).unwrap();
        std::fs::write(r.join("db/migrations/001_init.sql"), "CREATE TABLE users (id bigint);\n").unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        std::fs::write(r.join("db/migrations/002_email.sql"), "ALTER TABLE users ADD COLUMN email text;\nDROP TABLE users;\n").unwrap();
        let p = MigrationsProvider::new(&MigrationsConfig { paths: vec![], dialect: SqlDialect::Postgres, disable: vec![] }).unwrap();
        let req = |files: &[&str]| AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: r.to_string_lossy().into(),
            files: files.iter().map(|f| f.to_string()).collect(),
            base_ref: Some("HEAD".into()),
        };
        let res = p.analyze(&req(&["db/migrations/002_email.sql", "src/app.ts"])).await.unwrap();
        let got: Vec<(&str, &str, Option<u32>)> =
            res.findings.iter().map(|f| (f.source.rule_id.as_str(), f.location.path.as_str(), f.location.start_line)).collect();
        assert_eq!(got, vec![("migration:drop-table", "db/migrations/002_email.sql", Some(2))]);
        std::fs::write(r.join("db/migrations/001_init.sql"), "CREATE TABLE users (id bigint, name text);\n").unwrap();
        let res = p.analyze(&req(&["db/migrations/001_init.sql"])).await.unwrap();
        assert_eq!(res.findings[0].source.rule_id, "migration:edited-applied");
    }
}
