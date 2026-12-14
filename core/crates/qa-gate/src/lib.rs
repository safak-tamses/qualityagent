//! Quality Gate (platform §14, MVP §10). Gate bir LLM kararı değildir: policy
//! ve provider sonuçlarını değerlendiren saf, deterministik bir fonksiyondur.
//!
//! ```text
//! PASS ancak:
//!   tüm zorunlu provider'lar sağlıklı ve sonuç üretti
//!   VE her analiz tamamlandı
//!   VE analiz edilen snapshot = candidate snapshot (önce/sonra hash)
//!   VE assurance ≥ policy minimumu
//!   VE baseline geçerli
//!   VE analiz edilmemiş değişen dosya yok
//!   VE kaydedilmemiş IDE buffer'ı yok
//!   VE engelleyen bulgu = 0
//! ```
//! Kanıt eksikse UNKNOWN (fail-closed). Engelleyen bulgu varsa FAIL; bu durumda
//! kanıt eksikleri de gerekçelere eklenir ama sonuç FAIL kalır ki düzeltme
//! döngüsü somut bulgularla devam edebilsin.

use qa_domain::*;
use qa_findings::Comparison;
use qa_policy::QualityPolicy;
use std::collections::BTreeSet;

/// Bir provider'ın bu değerlendirmeye katkısı.
#[derive(Clone, Debug)]
pub struct ProviderOutcome {
    pub provider_id: String,
    pub health: ProviderHealth,
    pub result: Option<AnalysisResult>,
    /// Sonuç alınamadıysa nedeni.
    pub error: Option<String>,
}

#[derive(Clone, Debug)]
pub struct GateInput<'a> {
    pub session_id: SessionId,
    pub policy: &'a QualityPolicy,
    /// Analiz öncesi alınan candidate snapshot'ı.
    pub expected_snapshot: SnapshotId,
    /// Analiz sonrası yeniden hesaplanan snapshot.
    pub current_snapshot: SnapshotId,
    pub providers: &'a [ProviderOutcome],
    pub comparison: &'a Comparison,
    /// Analiz edilmesi gereken (silinmemiş, hariç tutulmamış) dosyalar.
    pub required_files: &'a [String],
    pub dirty_buffers: &'a [String],
}

/// Kodu analiz etmeyen, yalnızca belirli riskleri (agent kontrol dosyaları, gizli karakterler)
/// arayan tamamlayıcı kontroller. Bulguları karara girer; ama tek başına "analiz edildi" kanıtı
/// sayılmaz: başka analizci yoksa karar yine `UNKNOWN` olur.
pub const SUPPLEMENTARY_PROVIDERS: &[&str] = &["agent-guard"];

fn supplementary(id: &str) -> bool {
    SUPPLEMENTARY_PROVIDERS.contains(&id)
}

pub fn evaluate(input: &GateInput<'_>) -> GateDecision {
    let mut reasons = vec![];
    let p = input.policy;

    if input.current_snapshot != input.expected_snapshot {
        reasons.push(GateReason::SnapshotMismatch {
            expected: input.expected_snapshot.to_string(),
            actual: input.current_snapshot.to_string(),
        });
    }

    let present: BTreeSet<&str> = input.providers.iter().map(|o| o.provider_id.as_str()).collect();
    // Doğrulanacak dosya yoksa (ör. agent yalnızca cevap verdi) zorunlu provider'ın çalışmamış olması kanıt eksiği değildir.
    for req in p.required_providers.iter().filter(|_| !input.required_files.is_empty()) {
        if !present.contains(req.as_str()) {
            reasons.push(GateReason::RequiredProviderMissing { provider: req.clone() });
        }
    }
    if input.providers.iter().all(|o| supplementary(&o.provider_id))
        && p.required_providers.iter().all(|r| supplementary(r))
        && !input.required_files.is_empty()
    {
        reasons.push(GateReason::RequiredProviderMissing { provider: "*".into() });
    }

    // Kapsam provider başına değerlendirilir: bir provider'ın atladığı dosyayı başka bir
    // provider'ın analiz etmiş olması onun kanıt eksiğini kapatmaz. Provider'ın kapsamı
    // dışında olduğunu açıkça bildirdiği dosyalar (`not_applicable`) eksik sayılmaz.
    let mut unanalyzed: BTreeSet<String> = BTreeSet::new();
    for o in input.providers {
        if !o.health.is_healthy() {
            let detail = match &o.health {
                ProviderHealth::Degraded { reason } | ProviderHealth::Unhealthy { reason } => reason.clone(),
                ProviderHealth::Healthy => String::new(),
            };
            reasons.push(GateReason::ProviderUnhealthy { provider: o.provider_id.clone(), detail });
        }
        match &o.result {
            None => reasons.push(GateReason::AnalysisIncomplete { provider: o.provider_id.clone() }),
            Some(r) => {
                if !r.completed {
                    reasons.push(GateReason::AnalysisIncomplete { provider: o.provider_id.clone() });
                }
                if r.snapshot_id != input.expected_snapshot {
                    reasons.push(GateReason::SnapshotMismatch {
                        expected: input.expected_snapshot.to_string(),
                        actual: r.snapshot_id.to_string(),
                    });
                }
                if r.assurance_level < p.minimum_assurance {
                    reasons.push(GateReason::AssuranceTooLow {
                        provider: o.provider_id.clone(),
                        actual: format!("{:?}", r.assurance_level),
                        required: format!("{:?}", p.minimum_assurance),
                    });
                }
                let covered: BTreeSet<&str> = r
                    .analyzed_files
                    .iter()
                    .map(String::as_str)
                    .chain(r.skipped_files.iter().filter(|f| f.not_applicable).map(|f| f.path.as_str()))
                    .collect();
                unanalyzed.extend(input.required_files.iter().filter(|f| !covered.contains(f.as_str())).cloned());
            }
        }
    }

    if !unanalyzed.is_empty() {
        reasons.push(GateReason::UnanalyzedFiles { paths: unanalyzed.into_iter().collect() });
    }
    if !input.comparison.baseline_missing.is_empty() {
        reasons.push(GateReason::BaselineUnavailable { paths: input.comparison.baseline_missing.clone() });
    }
    if !input.dirty_buffers.is_empty() {
        reasons.push(GateReason::DirtyBuffers { paths: input.dirty_buffers.to_vec() });
    }

    if !input.comparison.reported.is_empty() {
        let rules: BTreeSet<String> = input.comparison.reported.iter().map(|f| f.source.rule_id.clone()).collect();
        reasons.push(GateReason::ReportOnly { count: input.comparison.reported.len(), rules: rules.into_iter().collect() });
    }
    let blocking: Vec<Finding> = input.comparison.blocking().map(|c| c.finding.clone()).collect();
    if !blocking.is_empty() {
        reasons.push(GateReason::BlockingFindings { count: blocking.len() });
    }

    let outcome = if !blocking.is_empty() {
        GateOutcome::Fail
    } else if reasons.iter().any(GateReason::is_evidence_gap) {
        GateOutcome::Unknown
    } else if !input.comparison.waived.is_empty() {
        let ids: std::collections::BTreeSet<String> = input.comparison.waived.iter().map(|(_, w)| w.clone()).collect();
        reasons.push(GateReason::Waived { count: input.comparison.waived.len(), waivers: ids.into_iter().collect() });
        GateOutcome::Waived
    } else {
        if input.required_files.is_empty() {
            reasons.push(GateReason::NoChanges);
        }
        GateOutcome::Pass
    };

    GateDecision {
        id: DecisionId::generate(),
        session_id: input.session_id.clone(),
        snapshot_id: input.expected_snapshot.clone(),
        outcome,
        reasons,
        blocking_findings: blocking,
        evaluated_at: Timestamp::now(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_findings::Classified;

    fn snap(s: &str) -> SnapshotId {
        SnapshotId(s.into())
    }

    fn result(snapshot: &str, files: &[&str], completed: bool, assurance: AssuranceLevel) -> AnalysisResult {
        AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: "p".into(),
            assurance_level: assurance,
            snapshot_id: snap(snapshot),
            analyzed_files: files.iter().map(|s| s.to_string()).collect(),
            skipped_files: vec![],
            findings: vec![],
            completed,
            started_at: Timestamp::now(),
            finished_at: Timestamp::now(),
            raw: None,
        }
    }

    fn ok(r: AnalysisResult) -> Vec<ProviderOutcome> {
        vec![ProviderOutcome { provider_id: "p".into(), health: ProviderHealth::Healthy, result: Some(r), error: None }]
    }

    fn run(providers: &[ProviderOutcome], cmp: &Comparison, current: &str, dirty: &[String]) -> GateDecision {
        let policy = QualityPolicy { required_providers: vec!["p".into()], ..Default::default() };
        let files = vec!["a".to_string()];
        evaluate(&GateInput {
            session_id: SessionId::from("s"),
            policy: &policy,
            expected_snapshot: snap("s1"),
            current_snapshot: snap(current),
            providers,
            comparison: cmp,
            required_files: &files,
            dirty_buffers: dirty,
        })
    }

    fn blocking_finding() -> Classified {
        Classified {
            finding: Finding {
                id: "fp".into(),
                source: FindingSource { provider: "p".into(), tool: "t".into(), engine_version: None, rule_id: "r".into() },
                category: FindingCategory::Bug,
                severity: Severity::Major,
                confidence: Confidence::High,
                status: FindingStatus::Open,
                is_new: true,
                baseline_match: BaselineMatch::None,
                location: Location { path: "a".into(), start_line: Some(1), end_line: None },
                message: "m".into(),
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
    fn clean_complete_analysis_passes() {
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &Comparison::default(), "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
    }

    #[test]
    fn provider_down_is_unknown_not_pass() {
        // AT-03
        let p = vec![ProviderOutcome {
            provider_id: "p".into(),
            health: ProviderHealth::Unhealthy { reason: "no connection".into() },
            result: None,
            error: Some("x".into()),
        }];
        assert_eq!(run(&p, &Comparison::default(), "s1", &[]).outcome, GateOutcome::Unknown);
    }

    #[test]
    fn file_changed_after_analysis_invalidates_result() {
        // AT-12
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &Comparison::default(), "s2", &[]);
        assert_eq!(d.outcome, GateOutcome::Unknown);
        assert!(d.reasons.iter().any(|r| matches!(r, GateReason::SnapshotMismatch { .. })));
    }

    #[test]
    fn skipped_file_blocks() {
        let d = run(&ok(result("s1", &[], true, AssuranceLevel::IdeLocal)), &Comparison::default(), "s1", &[]);
        assert!(d.reasons.iter().any(|r| matches!(r, GateReason::UnanalyzedFiles { .. })));
        assert_eq!(d.outcome, GateOutcome::Unknown);
    }

    #[test]
    fn dirty_buffer_is_unknown() {
        // AT-22
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &Comparison::default(), "s1", &["a".into()]);
        assert_eq!(d.outcome, GateOutcome::Unknown);
    }

    /// Phase 0 (Continue CLI): kod değiştirmeyen bir tur, zorunlu provider çalışmadı diye UNKNOWN olmamalı.
    #[test]
    fn no_changes_with_required_provider_passes() {
        let policy = QualityPolicy { required_providers: vec!["p".into()], ..Default::default() };
        let cmp = Comparison::default();
        let d = evaluate(&GateInput {
            session_id: SessionId::from("s"),
            policy: &policy,
            expected_snapshot: snap("s1"),
            current_snapshot: snap("s1"),
            providers: &[],
            comparison: &cmp,
            required_files: &[],
            dirty_buffers: &[],
        });
        assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
        assert!(d.reasons.iter().any(|r| matches!(r, GateReason::NoChanges)));
    }

    #[test]
    fn assurance_below_minimum_is_unknown() {
        // AT-14
        let policy = QualityPolicy { minimum_assurance: AssuranceLevel::ServerAnalysis, ..Default::default() };
        let files = vec!["a".to_string()];
        let providers = ok(result("s1", &["a"], true, AssuranceLevel::IdeConnected));
        let cmp = Comparison::default();
        let d = evaluate(&GateInput {
            session_id: SessionId::from("s"),
            policy: &policy,
            expected_snapshot: snap("s1"),
            current_snapshot: snap("s1"),
            providers: &providers,
            comparison: &cmp,
            required_files: &files,
            dirty_buffers: &[],
        });
        assert_eq!(d.outcome, GateOutcome::Unknown);
    }

    #[test]
    fn blocking_findings_fail() {
        let cmp = Comparison { classified: vec![blocking_finding()], ..Default::default() };
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &cmp, "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Fail);
        assert_eq!(d.blocking_findings.len(), 1);
        assert!(!d.outcome.allows_promotion());
    }

    #[test]
    fn supplementary_checks_alone_are_not_evidence() {
        let files = vec!["a".to_string()];
        let providers = vec![outcome("agent-guard", result("s1", &["a"], true, AssuranceLevel::ServerAnalysis))];
        let eval = |required: Vec<String>| {
            let policy = QualityPolicy { required_providers: required, ..Default::default() };
            evaluate(&GateInput {
                session_id: SessionId::from("s"),
                policy: &policy,
                expected_snapshot: snap("s1"),
                current_snapshot: snap("s1"),
                providers: &providers,
                comparison: &Comparison::default(),
                required_files: &files,
                dirty_buffers: &[],
            })
        };
        for required in [vec![], vec!["agent-guard".to_string()]] {
            let d = eval(required);
            assert_eq!(d.outcome, GateOutcome::Unknown);
            assert!(d.reasons.iter().any(|r| matches!(r, GateReason::RequiredProviderMissing { provider } if provider == "*")));
        }
    }

    fn outcome(id: &str, r: AnalysisResult) -> ProviderOutcome {
        ProviderOutcome { provider_id: id.into(), health: ProviderHealth::Healthy, result: Some(r), error: None }
    }

    fn run_two(providers: &[ProviderOutcome]) -> GateDecision {
        let policy = QualityPolicy { required_providers: vec!["p".into(), "q".into()], ..Default::default() };
        let files = vec!["a".to_string()];
        evaluate(&GateInput {
            session_id: SessionId::from("s"),
            policy: &policy,
            expected_snapshot: snap("s1"),
            current_snapshot: snap("s1"),
            providers,
            comparison: &Comparison::default(),
            required_files: &files,
            dirty_buffers: &[],
        })
    }

    /// Bir provider'ın atladığı dosyayı başka bir provider'ın analiz etmesi kanıt eksiğini kapatmaz.
    #[test]
    fn coverage_is_per_provider() {
        let d = run_two(&[
            outcome("p", result("s1", &[], true, AssuranceLevel::IdeLocal)),
            outcome("q", result("s1", &["a"], true, AssuranceLevel::IdeLocal)),
        ]);
        assert_eq!(d.outcome, GateOutcome::Unknown);
        assert!(d.reasons.iter().any(|r| matches!(r, GateReason::UnanalyzedFiles { paths } if paths == &vec!["a".to_string()])));
    }

    /// Provider'ın kapsamı dışında olduğunu bildirdiği dosya eksik sayılmaz.
    #[test]
    fn not_applicable_skip_is_not_missing_evidence() {
        let mut q = result("s1", &[], true, AssuranceLevel::IdeLocal);
        q.skipped_files.push(SkippedFile { path: "a".into(), reason: "binary".into(), not_applicable: true });
        let d = run_two(&[outcome("p", result("s1", &["a"], true, AssuranceLevel::IdeLocal)), outcome("q", q)]);
        assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
    }

    #[test]
    fn fully_waived_findings_give_waived_but_never_hide_evidence_gaps() {
        let mut waived = blocking_finding();
        waived.blocking = false;
        let cmp = Comparison { classified: vec![waived], waived: vec![("fp".into(), "W-1".into())], ..Default::default() };
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &cmp, "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Waived);
        assert!(d.outcome.allows_promotion());
        let d = run(&ok(result("s1", &[], true, AssuranceLevel::IdeLocal)), &cmp, "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Unknown, "waiver kanıt eksikliğini kapatmaz");
    }

    #[test]
    fn report_only_findings_are_recorded_but_do_not_block() {
        let mut f = blocking_finding();
        f.finding.source.rule_id = "agent-guard:suspicious-instruction".into();
        f.finding.source.provider = "agent-guard".into();
        let mut other = blocking_finding();
        other.finding.source.rule_id = "javascript:S1523".into();
        let mut cmp = Comparison { classified: vec![f.clone()], ..Default::default() };
        cmp.apply_report_only(&["agent-guard:suspicious-*".to_string()]);
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &cmp, "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
        assert!(d.reasons.iter().any(
            |r| matches!(r, GateReason::ReportOnly { count: 1, rules } if rules == &vec!["agent-guard:suspicious-instruction".to_string()])
        ));
        // Kapsam dışındaki kural yine engeller; sağlayıcı kimliğiyle de seçilebilir.
        let mut cmp = Comparison { classified: vec![f, other], ..Default::default() };
        cmp.apply_report_only(&["agent-guard".to_string()]);
        let d = run(&ok(result("s1", &["a"], true, AssuranceLevel::IdeLocal)), &cmp, "s1", &[]);
        assert_eq!(d.outcome, GateOutcome::Fail);
        assert_eq!(d.blocking_findings.len(), 1);
    }
}
