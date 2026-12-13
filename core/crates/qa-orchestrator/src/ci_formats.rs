//! CI/CD sistemlerinin kendi rapor biçimleri: GitLab Code Quality, JUnit XML (Jenkins, Azure
//! DevOps, GitLab, Bitbucket test raporları), Markdown özeti (PR yorumu, step summary). Ayrıca
//! pipeline ortamından hedef dalın bulunması (`--base auto`).

use crate::ci::CiReport;
use qa_domain::{GateOutcome, Severity};
use std::collections::BTreeMap;

fn severity_word(s: Severity) -> &'static str {
    match s {
        Severity::Info => "info",
        Severity::Minor => "minor",
        Severity::Major => "major",
        Severity::Critical => "critical",
        Severity::Blocker => "blocker",
    }
}

fn outcome_word(o: GateOutcome) -> &'static str {
    match o {
        GateOutcome::Pass => "PASS",
        GateOutcome::Fail => "FAIL",
        GateOutcome::Unknown => "UNKNOWN",
        GateOutcome::Waived => "WAIVED",
    }
}

/// GitLab Code Quality raporu (`artifacts:reports:codequality`). Yalnızca engelleyen bulgular
/// listelenir: merge request widget'ı "yeni sorunlar"ı gösterir.
pub fn gitlab_code_quality(report: &CiReport) -> serde_json::Value {
    report
        .findings
        .iter()
        .filter(|c| c.blocking)
        .map(|c| {
            let f = &c.finding;
            serde_json::json!({
                "description": f.message,
                "check_name": f.source.rule_id,
                "fingerprint": f.id,
                "severity": severity_word(f.severity),
                "location": {"path": f.location.path, "lines": {"begin": f.location.start_line.unwrap_or(1)}},
                "categories": ["Bug Risk"],
                "engine_name": format!("qualityagent/{}", f.source.provider),
            })
        })
        .collect::<Vec<_>>()
        .into()
}

fn xml(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&apos;"),
            c if (c as u32) < 0x20 && !matches!(c, '\n' | '\t' | '\r') => {}
            c => o.push(c),
        }
    }
    o
}

/// JUnit XML: her doğrulayıcı bir test, engelleyen bulgular ve doğrulayıcı hataları `failure`.
/// Gate kararı ayrı bir `quality-gate` testidir: UNKNOWN da başarısızlıktır (fail-closed).
pub fn junit(report: &CiReport) -> String {
    let mut by_provider: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for o in &report.providers {
        by_provider.entry(o.provider_id.as_str()).or_default();
    }
    for c in report.findings.iter().filter(|c| c.blocking) {
        let f = &c.finding;
        let at = f.location.start_line.map(|l| format!("{}:{l}", f.location.path)).unwrap_or_else(|| f.location.path.clone());
        by_provider.entry(f.source.provider.as_str()).or_default().push(format!("{at} [{}] {}", f.source.rule_id, f.message));
    }
    let errors: BTreeMap<&str, &str> =
        report.providers.iter().filter_map(|o| o.error.as_deref().map(|e| (o.provider_id.as_str(), e))).collect();
    let mut cases = String::new();
    let mut failures = 0;
    for (p, items) in &by_provider {
        cases.push_str(&format!("    <testcase classname=\"qualityagent\" name=\"{}\">", xml(p)));
        if let Some(e) = errors.get(p) {
            failures += 1;
            cases.push_str(&format!("<failure message=\"{} did not run\">{}</failure>", xml(p), xml(e)));
        } else if !items.is_empty() {
            failures += 1;
            cases.push_str(&format!("<failure message=\"{} blocking issue(s)\">{}</failure>", items.len(), xml(&items.join("\n"))));
        }
        cases.push_str("</testcase>\n");
    }
    let d = &report.decision;
    let passed = matches!(d.outcome, GateOutcome::Pass | GateOutcome::Waived);
    cases.push_str("    <testcase classname=\"qualityagent\" name=\"quality-gate\">");
    if !passed {
        failures += 1;
        cases.push_str(&format!("<failure message=\"{}\">{}</failure>", outcome_word(d.outcome), xml(&crate::reasons_text(d))));
    }
    cases.push_str("</testcase>\n");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites name=\"QualityAgent\">\n  <testsuite name=\"QualityAgent quality gate\" tests=\"{}\" failures=\"{failures}\" errors=\"0\">\n{cases}  </testsuite>\n</testsuites>\n",
        by_provider.len() + 1
    )
}

/// Markdown özeti: PR/MR yorumu, GitHub step summary, Azure `##vso[task.uploadsummary]`.
pub fn markdown(report: &CiReport) -> String {
    let d = &report.decision;
    let icon = match d.outcome {
        GateOutcome::Pass | GateOutcome::Waived => "✅",
        GateOutcome::Fail => "❌",
        GateOutcome::Unknown => "⚠️",
    };
    let mut s = format!(
        "## {icon} QualityAgent: {}\n\n{} changed file(s) compared with `{}`.",
        outcome_word(d.outcome),
        report.changed_files.len(),
        &report.base_commit[..report.base_commit.len().min(12)]
    );
    if !matches!(d.outcome, GateOutcome::Pass) && !d.reasons.is_empty() {
        s.push_str(&format!(" {}.", crate::reasons_text(d)));
    }
    s.push_str("\n\n| Validator | Status |\n|---|---|\n");
    for o in &report.providers {
        let status = match (&o.result, &o.error) {
            (_, Some(e)) => format!("not run: {}", e.replace('|', "\\|").lines().next().unwrap_or("")),
            (Some(r), None) => format!("{} file(s)", r.analyzed_files.len()),
            (None, None) => "—".into(),
        };
        s.push_str(&format!("| `{}` | {status} |\n", o.provider_id));
    }
    let blocking: Vec<_> = report.findings.iter().filter(|c| c.blocking).collect();
    if !blocking.is_empty() {
        s.push_str("\n### Blocking issues\n\n| Location | Rule | Severity | Message |\n|---|---|---|---|\n");
        for c in blocking.iter().take(50) {
            let f = &c.finding;
            let at = f.location.start_line.map(|l| format!("{}:{l}", f.location.path)).unwrap_or_else(|| f.location.path.clone());
            s.push_str(&format!(
                "| `{at}` | `{}` | {} | {} |\n",
                f.source.rule_id,
                severity_word(f.severity),
                f.message.replace('|', "\\|").replace('\n', " ")
            ));
        }
        if blocking.len() > 50 {
            s.push_str(&format!("\n…and {} more.\n", blocking.len() - 50));
        }
    }
    s
}

/// CI sistemi ve hedef dal. `env` ortam değişkenlerini okur (testte sahte ortam verilir).
pub fn detect_base(env: impl Fn(&str) -> Option<String>) -> Option<(&'static str, String)> {
    let get = |k: &str| env(k).filter(|v| !v.trim().is_empty());
    let origin = |b: String| {
        let b = b.trim_start_matches("refs/heads/").to_owned();
        if b.starts_with("origin/") { b } else { format!("origin/{b}") }
    };
    if let Some(b) = get("GITHUB_BASE_REF") {
        return Some(("github-actions", origin(b)));
    }
    if let Some(b) = get("CI_MERGE_REQUEST_TARGET_BRANCH_NAME") {
        return Some(("gitlab-ci", origin(b)));
    }
    if let Some(b) = get("SYSTEM_PULLREQUEST_TARGETBRANCH") {
        return Some(("azure-pipelines", origin(b)));
    }
    if let Some(b) = get("CHANGE_TARGET") {
        return Some(("jenkins", origin(b)));
    }
    if let Some(b) = get("BITBUCKET_PR_DESTINATION_BRANCH") {
        return Some(("bitbucket-pipelines", origin(b)));
    }
    // GitLab dal pipeline'ı (MR değil): bir önceki push'un commit'i.
    if let Some(b) = get("CI_COMMIT_BEFORE_SHA").filter(|b| b.chars().any(|c| c != '0')) {
        return Some(("gitlab-ci", b));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: BTreeMap<String, String> = pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn detects_the_target_branch_of_each_ci_system() {
        assert_eq!(detect_base(env(&[("GITHUB_BASE_REF", "main")])), Some(("github-actions", "origin/main".into())));
        assert_eq!(detect_base(env(&[("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "develop")])), Some(("gitlab-ci", "origin/develop".into())));
        assert_eq!(
            detect_base(env(&[("SYSTEM_PULLREQUEST_TARGETBRANCH", "refs/heads/release/2.0")])),
            Some(("azure-pipelines", "origin/release/2.0".into()))
        );
        assert_eq!(detect_base(env(&[("CHANGE_TARGET", "main")])), Some(("jenkins", "origin/main".into())));
        assert_eq!(detect_base(env(&[("BITBUCKET_PR_DESTINATION_BRANCH", "main")])), Some(("bitbucket-pipelines", "origin/main".into())));
        assert_eq!(detect_base(env(&[("CI_COMMIT_BEFORE_SHA", "0000000000000000000000000000000000000000")])), None);
        assert_eq!(detect_base(env(&[("CI_COMMIT_BEFORE_SHA", "abc123")])), Some(("gitlab-ci", "abc123".into())));
        assert_eq!(detect_base(env(&[("GITHUB_BASE_REF", "")])), None);
    }
}
