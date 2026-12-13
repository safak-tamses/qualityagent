//! Remediation Coordinator v1 (platform §13, MVP §8).
//!
//! - `LoopGuard`: maksimum tur ve no-progress/cycle tespiti.
//! - `build_task`: engelleyen bulgulardan `RemediationTask` üretir.
//! - `render_for_agent`: task'ı coding agent'ın bir sonraki turunun prompt'u
//!   olacak metne çevirir (Claude Code / Copilot `reason`, gateway feedback mesajı).

use qa_domain::*;
use qa_findings::Classified;
use std::collections::BTreeSet;

/// Feedback'te gönderilen en fazla bulgu sayısı (bağlam taşmasını önler).
pub const MAX_FEEDBACK_FINDINGS: usize = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopDecision {
    /// Bir düzeltme turu daha verilebilir; `iteration` 1 tabanlıdır.
    Repair {
        iteration: u32,
    },
    LimitReached,
    /// Aynı engelleyen bulgu kümesi `threshold` tur boyunca değişmedi.
    NoProgress,
}

/// Turlar arası engelleyen bulgu kümelerinin geçmişi.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct LoopHistory {
    pub rounds: Vec<BTreeSet<String>>,
}

impl LoopHistory {
    pub fn record(&mut self, blocking_fingerprints: BTreeSet<String>) {
        self.rounds.push(blocking_fingerprints);
    }

    /// Son `threshold + 1` tur birebir aynıysa ilerleme yok demektir.
    pub fn stalled(&self, threshold: u32) -> bool {
        let n = threshold as usize + 1;
        if threshold == 0 || self.rounds.len() < n {
            return false;
        }
        let tail = &self.rounds[self.rounds.len() - n..];
        tail.windows(2).all(|w| w[0] == w[1])
    }
}

/// Engelleyen bulgular bulunduktan sonra bir sonraki adıma karar verir.
/// `history` bu turun bulgularını zaten içermelidir.
pub fn decide(repair_count: u32, max_repair_loops: u32, history: &LoopHistory, no_progress_threshold: u32) -> LoopDecision {
    if repair_count >= max_repair_loops {
        LoopDecision::LimitReached
    } else if history.stalled(no_progress_threshold) {
        LoopDecision::NoProgress
    } else {
        LoopDecision::Repair { iteration: repair_count + 1 }
    }
}

fn kind_of(c: &FindingCategory) -> &'static str {
    match c {
        FindingCategory::Bug | FindingCategory::Reliability => "BUG",
        FindingCategory::Vulnerability | FindingCategory::Security => "VULNERABILITY",
        FindingCategory::SecurityHotspot => "SECURITY_HOTSPOT",
        _ => "CODE_SMELL",
    }
}

fn feedback(f: &Finding) -> FeedbackFinding {
    FeedbackFinding {
        rule_key: f.source.rule_id.clone(),
        severity: format!("{:?}", f.severity).to_uppercase(),
        kind: kind_of(&f.category).into(),
        file: f.location.path.clone(),
        line: f.location.start_line,
        message: f.message.clone(),
        remediation: f.remediation.guidance.clone(),
        introduced_by_current_session: f.is_new,
        also_reported_as: vec![],
    }
}

/// Bulgu korelasyonu v1 (platform §12.2): farklı provider'ların aynı dosya ve satır için
/// bildirdiği bulgular aynı sorunun farklı görünümleri sayılır ve tek görev maddesinde
/// birleştirilir. En yüksek önem derecesine sahip bulgu ana madde olur. Aynı provider'ın
/// aynı satırdaki farklı kuralları ayrı sorunlardır ve birleştirilmez. Gate kararı
/// birleştirmeden etkilenmez; her bulgu ayrı ayrı engellemeye devam eder.
pub fn correlate(blocking: &[&Classified]) -> Vec<FeedbackFinding> {
    let mut sorted: Vec<&Finding> = blocking.iter().map(|c| &c.finding).collect();
    // Önce en ciddi bulgu: grubun ana maddesi o olur. Sıralama kararlıdır (girdi sırası korunur).
    sorted.sort_by_key(|f| std::cmp::Reverse(f.severity));
    let mut out: Vec<(FeedbackFinding, BTreeSet<String>)> = vec![];
    for f in sorted {
        let line = f.location.start_line;
        let group = out.iter_mut().find(|(g, providers)| {
            line.is_some() && g.file == f.location.path && g.line == line && !providers.contains(&f.source.provider)
        });
        match group {
            Some((g, providers)) => {
                providers.insert(f.source.provider.clone());
                g.also_reported_as.push(f.source.rule_id.clone());
                if g.remediation.is_none() {
                    g.remediation = f.remediation.guidance.clone();
                }
            }
            None => out.push((feedback(f), BTreeSet::from([f.source.provider.clone()]))),
        }
    }
    // Agent'a dosya ve satır sırasıyla sunulur.
    let mut items: Vec<FeedbackFinding> = out.into_iter().map(|(g, _)| g).collect();
    items.sort_by(|a, b| (a.file.as_str(), a.line).cmp(&(b.file.as_str(), b.line)));
    items
}

pub fn build_task(
    session: &QualitySession,
    iteration: u32,
    provider: &str,
    assurance: AssuranceLevel,
    blocking: &[&Classified],
) -> RemediationTask {
    let findings = correlate(blocking).into_iter().take(MAX_FEEDBACK_FINDINGS).collect();
    RemediationTask {
        quality_session_id: session.id.clone(),
        iteration,
        max_repair_loops: session.max_repair_loops,
        decision: RemediationDecision::BlockAndRepair,
        provider: provider.into(),
        assurance_level: assurance,
        findings,
        constraints: default_constraints(),
    }
}

/// Agent'ın bir sonraki turunun prompt'u. Önce insan/model için kısa talimat,
/// ardından makine tarafından işlenebilir JSON.
pub fn render_for_agent(task: &RemediationTask, total_blocking: usize) -> String {
    let mut s = format!(
        "QualityAgent quality gate BLOCKED this change (repair iteration {}/{}).\n\
         {} new issue(s) were found by {} ({:?} analysis) in the code you produced in this session.\n\
         Fix every finding below in the same files, then finish your turn again; the code will be re-analyzed automatically.\n",
        task.iteration, task.max_repair_loops, total_blocking, task.provider, task.assurance_level,
    );
    for f in &task.findings {
        let line = f.line.map(|l| format!(":{l}")).unwrap_or_default();
        let also =
            if f.also_reported_as.is_empty() { String::new() } else { format!("; also reported as {}", f.also_reported_as.join(", ")) };
        s.push_str(&format!("- [{}] {}{} {} ({}{})\n", f.severity, f.file, line, f.message, f.rule_key, also));
    }
    let shown: usize = task.findings.iter().map(|f| 1 + f.also_reported_as.len()).sum();
    if total_blocking > shown {
        s.push_str(&format!("- ... and {} more\n", total_blocking - shown));
    }
    s.push_str("Rules:\n");
    for c in &task.constraints {
        s.push_str(&format!("- {c}\n"));
    }
    s.push_str("\n```json qualityagent-feedback\n");
    s.push_str(&serde_json::to_string_pretty(task).unwrap_or_default());
    s.push_str("\n```\n");
    s
}

/// Analiz hook süresini aşınca agent'a verilen bekleme mesajı (MVP §9.1.1).
pub fn render_wait_message() -> String {
    "QualityAgent is still analyzing your changes. Do not modify files; briefly wait and then finish your turn again \
     so the quality gate result can be applied."
        .into()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn set(xs: &[&str]) -> BTreeSet<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn limit_and_progress() {
        let mut h = LoopHistory::default();
        h.record(set(&["a"]));
        assert_eq!(decide(0, 2, &h, 2), LoopDecision::Repair { iteration: 1 });
        h.record(set(&["a"]));
        assert_eq!(decide(1, 5, &h, 2), LoopDecision::Repair { iteration: 2 });
        h.record(set(&["a"]));
        assert_eq!(decide(2, 5, &h, 2), LoopDecision::NoProgress);
        assert_eq!(decide(2, 2, &h, 2), LoopDecision::LimitReached);
    }

    #[test]
    fn changing_findings_is_progress() {
        let mut h = LoopHistory::default();
        h.record(set(&["a"]));
        h.record(set(&["b"]));
        h.record(set(&["b"]));
        assert!(!h.stalled(2));
    }

    fn cl(provider: &str, rule: &str, path: &str, line: u32, sev: Severity) -> Classified {
        Classified {
            finding: Finding {
                id: format!("{provider}{rule}{line}"),
                source: FindingSource { provider: provider.into(), tool: "t".into(), engine_version: None, rule_id: rule.into() },
                category: FindingCategory::Vulnerability,
                severity: sev,
                confidence: Confidence::High,
                status: FindingStatus::Open,
                is_new: true,
                baseline_match: BaselineMatch::None,
                location: Location { path: path.into(), start_line: Some(line), end_line: Some(line) },
                message: format!("{rule} message"),
                snapshot_id: None,
                provider_issue_id: None,
                remediation: RemediationHint::default(),
                raw: None,
            },
            blocking: true,
            reason: None,
        }
    }

    #[test]
    fn same_line_from_different_providers_becomes_one_item() {
        let a = cl("sonarqube-ide", "javascript:S6418", "a.js", 3, Severity::Major);
        let b = cl("secrets", "secrets:stripe-key", "a.js", 3, Severity::Blocker);
        let c = cl("sonarqube-ide", "javascript:S1523", "a.js", 7, Severity::Critical);
        let items = correlate(&[&a, &b, &c]);
        assert_eq!(items.len(), 2);
        // En ciddi bulgu ana madde olur.
        assert_eq!(items[0].rule_key, "secrets:stripe-key");
        assert_eq!(items[0].also_reported_as, vec!["javascript:S6418".to_string()]);
        assert_eq!(items[1].rule_key, "javascript:S1523");
    }

    #[test]
    fn same_provider_rules_on_one_line_stay_separate() {
        let a = cl("sonarqube-ide", "javascript:S1523", "a.js", 3, Severity::Critical);
        let b = cl("sonarqube-ide", "javascript:S4790", "a.js", 3, Severity::Critical);
        assert_eq!(correlate(&[&a, &b]).len(), 2);
    }

    #[test]
    fn rendered_count_accounts_for_merged_findings() {
        let a = cl("p1", "r1", "a.js", 3, Severity::Major);
        let b = cl("p2", "r2", "a.js", 3, Severity::Major);
        let t = RemediationTask {
            quality_session_id: SessionId::from("s"),
            iteration: 1,
            max_repair_loops: 5,
            decision: RemediationDecision::BlockAndRepair,
            provider: "p1, p2".into(),
            assurance_level: AssuranceLevel::IdeLocal,
            findings: correlate(&[&a, &b]),
            constraints: default_constraints(),
        };
        let text = render_for_agent(&t, 2);
        assert!(text.contains("also reported as r2"), "{text}");
        assert!(!text.contains("more"), "{text}");
    }
}
