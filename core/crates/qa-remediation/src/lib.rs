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

pub fn build_task(
    session: &QualitySession,
    iteration: u32,
    provider: &str,
    assurance: AssuranceLevel,
    blocking: &[&Classified],
) -> RemediationTask {
    let findings = blocking
        .iter()
        .take(MAX_FEEDBACK_FINDINGS)
        .map(|c| {
            let f = &c.finding;
            FeedbackFinding {
                rule_key: f.source.rule_id.clone(),
                severity: format!("{:?}", f.severity).to_uppercase(),
                kind: kind_of(&f.category).into(),
                file: f.location.path.clone(),
                line: f.location.start_line,
                message: f.message.clone(),
                remediation: f.remediation.guidance.clone(),
                introduced_by_current_session: f.is_new,
            }
        })
        .collect();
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
        s.push_str(&format!("- [{}] {}{} {} ({})\n", f.severity, f.file, line, f.message, f.rule_key));
    }
    if total_blocking > task.findings.len() {
        s.push_str(&format!("- ... and {} more\n", total_blocking - task.findings.len()));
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
}
