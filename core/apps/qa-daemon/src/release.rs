//! `qualityagent release check`: sürüm hazırlığı.
//!
//! Son sürümden (`--from`) bu yana HEAD için denetimler:
//!
//! 1. Çalışma ağacı temiz.
//! 2. Kalite gate'i, `--from` ile HEAD arasındaki bütün değişiklik için PASS.
//! 3. Waiver'lar: süresi geçmiş ya da policy'ye uymayan kayıt yok; yakında dolacaklar uyarıdır.
//! 4. Depoda CHANGELOG varsa bu aralıkta güncellenmiş.
//! 5. `--artifact` verilmişse her artifact için güvenilir, HEAD commit'ine ait ve gate'ten
//!    geçmiş bir kanıt var (`qualityagent provenance`).

use anyhow::{Context, Result};
use qa_domain::GateOutcome;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Debug, Serialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warn,
    Fail,
    /// Kanıt eksik (gate UNKNOWN).
    Unknown,
}

#[derive(Debug, Serialize)]
pub struct Check {
    pub name: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Readiness {
    pub from: String,
    pub head: String,
    pub ready: bool,
    pub checks: Vec<Check>,
}

impl Readiness {
    /// 0 hazır, 1 hazır değil, 2 kanıt eksik.
    pub fn exit_code(&self) -> i32 {
        if self.checks.iter().any(|c| c.status == Status::Fail) {
            1
        } else if self.checks.iter().any(|c| c.status == Status::Unknown) {
            2
        } else {
            0
        }
    }
}

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let o = std::process::Command::new("git").arg("-C").arg(root).args(args).output()?;
    if !o.status.success() {
        anyhow::bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

const CHANGELOGS: [&str; 4] = ["CHANGELOG.md", "CHANGES.md", "CHANGELOG", "HISTORY.md"];

pub struct Args<'a> {
    pub ci: crate::ci::CiArgs<'a>,
    pub artifacts: &'a [PathBuf],
    pub bundles: &'a [PathBuf],
    pub trust: &'a [String],
    /// Bu kadar gün içinde dolacak waiver'lar uyarıdır.
    pub warn_days: i64,
}

pub fn check(home: &Path, a: &Args<'_>) -> Result<Readiness> {
    let root = qa_workspace::Git::new(a.ci.path).toplevel().context("not a git repository")?;
    let head = qa_workspace::Git::new(&root).head()?;
    let mut checks = vec![];

    let dirty = git(&root, &["status", "--porcelain"])?;
    checks.push(Check {
        name: "working tree is clean".into(),
        status: if dirty.trim().is_empty() { Status::Pass } else { Status::Fail },
        detail: if dirty.trim().is_empty() { "ok".into() } else { format!("{} uncommitted path(s)", dirty.lines().count()) },
    });

    let g = crate::ci::gate(home, &a.ci)?;
    let (status, detail) = match g.report.decision.outcome {
        GateOutcome::Pass => (Status::Pass, format!("{} changed file(s) since {}", g.report.changed_files.len(), g.base)),
        GateOutcome::Waived => (Status::Pass, format!("{} changed file(s), passed with waivers", g.report.changed_files.len())),
        GateOutcome::Fail => (Status::Fail, qa_orchestrator::reasons_text(&g.report.decision)),
        GateOutcome::Unknown => (Status::Unknown, qa_orchestrator::reasons_text(&g.report.decision)),
    };
    checks.push(Check { name: format!("quality gate since {}", g.base), status, detail });

    let text = std::fs::read_to_string(root.join(qa_policy::waivers::WAIVERS_FILE)).unwrap_or_default();
    let file = if text.trim().is_empty() { Ok(Default::default()) } else { qa_policy::waivers::parse(&text) };
    let today = qa_policy::waivers::today();
    let rules = g.policy.waiver_rules();
    checks.push(match file {
        Err(e) => Check { name: "waivers are valid".into(), status: Status::Fail, detail: e },
        Ok(f) => {
            let mut bad = vec![];
            let mut soon = vec![];
            for w in &f.waivers {
                match w.status(&rules, today) {
                    qa_policy::waivers::WaiverStatus::Active => {
                        let exp = time::Date::parse(w.expires.trim(), &time::format_description::well_known::Iso8601::DATE).ok();
                        if exp.is_some_and(|e| (e - today).whole_days() <= a.warn_days) {
                            soon.push(format!("{} ({})", w.id, w.expires));
                        }
                    }
                    qa_policy::waivers::WaiverStatus::Expired => bad.push(format!("{} expired {}", w.id, w.expires)),
                    qa_policy::waivers::WaiverStatus::Invalid(why) => bad.push(format!("{}: {why}", w.id)),
                }
            }
            if !bad.is_empty() {
                Check { name: "waivers are valid".into(), status: Status::Fail, detail: bad.join("; ") }
            } else if !soon.is_empty() {
                Check {
                    name: "waivers are valid".into(),
                    status: Status::Warn,
                    detail: format!("expiring within {} days: {}", a.warn_days, soon.join(", ")),
                }
            } else {
                Check { name: "waivers are valid".into(), status: Status::Pass, detail: format!("{} active", f.waivers.len()) }
            }
        }
    });

    if let Some(log) = CHANGELOGS.iter().find(|f| root.join(f).is_file()) {
        let changed = git(&root, &["diff", "--name-only", &format!("{}...HEAD", g.report.base_commit), "--", log])?;
        checks.push(Check {
            name: format!("{log} is updated"),
            status: if changed.trim().is_empty() { Status::Fail } else { Status::Pass },
            detail: if changed.trim().is_empty() { format!("{log} has no entry for this release") } else { "ok".into() },
        });
    }

    if !a.artifacts.is_empty() {
        let keys = crate::provenance::trusted_keys(home, &root, a.trust)?;
        let mut envelopes = vec![];
        for b in a.bundles {
            envelopes.extend(crate::provenance::read_bundle(b)?);
        }
        checks.push(match crate::provenance::verify(&envelopes, a.artifacts, &keys, Some(&head)) {
            Ok(v) => Check {
                name: "artifacts are attested".into(),
                status: Status::Pass,
                detail: v.iter().map(|x| format!("{} {}", x.artifact, x.outcome)).collect::<Vec<_>>().join(", "),
            },
            Err(e) => Check { name: "artifacts are attested".into(), status: Status::Fail, detail: format!("{e:#}") },
        });
    }

    let ready = checks.iter().all(|c| matches!(c.status, Status::Pass | Status::Warn));
    Ok(Readiness { from: g.base, head, ready, checks })
}

pub fn print(r: &Readiness) {
    println!("release readiness: {} → {}", r.from, &r.head[..r.head.len().min(12)]);
    for c in &r.checks {
        let icon = match c.status {
            Status::Pass => "✓",
            Status::Warn => "!",
            Status::Fail => "✗",
            Status::Unknown => "?",
        };
        println!("  {icon} {:<34} {}", c.name, c.detail);
    }
    println!("{}", if r.ready { "READY" } else { "NOT READY" });
}
