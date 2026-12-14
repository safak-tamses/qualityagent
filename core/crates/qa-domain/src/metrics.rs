//! Ürün ölçütleri (platform §20 "Başarı ölçütleri"): audit kayıtlarından türetilir.
//!
//! Hesaplama saf bir fonksiyondur (`Metrics::compute`): aynı kayıtlar aynı sonucu verir.
//! Ham kod ya da bulgu mesajı içermez; yalnızca sayılar, kural kimlikleri ve adapter adları.

use crate::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    /// Dahil edilen ilk karar zamanı (RFC 3339); `None` = bütün kayıtlar.
    pub since: Option<String>,
    pub sessions: u64,
    /// Değişikliği ana çalışma alanına aktarılan oturumlar.
    pub promoted_sessions: u64,
    /// Doğrulanan agent turları (gate kararı sayısı).
    pub verified_turns: u64,
    pub outcomes: OutcomeCounts,
    /// Yakalama oranı: FAIL kararlarının bütün kararlara oranı.
    pub catch_rate: f64,
    /// En az bir FAIL alan oturumlar.
    pub sessions_with_fail: u64,
    /// FAIL sonrası insan müdahalesi olmadan PASS/WAIVED'a ulaşan oturumlar.
    pub auto_fixed_sessions: u64,
    /// Otomatik düzeltme oranı: `auto_fixed_sessions / sessions_with_fail`.
    pub auto_fix_rate: f64,
    /// Otomatik düzeltilen oturumlarda PASS'e kadar geçen ortalama FAIL turu.
    pub avg_repair_rounds: f64,
    /// İlk turda temiz sonuç oranı: ilk kararı PASS olan oturumlar / karar alan oturumlar.
    #[serde(default)]
    pub first_turn_clean_rate: f64,
    /// Prompt'tan temiz koda süre: oturum açılışından ilk PASS/WAIVED kararına (saniye, medyan).
    #[serde(default)]
    pub prompt_to_clean_p50_secs: u64,
    #[serde(default)]
    pub prompt_to_clean_avg_secs: u64,
    /// Waiver oranı: WAIVED kararlar / bütün kararlar (geliştirici istisnası).
    #[serde(default)]
    pub waiver_rate: f64,
    /// Strict mod kapsamı: Strict yürütülen oturumlar / bütün oturumlar.
    #[serde(default)]
    pub strict_coverage: f64,
    /// Kademeli zorlama: `reportOnly` kuralları zorlansaydı engellenecek, ama geçen turlar.
    #[serde(default)]
    pub report_only_turns: u64,
    /// `reportOnly` kapsamında raporlanan bulgular, kural başına.
    #[serde(default)]
    pub report_only_rules: BTreeMap<String, u64>,
    /// En sık engelleyen kurallar (azalan).
    pub top_rules: Vec<RuleCount>,
    /// Engelleyen bulguların kategorilere dağılımı.
    pub categories: BTreeMap<String, u64>,
    /// UNKNOWN kararlarının nedenleri.
    pub unknown_reasons: BTreeMap<String, u64>,
    /// Adapter (agent) başına karar sayıları.
    pub by_adapter: BTreeMap<String, OutcomeCounts>,
    /// Doğrulayıcı başına analiz süreleri.
    pub providers: BTreeMap<String, ProviderLatency>,
    /// LLM Gateway'den geçen turların token kullanımı (hook tabanlı agent'lar bildirmez).
    #[serde(default)]
    pub tokens: TokenMetrics,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TokenMetrics {
    /// Kullanım bilgisi taşıyan agent turları.
    pub turns: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// QualityAgent geri bildiriminden sonraki (onarım) çağrıların token'ları.
    pub repair_tokens: u64,
    /// Onarım payı: onarım token'ı / toplam token.
    pub repair_share: f64,
    /// Adapter başına toplam token.
    pub by_adapter: BTreeMap<String, u64>,
    /// Model başına toplam token.
    pub by_model: BTreeMap<String, u64>,
}

impl TokenMetrics {
    pub fn total(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// `TurnCompleted` olaylarının `usage` alanları: (adapter, payload).
    pub fn from_turns<'a>(turns: impl IntoIterator<Item = (&'a str, &'a serde_json::Value)>) -> Self {
        let mut t = TokenMetrics::default();
        for (adapter, p) in turns {
            let u = &p["usage"];
            if !u.is_object() {
                continue;
            }
            let n = |k: &str| u[k].as_u64().unwrap_or(0);
            let total = n("promptTokens") + n("completionTokens");
            t.turns += 1;
            t.prompt_tokens += n("promptTokens");
            t.completion_tokens += n("completionTokens");
            t.repair_tokens += n("repairPromptTokens") + n("repairCompletionTokens");
            *t.by_adapter.entry(adapter.to_owned()).or_default() += total;
            if let Some(m) = u["model"].as_str() {
                *t.by_model.entry(m.to_owned()).or_default() += total;
            }
        }
        t.repair_share = ratio(t.repair_tokens, t.total());
        t
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OutcomeCounts {
    pub pass: u64,
    pub fail: u64,
    pub unknown: u64,
    pub waived: u64,
}

impl OutcomeCounts {
    fn add(&mut self, o: GateOutcome) {
        match o {
            GateOutcome::Pass => self.pass += 1,
            GateOutcome::Fail => self.fail += 1,
            GateOutcome::Unknown => self.unknown += 1,
            GateOutcome::Waived => self.waived += 1,
        }
    }

    pub fn total(&self) -> u64 {
        self.pass + self.fail + self.unknown + self.waived
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuleCount {
    pub provider: String,
    pub rule: String,
    pub count: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLatency {
    pub analyses: u64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub max_ms: u64,
}

const TOP_RULES: usize = 10;

fn reason_key(r: &GateReason) -> &'static str {
    match r {
        GateReason::ProviderUnhealthy { .. } => "provider-unhealthy",
        GateReason::RequiredProviderMissing { .. } => "required-provider-missing",
        GateReason::AnalysisIncomplete { .. } => "analysis-incomplete",
        GateReason::SnapshotMismatch { .. } => "snapshot-mismatch",
        GateReason::AssuranceTooLow { .. } => "assurance-too-low",
        GateReason::BaselineUnavailable { .. } => "baseline-unavailable",
        GateReason::UnanalyzedFiles { .. } => "unanalyzed-files",
        GateReason::BlockingFindings { .. } => "blocking-findings",
        GateReason::DirtyBuffers { .. } => "dirty-buffers",
        GateReason::NoChanges => "no-changes",
        GateReason::Waived { .. } => "waived",
        GateReason::ReportOnly { .. } => "report-only",
    }
}

fn percentile(sorted: &[u64], p: f64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    // En yakın sıra yöntemi: deterministik, enterpolasyonsuz.
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn ratio(a: u64, b: u64) -> f64 {
    if b == 0 { 0.0 } else { ((a as f64 / b as f64) * 1000.0).round() / 1000.0 }
}

impl Metrics {
    /// `decisions` zamana göre sıralı olmak zorunda değildir; oturum içinde sıralanır.
    pub fn compute(since: Option<String>, sessions: &[QualitySession], decisions: &[GateDecision], analyses: &[AnalysisResult]) -> Self {
        let mut m = Metrics { since, sessions: sessions.len() as u64, ..Default::default() };
        m.promoted_sessions = sessions.iter().filter(|s| s.state == SessionState::Promoted).count() as u64;
        let adapter: BTreeMap<&str, &str> = sessions.iter().map(|s| (s.id.as_str(), s.agent.adapter.as_str())).collect();

        let mut by_session: BTreeMap<&str, Vec<&GateDecision>> = BTreeMap::new();
        let mut rules: BTreeMap<(String, String), u64> = BTreeMap::new();
        for d in decisions {
            m.verified_turns += 1;
            m.outcomes.add(d.outcome);
            m.by_adapter.entry(adapter.get(d.session_id.as_str()).copied().unwrap_or("unknown").to_owned()).or_default().add(d.outcome);
            by_session.entry(d.session_id.as_str()).or_default().push(d);
            if d.outcome == GateOutcome::Fail {
                for f in &d.blocking_findings {
                    *rules.entry((f.source.provider.clone(), f.source.rule_id.clone())).or_default() += 1;
                    let cat = serde_json::to_value(&f.category).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
                    *m.categories.entry(cat).or_default() += 1;
                }
            }
            for r in &d.reasons {
                if let GateReason::ReportOnly { rules, .. } = r {
                    if d.outcome.allows_promotion() {
                        m.report_only_turns += 1;
                    }
                    for rule in rules {
                        *m.report_only_rules.entry(rule.clone()).or_default() += 1;
                    }
                }
            }
            if d.outcome == GateOutcome::Unknown {
                for r in &d.reasons {
                    *m.unknown_reasons.entry(reason_key(r).to_owned()).or_default() += 1;
                }
            }
        }
        m.catch_rate = ratio(m.outcomes.fail, m.verified_turns);

        let mut rounds = 0u64;
        for ds in by_session.values_mut() {
            ds.sort_by(|a, b| a.evaluated_at.0.cmp(&b.evaluated_at.0));
            let Some(first_fail) = ds.iter().position(|d| d.outcome == GateOutcome::Fail) else { continue };
            m.sessions_with_fail += 1;
            if let Some(pass) = ds[first_fail..].iter().position(|d| d.outcome.allows_promotion()) {
                m.auto_fixed_sessions += 1;
                rounds += ds[first_fail..first_fail + pass].iter().filter(|d| d.outcome == GateOutcome::Fail).count() as u64;
            }
        }
        m.auto_fix_rate = ratio(m.auto_fixed_sessions, m.sessions_with_fail);
        m.avg_repair_rounds = ratio(rounds, m.auto_fixed_sessions);

        let first_clean = by_session.values().filter(|ds| ds.first().is_some_and(|d| d.outcome == GateOutcome::Pass)).count() as u64;
        m.first_turn_clean_rate = ratio(first_clean, by_session.len() as u64);
        m.waiver_rate = ratio(m.outcomes.waived, m.verified_turns);
        m.strict_coverage = ratio(sessions.iter().filter(|s| s.enforcement == EnforcementMode::Strict).count() as u64, m.sessions);
        let created: BTreeMap<&str, &Timestamp> = sessions.iter().map(|s| (s.id.as_str(), &s.created_at)).collect();
        let mut to_clean: Vec<u64> = by_session
            .iter()
            .filter_map(|(id, ds)| {
                let start = created.get(id)?.parse()?;
                let clean = ds.iter().find(|d| d.outcome.allows_promotion())?.evaluated_at.parse()?;
                Some((clean - start).whole_seconds().max(0) as u64)
            })
            .collect();
        to_clean.sort_unstable();
        m.prompt_to_clean_p50_secs = percentile(&to_clean, 50.0);
        m.prompt_to_clean_avg_secs = if to_clean.is_empty() { 0 } else { to_clean.iter().sum::<u64>() / to_clean.len() as u64 };

        let mut top: Vec<RuleCount> = rules.into_iter().map(|((provider, rule), count)| RuleCount { provider, rule, count }).collect();
        top.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.rule.cmp(&b.rule)));
        top.truncate(TOP_RULES);
        m.top_rules = top;

        let mut lat: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for a in analyses {
            if let (Some(s), Some(f)) = (a.started_at.parse(), a.finished_at.parse()) {
                lat.entry(a.provider_id.as_str()).or_default().push((f - s).whole_milliseconds().max(0) as u64);
            }
        }
        for (p, mut v) in lat {
            v.sort_unstable();
            m.providers.insert(
                p.to_owned(),
                ProviderLatency {
                    analyses: v.len() as u64,
                    p50_ms: percentile(&v, 50.0),
                    p95_ms: percentile(&v, 95.0),
                    max_ms: v.last().copied().unwrap_or(0),
                },
            );
        }
        m
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn decision(session: &str, at: &str, outcome: GateOutcome, rules: &[&str], reasons: Vec<GateReason>) -> GateDecision {
        GateDecision {
            id: DecisionId(format!("{session}-{at}")),
            session_id: SessionId(session.into()),
            snapshot_id: SnapshotId("s".into()),
            outcome,
            reasons,
            blocking_findings: rules
                .iter()
                .map(|r| Finding {
                    id: String::new(),
                    source: FindingSource { provider: "sast".into(), tool: "semgrep".into(), engine_version: None, rule_id: (*r).into() },
                    category: FindingCategory::Vulnerability,
                    severity: Severity::Critical,
                    confidence: Confidence::High,
                    status: FindingStatus::Open,
                    is_new: true,
                    baseline_match: BaselineMatch::None,
                    location: Location { path: "a.js".into(), start_line: Some(1), end_line: Some(1) },
                    message: "m".into(),
                    snapshot_id: None,
                    provider_issue_id: None,
                    remediation: RemediationHint { allowed: true, scope: "x".into(), guidance: None },
                    raw: None,
                })
                .collect(),
            evaluated_at: Timestamp(format!("2026-12-01T10:00:{at}Z")),
        }
    }

    #[test]
    fn rates_rounds_rules_and_latency() {
        use GateOutcome::*;
        let ds = vec![
            // s1: FAIL, FAIL, PASS → otomatik düzeltildi, 2 tur
            decision("s1", "03", Pass, &[], vec![]),
            decision("s1", "01", Fail, &["sql"], vec![]),
            decision("s1", "02", Fail, &["sql", "md5"], vec![]),
            // s2: PASS
            decision("s2", "01", Pass, &[], vec![]),
            // s3: FAIL, UNKNOWN → düzeltilmedi
            decision("s3", "01", Fail, &["sql"], vec![]),
            decision("s3", "02", Unknown, &[], vec![GateReason::RequiredProviderMissing { provider: "sast".into() }]),
        ];
        let analyses: Vec<AnalysisResult> = [100u64, 200, 300, 400]
            .iter()
            .map(|ms| AnalysisResult {
                analysis_id: AnalysisId::generate(),
                provider_id: "sast".into(),
                assurance_level: AssuranceLevel::ServerAnalysis,
                snapshot_id: SnapshotId("s".into()),
                analyzed_files: vec![],
                skipped_files: vec![],
                findings: vec![],
                completed: true,
                started_at: Timestamp("2026-12-01T10:00:00Z".into()),
                finished_at: Timestamp(format!("2026-12-01T10:00:00.{ms:03}Z")),
                raw: None,
            })
            .collect();
        let session = |id: &str, enforcement: EnforcementMode| {
            let mut s: QualitySession = serde_json::from_value(serde_json::json!({
                "id": id, "repoRoot": "/r", "candidateRoot": "/r", "agent": {"adapter": "claude-code"},
                "isolation": "snapshot-revert", "enforcement": "advisory", "baseCommit": "b", "minimumAssurance": "IDE_LOCAL",
                "maxRepairLoops": 5, "repairCount": 0, "state": "PROMOTED",
                "createdAt": "2026-12-01T09:59:00Z", "updatedAt": "2026-12-01T10:00:00Z"
            }))
            .unwrap();
            s.enforcement = enforcement;
            s
        };
        let sessions = vec![
            session("s1", EnforcementMode::Strict),
            session("s2", EnforcementMode::Assisted),
            session("s3", EnforcementMode::Assisted),
        ];
        let m = Metrics::compute(None, &sessions, &ds, &analyses);
        assert_eq!(m.verified_turns, 6);
        assert_eq!(m.outcomes, OutcomeCounts { pass: 2, fail: 3, unknown: 1, waived: 0 });
        assert_eq!(m.catch_rate, 0.5);
        assert_eq!((m.sessions_with_fail, m.auto_fixed_sessions), (2, 1));
        assert_eq!(m.auto_fix_rate, 0.5);
        assert_eq!(m.avg_repair_rounds, 2.0);
        assert_eq!(m.top_rules[0], RuleCount { provider: "sast".into(), rule: "sql".into(), count: 3 });
        assert_eq!(m.categories.get("vulnerability"), Some(&4));
        assert_eq!(m.unknown_reasons.get("required-provider-missing"), Some(&1));
        let l = &m.providers["sast"];
        assert_eq!((l.analyses, l.p50_ms, l.p95_ms, l.max_ms), (4, 200, 400, 400));
        // s2 ilk turda temiz; s1 ve s3 değil.
        assert_eq!(m.first_turn_clean_rate, 0.333);
        // s1: 09:59:00 → 10:00:03 = 63 sn, s2: 61 sn.
        assert_eq!((m.prompt_to_clean_p50_secs, m.prompt_to_clean_avg_secs), (61, 62));
        assert_eq!(m.waiver_rate, 0.0);
        assert_eq!(m.strict_coverage, 0.333);
    }

    #[test]
    fn token_usage_is_summed_from_gateway_turns() {
        let a = serde_json::json!({"usage": {"promptTokens": 900, "completionTokens": 100, "repairPromptTokens": 0, "repairCompletionTokens": 0, "model": "gpt-x"}});
        let b = serde_json::json!({"usage": {"promptTokens": 450, "completionTokens": 50, "repairPromptTokens": 450, "repairCompletionTokens": 50, "model": "gpt-x"}});
        let hook = serde_json::json!({"finalSignal": "stop"});
        let t = TokenMetrics::from_turns([("llm-gateway", &a), ("llm-gateway", &b), ("claude-code", &hook)]);
        assert_eq!((t.turns, t.total(), t.repair_tokens), (2, 1500, 500));
        assert_eq!(t.repair_share, 0.333);
        assert_eq!(t.by_model["gpt-x"], 1500);
        assert!(!t.by_adapter.contains_key("claude-code"));
    }
}
