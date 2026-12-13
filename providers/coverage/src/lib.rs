//! Değişen satırların test coverage'ı (platform Faz 4 "coverage").
//!
//! Deponun `.qualityagent/config.yaml` dosyasındaki `coverage` bloğundan oluşturulur. Varsa önce
//! raporu üreten komut candidate kökünde çalışır, sonra rapor (lcov, Cobertura ya da JaCoCo XML)
//! okunur. Yalnızca değişikliğin eklediği ya da değiştirdiği satırlar ölçülür (`git diff -U0
//! <baseRef>`); eski kodun coverage'ı bu değişikliğin sorunu değildir. Ölçülen satırların coverage'ı
//! `minimum`'un altındaysa test edilmeyen satırları olan her dosya için bir bulgu üretilir.
//!
//! Rapor yoksa ya da okunamıyorsa sonuç provider hatasıdır (gate UNKNOWN verir, PASS değil).
//! Provider "project-check" kategorisindedir: bulguları baseline'a göre değil, "değişiklik bu
//! eşiği sağlamalı" kuralıyla değerlendirilir.

use async_trait::async_trait;
use globset::{Glob, GlobSetBuilder};
use qa_domain::*;
use qa_policy::{CoverageConfig, CoverageFormat};
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROVIDER_ID: &str = "coverage";

/// Dosya → satır → çalıştırılma sayısı.
pub type Report = BTreeMap<String, BTreeMap<u32, u64>>;

pub struct CoverageProvider {
    cfg: CoverageConfig,
    timeout: Option<Duration>,
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let key = format!(" {name}=\"");
    let i = tag.find(&key)? + key.len();
    tag[i..].split('"').next()
}

fn merge(r: &mut Report, file: &str, line: u32, hits: u64) {
    let e = r.entry(file.to_owned()).or_default().entry(line).or_insert(0);
    *e = (*e).max(hits);
}

pub fn parse_lcov(text: &str) -> Report {
    let mut r = Report::new();
    let mut file: Option<String> = None;
    for l in text.lines() {
        let l = l.trim();
        if let Some(f) = l.strip_prefix("SF:") {
            file = Some(f.to_owned());
        } else if let (Some(d), Some(f)) = (l.strip_prefix("DA:"), &file) {
            let mut it = d.split(',');
            if let (Some(Ok(n)), Some(Ok(h))) = (it.next().map(str::parse::<u32>), it.next().map(|h| h.parse::<f64>().map(|x| x as u64))) {
                merge(&mut r, f, n, h);
            }
        } else if l == "end_of_record" {
            file = None;
        }
    }
    r
}

pub fn parse_cobertura(text: &str) -> Report {
    let mut r = Report::new();
    let source = Regex::new(r"<source>\s*([^<]*?)\s*</source>").ok().and_then(|re| re.captures(text).map(|c| c[1].to_owned()));
    let Ok(tag) = Regex::new(r"<(class|line)\s[^>]*>") else { return r };
    let mut file: Option<String> = None;
    for m in tag.find_iter(text) {
        let t = m.as_str();
        if t.starts_with("<class") {
            file = attr(t, "filename").map(|f| match &source {
                Some(s) if !Path::new(f).is_absolute() && !s.is_empty() && s != "." => format!("{}/{f}", s.trim_end_matches('/')),
                _ => f.to_owned(),
            });
        } else if let (Some(f), Some(n), Some(h)) =
            (&file, attr(t, "number").and_then(|n| n.parse().ok()), attr(t, "hits").and_then(|h| h.parse().ok()))
        {
            merge(&mut r, f, n, h);
        }
    }
    r
}

pub fn parse_jacoco(text: &str) -> Report {
    let mut r = Report::new();
    let Ok(tag) = Regex::new(r"<(package|sourcefile|line)\s[^>]*>") else { return r };
    let (mut pkg, mut file) = (String::new(), None::<String>);
    for m in tag.find_iter(text) {
        let t = m.as_str();
        if t.starts_with("<package") {
            pkg = attr(t, "name").unwrap_or("").to_owned();
        } else if t.starts_with("<sourcefile") {
            file = attr(t, "name").map(|n| if pkg.is_empty() { n.to_owned() } else { format!("{pkg}/{n}") });
        } else if let (Some(f), Some(n)) = (&file, attr(t, "nr").and_then(|n| n.parse().ok())) {
            // Satırdaki komutlardan en az biri çalıştıysa satır kapsanmıştır.
            let ci: u64 = attr(t, "ci").and_then(|c| c.parse().ok()).unwrap_or(0);
            merge(&mut r, f, n, ci);
        }
    }
    r
}

pub fn parse(text: &str, path: &str, format: CoverageFormat) -> Report {
    match format {
        CoverageFormat::Lcov => parse_lcov(text),
        CoverageFormat::Cobertura => parse_cobertura(text),
        CoverageFormat::Jacoco => parse_jacoco(text),
        CoverageFormat::Auto if text.contains("<sourcefile") || text.contains("JACOCO") => parse_jacoco(text),
        CoverageFormat::Auto if text.contains("<coverage") => parse_cobertura(text),
        CoverageFormat::Auto if path.ends_with(".xml") => parse_cobertura(text),
        CoverageFormat::Auto => parse_lcov(text),
    }
}

/// `git diff -U0` çıktısından dosya başına eklenen/değişen satırlar.
pub fn changed_lines(diff: &str) -> BTreeMap<String, BTreeSet<u32>> {
    let mut out: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
    let mut file: Option<String> = None;
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            file = p.strip_prefix("b/").map(str::to_owned);
        } else if let (Some(h), Some(f)) = (l.strip_prefix("@@ "), &file) {
            // @@ -a,b +c,d @@
            let Some(plus) = h.split_whitespace().find(|x| x.starts_with('+')) else { continue };
            let mut it = plus[1..].split(',');
            let start: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
            let count: u32 = it.next().and_then(|x| x.parse().ok()).unwrap_or(1);
            out.entry(f.clone()).or_default().extend(start..start + count);
        }
    }
    out
}

/// Satır listesi "3-5, 9" biçiminde.
fn ranges(lines: &[u32]) -> String {
    let mut parts: Vec<String> = vec![];
    let mut i = 0;
    while i < lines.len() {
        let mut j = i;
        while j + 1 < lines.len() && lines[j + 1] == lines[j] + 1 {
            j += 1;
        }
        parts.push(if i == j { lines[i].to_string() } else { format!("{}-{}", lines[i], lines[j]) });
        i = j + 1;
    }
    parts.join(", ")
}

impl CoverageProvider {
    pub fn new(cfg: CoverageConfig) -> Self {
        Self { cfg, timeout: None }
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = Some(t);
        self
    }

    async fn git(root: &Path, args: &[&str]) -> Result<std::process::Output, ProviderError> {
        tokio::process::Command::new("git").arg("-C").arg(root).args(args).output().await.map_err(ProviderError::Io)
    }

    async fn run_command(&self, root: &Path) -> Result<Option<String>, ProviderError> {
        let Some((prog, args)) = self.cfg.command.split_first() else { return Ok(None) };
        let prog =
            if Path::new(prog).components().count() > 1 && Path::new(prog).is_relative() { root.join(prog) } else { PathBuf::from(prog) };
        let fut = tokio::process::Command::new(&prog)
            .args(args)
            .current_dir(root)
            .envs(&self.cfg.env)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let out = match self.timeout {
            Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?,
            None => fut.await,
        }
        .map_err(|e| ProviderError::Unavailable(format!("{}: {e}", prog.display())))?;
        if out.status.success() {
            return Ok(None);
        }
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let tail: Vec<&str> = text.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
        Ok(Some(format!(
            "`{}` failed (exit {}). Coverage could not be measured; fix the failing tests.\n{}",
            self.cfg.command.join(" "),
            out.status.code().map_or("signal".into(), |c| c.to_string()),
            tail.join("\n")
        )))
    }

    /// Değişen satırlar. `baseRef` yoksa ya da dosya tabanda yoksa dosyanın tamamı yenidir.
    async fn changes(&self, root: &Path, req: &AnalysisRequest) -> Result<BTreeMap<String, BTreeSet<u32>>, ProviderError> {
        let mut out = BTreeMap::new();
        let Some(base) = &req.base_ref else {
            for f in &req.files {
                out.insert(f.clone(), (1..=line_count(&root.join(f))).collect());
            }
            return Ok(out);
        };
        let mut args = vec!["diff", "-U0", "--no-color", "--no-ext-diff", "--no-renames", base.as_str(), "--"];
        args.extend(req.files.iter().map(String::as_str));
        let d = Self::git(root, &args).await?;
        if !d.status.success() {
            return Err(ProviderError::Protocol(format!("git diff {base} failed: {}", String::from_utf8_lossy(&d.stderr).trim())));
        }
        out = changed_lines(&String::from_utf8_lossy(&d.stdout));
        for f in &req.files {
            if out.contains_key(f) {
                continue;
            }
            // İzlenmeyen yeni dosya git diff'te görünmez.
            let spec = format!("{base}:{f}");
            let in_base = Self::git(root, &["cat-file", "-e", &spec]).await?.status.success();
            if !in_base && root.join(f).is_file() {
                out.insert(f.clone(), (1..=line_count(&root.join(f))).collect());
            }
        }
        Ok(out)
    }

    fn finding(&self, req: &AnalysisRequest, rule: &str, path: &str, line: Option<u32>, message: String) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: PROVIDER_ID.into(), tool: "coverage".into(), engine_version: None, rule_id: rule.into() },
            category: FindingCategory::Test,
            severity: Severity::Major,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: true,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path: path.into(), start_line: line, end_line: line },
            message,
            snapshot_id: Some(req.snapshot_id.clone()),
            provider_issue_id: None,
            remediation: RemediationHint {
                allowed: true,
                scope: "tests-for-changed-code".into(),
                guidance: Some(
                    "Add or extend tests that execute these lines. Do not lower the coverage threshold or exclude the file.".into(),
                ),
            },
            raw: None,
        }
    }
}

fn line_count(p: &Path) -> u32 {
    std::fs::read_to_string(p).map(|c| c.lines().count() as u32).unwrap_or(0)
}

/// Rapordaki yolu değişen dosyayla eşler (mutlak yol, farklı kaynak kökü, paket yolu).
fn lookup<'a>(report: &'a Report, root: &Path, file: &str) -> Option<&'a BTreeMap<u32, u64>> {
    let abs = root.join(file);
    let canon = abs.canonicalize().unwrap_or(abs.clone());
    report.iter().find_map(|(k, v)| {
        let k2 = k.trim_start_matches("./");
        let hit = k2 == file
            || Path::new(k) == abs
            || Path::new(k) == canon
            || file.ends_with(&format!("/{k2}"))
            || (k2.ends_with(&format!("/{file}")) && !Path::new(k).is_absolute());
        hit.then_some(v)
    })
}

#[async_trait]
impl AnalyzerProvider for CoverageProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Test coverage (changed lines)".into(),
            tool: "coverage".into(),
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
        let mut result = AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: req.files.clone(),
            skipped_files: vec![],
            findings: vec![],
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        };
        if let Some(msg) = self.run_command(root).await? {
            result.findings.push(self.finding(req, "coverage:command-failed", PROJECT_SCOPE, None, msg));
            result.finished_at = Timestamp::now();
            return Ok(result);
        }
        let report_path = root.join(&self.cfg.report);
        let text = std::fs::read_to_string(&report_path)
            .map_err(|e| ProviderError::Unavailable(format!("coverage report {} not readable: {e}", self.cfg.report)))?;
        let report = parse(&text, &self.cfg.report, self.cfg.format);
        if report.is_empty() {
            return Err(ProviderError::Protocol(format!("coverage report {} contains no line data", self.cfg.report)));
        }
        let mut sources = GlobSetBuilder::new();
        for g in &self.cfg.sources {
            sources.add(Glob::new(g).map_err(|e| ProviderError::Config(format!("coverage.sources {g}: {e}")))?);
        }
        let sources = sources.build().map_err(|e| ProviderError::Config(e.to_string()))?;

        let changes = self.changes(root, req).await?;
        let (mut total, mut covered) = (0usize, 0usize);
        let mut per_file: Vec<(String, Vec<u32>, usize)> = vec![];
        for f in &req.files {
            let lines = changes.get(f).cloned().unwrap_or_default();
            let Some(data) = lookup(&report, root, f) else {
                if sources.is_match(f) && !lines.is_empty() {
                    result.findings.push(self.finding(
                        req,
                        "coverage:file-not-tested",
                        f,
                        lines.first().copied(),
                        format!("{f} is not in the coverage report: no test executes it. Add tests for the new code."),
                    ));
                } else {
                    result.skipped_files.push(SkippedFile {
                        path: f.clone(),
                        reason: "not in the coverage report".into(),
                        not_applicable: true,
                    });
                }
                continue;
            };
            let measured: Vec<u32> = lines.iter().copied().filter(|l| data.contains_key(l)).collect();
            let missed: Vec<u32> = measured.iter().copied().filter(|l| data.get(l).copied().unwrap_or(0) == 0).collect();
            total += measured.len();
            covered += measured.len() - missed.len();
            if !missed.is_empty() {
                per_file.push((f.clone(), missed, measured.len()));
            }
        }
        if total > 0 {
            let pct = covered as f64 * 100.0 / total as f64;
            if pct + 1e-9 < self.cfg.minimum {
                for (f, missed, measured) in per_file {
                    result.findings.push(self.finding(
                        req,
                        "coverage:new-lines",
                        &f,
                        missed.first().copied(),
                        format!(
                            "{} of {measured} changed lines in this file are not covered by tests (lines {}). Coverage of changed lines is {pct:.1}%; the minimum is {:.0}%.",
                            missed.len(),
                            ranges(&missed),
                            self.cfg.minimum
                        ),
                    ));
                }
            }
        }
        result.finished_at = Timestamp::now();
        Ok(result)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parsers_read_line_hits() {
        let l = parse("SF:src/a.js\nDA:1,1\nDA:2,0\nend_of_record\n", "lcov.info", CoverageFormat::Auto);
        assert_eq!(l["src/a.js"][&1], 1);
        assert_eq!(l["src/a.js"][&2], 0);
        let c = parse(
            r#"<?xml version="1.0"?><coverage><sources><source>/r</source></sources><packages><package><classes>
            <class name="a" filename="pkg/a.py"><methods/><lines><line number="3" hits="2"/><line hits="0" number="4"/></lines></class>
            </classes></package></packages></coverage>"#,
            "coverage.xml",
            CoverageFormat::Auto,
        );
        assert_eq!(c["/r/pkg/a.py"][&3], 2);
        assert_eq!(c["/r/pkg/a.py"][&4], 0);
        let j = parse(
            r#"<report name="x"><package name="com/acme"><sourcefile name="A.java"><line nr="7" mi="0" ci="3" mb="0" cb="0"/><line nr="8" mi="2" ci="0"/></sourcefile></package></report>"#,
            "jacoco.xml",
            CoverageFormat::Auto,
        );
        assert_eq!(j["com/acme/A.java"][&7], 3);
        assert_eq!(j["com/acme/A.java"][&8], 0);
    }

    #[test]
    fn diff_hunks_and_ranges() {
        let d = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,0 +2,3 @@\n+a\n+b\n+c\n@@ -9 +12 @@\n-x\n+y\n@@ -20,2 +24,0 @@\n";
        let c = changed_lines(d);
        assert_eq!(c["x"].iter().copied().collect::<Vec<_>>(), vec![2, 3, 4, 12]);
        assert_eq!(ranges(&[1, 2, 3, 7, 9, 10]), "1-3, 7, 9-10");
    }

    fn git(root: &Path, args: &[&str]) {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(root)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }

    fn cfg(min: f64) -> CoverageConfig {
        CoverageConfig {
            command: vec![],
            report: "coverage/lcov.info".into(),
            format: CoverageFormat::Auto,
            minimum: min,
            sources: vec!["src/**".into()],
            env: Default::default(),
        }
    }

    #[tokio::test]
    async fn only_changed_lines_count() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        git(r, &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::write(r.join("src/a.js"), "old1\nold2\n").unwrap();
        git(r, &["add", "-A"]);
        git(r, &["commit", "-q", "-m", "init"]);
        // Eski satırlar (1-2) kapsanmıyor ama bu değişikliğin sorunu değil; yeni satırlar 3-5.
        std::fs::write(r.join("src/a.js"), "old1\nold2\nnew3\nnew4\nnew5\n").unwrap();
        std::fs::write(r.join("src/b.js"), "x\n").unwrap();
        std::fs::create_dir_all(r.join("coverage")).unwrap();
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: r.to_string_lossy().into(),
            files: vec!["src/a.js".into(), "src/b.js".into()],
            base_ref: Some("HEAD".into()),
        };
        std::fs::write(r.join("coverage/lcov.info"), "SF:src/a.js\nDA:1,0\nDA:2,0\nDA:3,1\nDA:4,1\nDA:5,0\nend_of_record\n").unwrap();
        let res = CoverageProvider::new(cfg(60.0)).analyze(&req).await.unwrap();
        // 2/3 = %66.7 ≥ %60: a.js geçer; b.js ise raporda yok ve `sources` altında.
        assert_eq!(res.findings.len(), 1, "{:?}", res.findings);
        assert_eq!(res.findings[0].source.rule_id, "coverage:file-not-tested");
        let res = CoverageProvider::new(cfg(80.0)).analyze(&req).await.unwrap();
        let f = res.findings.iter().find(|f| f.source.rule_id == "coverage:new-lines").unwrap();
        assert_eq!((f.location.path.as_str(), f.location.start_line), ("src/a.js", Some(5)));
        assert!(f.message.contains("1 of 3 changed lines") && f.message.contains("66.7%"), "{}", f.message);
        std::fs::remove_file(r.join("coverage/lcov.info")).unwrap();
        assert!(CoverageProvider::new(cfg(80.0)).analyze(&req).await.is_err(), "rapor yoksa PASS değil");
    }

    #[tokio::test]
    async fn failing_command_is_a_blocking_project_finding() {
        let d = tempfile::tempdir().unwrap();
        let mut c = cfg(80.0);
        c.command = vec!["sh".into(), "-c".into(), "echo 2 failed; exit 1".into()];
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: d.path().to_string_lossy().into(),
            files: vec![],
            base_ref: None,
        };
        let r = CoverageProvider::new(c).analyze(&req).await.unwrap();
        assert_eq!(r.findings[0].source.rule_id, "coverage:command-failed");
        assert!(r.findings[0].message.contains("2 failed"));
    }
}
