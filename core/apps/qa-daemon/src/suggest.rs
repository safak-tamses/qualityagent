//! `qualityagent policy suggest`: audit kayıtlarından policy önerileri (triage hafızası).
//!
//! Öneriler deterministiktir ve hiçbir şeyi değiştirmez; uygulamak yine insan onaylı waiver ya da
//! policy değişikliğidir (code review). Sinyaller:
//! - kullanılmayan waiver → kaldır (ölü istisna);
//! - süresi yaklaşan ve kullanılan waiver → bulguları düzelt ya da onaylı yenile;
//! - aynı kuralın tekrar tekrar waiver'la geçmesi → kod tabanı kararı gerekiyor;
//! - `reportOnly` döneminde hiç engellemeyecek tur yok → zorlamaya geçilebilir;
//! - agent'ın düzeltemediği kural (oturum PASS'e ulaşmadan bitti) → kurala özel rehber ya da kural incelemesi.

use anyhow::Result;
use qa_domain::{GateDecision, GateReason, QualitySession, SessionState};
use qa_policy::waivers::{Waiver, WaiverStatus};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use time::Date;

#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub kind: &'static str,
    pub subject: String,
    pub evidence: String,
    pub action: String,
}

pub struct Input<'a> {
    pub sessions: &'a [(QualitySession, Vec<GateDecision>)],
    /// (waiver, durum) — durum `qa_policy` kurallarıyla hesaplanmış.
    pub waivers: &'a [(Waiver, WaiverStatus)],
    pub report_only: &'a [String],
    pub today: Date,
    pub days: u32,
}

const RECURRING_WAIVER_SESSIONS: usize = 5;
const EXPIRY_WINDOW_DAYS: i64 = 14;
const UNFIXED_SESSIONS: usize = 2;

pub fn suggest(i: &Input<'_>) -> Vec<Suggestion> {
    let mut out = vec![];
    let decisions: Vec<&GateDecision> = i.sessions.iter().flat_map(|(_, d)| d.iter()).collect();

    // Waiver kullanımı: waiver kimliği → onu kullanan oturumlar.
    let mut used: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for d in &decisions {
        for r in &d.reasons {
            if let GateReason::Waived { waivers, .. } = r {
                for w in waivers {
                    used.entry(w.as_str()).or_default().insert(d.session_id.as_str());
                }
            }
        }
    }
    let mut by_rule: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (w, st) in i.waivers {
        if *st != WaiverStatus::Active {
            continue;
        }
        let n = used.get(w.id.as_str()).map_or(0, BTreeSet::len);
        by_rule.entry(w.rule.as_str()).or_default().push(w.id.as_str());
        if n == 0 && !decisions.is_empty() {
            out.push(Suggestion {
                kind: "waiver-unused",
                subject: w.id.clone(),
                evidence: format!("{} ({} in {}) matched no gate decision in the last {} days", w.id, w.rule, w.path, i.days),
                action: format!("Remove {} from the waiver file; an unused exception only widens what can pass.", w.id),
            });
        }
        let left =
            time::Date::parse(&w.expires, &time::format_description::well_known::Iso8601::DATE).ok().map(|e| (e - i.today).whole_days());
        if n > 0
            && let Some(left) = left.filter(|l| *l <= EXPIRY_WINDOW_DAYS)
        {
            out.push(Suggestion {
                kind: "waiver-expiring",
                subject: w.id.clone(),
                evidence: format!("{} expires in {left} day(s) and was used by {n} session(s)", w.id),
                action: format!(
                    "Fix the {} findings before {} (a security-debt campaign can do it: `qualityagent campaign plan --rule {}`), or renew it with an approver.",
                    w.rule, w.expires, w.rule
                ),
            });
        }
        if n >= RECURRING_WAIVER_SESSIONS {
            out.push(Suggestion {
                kind: "waiver-recurring",
                subject: w.rule.clone(),
                evidence: format!("{} let {n} sessions pass with {}", w.id, w.rule),
                action: format!(
                    "Make a codebase decision for {}: fix it once in a campaign, or, if the rule does not fit this code, put it in `reportOnly` through a reviewed policy change instead of renewing exceptions.",
                    w.rule
                ),
            });
        }
    }
    for (rule, ids) in by_rule.iter().filter(|(_, ids)| ids.len() >= 2) {
        out.push(Suggestion {
            kind: "waiver-recurring",
            subject: (*rule).to_owned(),
            evidence: format!("{} active waivers cover {rule}: {}", ids.len(), ids.join(", ")),
            action: format!(
                "Several separate exceptions for {rule} point to a missing policy decision; consolidate them or fix the findings."
            ),
        });
    }

    // Kademeli zorlama.
    if !i.report_only.is_empty() && i.days >= 14 {
        let mut hits: BTreeMap<&str, usize> = BTreeMap::new();
        let mut turns = 0;
        for d in &decisions {
            for r in &d.reasons {
                if let GateReason::ReportOnly { rules, .. } = r {
                    turns += 1;
                    for x in rules {
                        *hits.entry(x.as_str()).or_default() += 1;
                    }
                }
            }
        }
        if turns == 0 && decisions.len() >= 10 {
            out.push(Suggestion {
                kind: "report-only-ready",
                subject: i.report_only.join(", "),
                evidence: format!(
                    "none of {} verified turns in {} days would have been blocked by the report-only rules",
                    decisions.len(),
                    i.days
                ),
                action: "Remove these entries from `reportOnly` to enforce them.".into(),
            });
        } else {
            for (rule, n) in hits {
                out.push(Suggestion {
                    kind: "report-only-backlog",
                    subject: rule.to_owned(),
                    evidence: format!("{rule} would have blocked {n} turn(s) in the last {} days", i.days),
                    action: format!("Clear the backlog before enforcing: `qualityagent campaign plan --rule {rule}`."),
                });
            }
        }
    }

    // Agent'ın düzeltemediği kurallar: oturum PASS'e ulaşmadan bitti, son kararda bu kural vardı.
    let mut unfixed: BTreeMap<String, usize> = BTreeMap::new();
    for (s, ds) in i.sessions {
        if !matches!(s.state, SessionState::Failed | SessionState::Blocked | SessionState::Interrupted) {
            continue;
        }
        let Some(last) = ds.last() else { continue };
        for r in last.blocking_findings.iter().map(|f| f.source.rule_id.clone()).collect::<BTreeSet<_>>() {
            *unfixed.entry(r).or_default() += 1;
        }
    }
    for (rule, n) in unfixed.into_iter().filter(|(_, n)| *n >= UNFIXED_SESSIONS) {
        out.push(Suggestion {
            kind: "agent-cannot-fix",
            subject: rule.clone(),
            evidence: format!("{n} session(s) ended without a passing verdict while {rule} was still open"),
            action: format!(
                "Agents do not fix {rule} on their own: document the expected fix for it (the guidance the agent receives), or review whether the rule reports real problems here."
            ),
        });
    }
    out
}

pub fn run(home: &Path, path: &Path, days: u32, json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let store = qa_audit::Store::open(&home.join("qualityagent.db"))?;
    let since = crate::metrics::since_days(days);
    let mut by_session: BTreeMap<String, Vec<GateDecision>> = BTreeMap::new();
    for d in store.decisions_since(Some(&since))? {
        by_session.entry(d.session_id.as_str().to_owned()).or_default().push(d);
    }
    let mut sessions = vec![];
    for (id, ds) in by_session {
        if let Some(s) = store.get_session(&qa_domain::SessionId(id))?
            && Path::new(&s.repo_root) == root
        {
            sessions.push((s, ds));
        }
    }
    let (_, mut layers) = crate::policy_cmd::base_layers(home)?;
    layers.push(qa_policy::ProjectConfig::load(&root)?.to_layer());
    let policy = qa_policy::resolve(&layers)?;
    let today = qa_policy::waivers::today();
    let file = match std::fs::read_to_string(root.join(qa_policy::waivers::WAIVERS_FILE)) {
        Ok(s) => qa_policy::waivers::parse(&s).map_err(anyhow::Error::msg)?,
        Err(_) => Default::default(),
    };
    let waivers: Vec<(Waiver, WaiverStatus)> =
        file.waivers.into_iter().map(|w| (w.clone(), w.status(&policy.waiver_rules(), today))).collect();
    let s = suggest(&Input { sessions: &sessions, waivers: &waivers, report_only: &policy.report_only, today, days });
    if json {
        println!("{}", serde_json::to_string_pretty(&s)?);
        return Ok(());
    }
    if s.is_empty() {
        println!("no suggestions from {} session(s) in the last {days} days", sessions.len());
    }
    for x in &s {
        println!("[{}] {}\n  evidence: {}\n  action:   {}", x.kind, x.subject, x.evidence, x.action);
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_domain::*;

    fn session(id: &str, state: SessionState) -> QualitySession {
        let mut s: QualitySession = serde_json::from_value(serde_json::json!({
            "id": id, "workspaceId": "w", "repoRoot": "/r", "baseCommit": "b", "candidateRoot": "/c",
            "isolation": "worktree", "state": "PROMOTED", "enforcement": "strict", "repairCount": 0,
            "minimumAssurance": "IDE_LOCAL", "maxRepairLoops": 3, "preexistingDirty": [],
            "agent": {"adapter": "claude-code"}, "createdAt": "2026-12-01T00:00:00Z", "updatedAt": "2026-12-01T00:00:00Z"
        }))
        .unwrap();
        s.state = state;
        s
    }

    fn decision(session: &str, outcome: GateOutcome, reasons: Vec<GateReason>, rules: &[&str]) -> GateDecision {
        let mut d: GateDecision = serde_json::from_value(serde_json::json!({
            "id": "d", "sessionId": session, "snapshotId": "s", "outcome": "PASS", "reasons": [], "blockingFindings": [],
            "evaluatedAt": "2026-12-01T00:00:00Z"
        }))
        .unwrap();
        d.outcome = outcome;
        d.reasons = reasons;
        d.blocking_findings = rules
            .iter()
            .map(|r| {
                serde_json::from_value(serde_json::json!({
                    "id": "f", "source": {"provider": "p", "tool": "t", "ruleId": r}, "category": "vulnerability", "severity": "critical",
                    "confidence": "high", "status": "open", "isNew": true, "baselineMatch": "none", "location": {"path": "a.js"}, "message": "m",
                    "remediation": {"allowed": true, "scope": "s"}
                }))
                .unwrap()
            })
            .collect();
        d
    }

    fn waiver(id: &str, rule: &str, expires: &str) -> (Waiver, WaiverStatus) {
        (
            Waiver { id: id.into(), rule: rule.into(), path: "**".into(), reason: "r".into(), approved_by: None, expires: expires.into() },
            WaiverStatus::Active,
        )
    }

    #[test]
    fn suggestions_come_from_waiver_use_report_only_and_unfixed_rules() {
        let waived = |s: &str| decision(s, GateOutcome::Waived, vec![GateReason::Waived { count: 1, waivers: vec!["W-1".into()] }], &[]);
        let mut sessions: Vec<(QualitySession, Vec<GateDecision>)> =
            (0..5).map(|n| (session(&format!("qs_{n}"), SessionState::Promoted), vec![waived(&format!("qs_{n}"))])).collect();
        for n in 0..2 {
            let id = format!("qs_f{n}");
            sessions.push((session(&id, SessionState::Failed), vec![decision(&id, GateOutcome::Fail, vec![], &["qa:no-eval"])]));
        }
        let today = Date::from_calendar_date(2026, ::time::Month::December, 14).unwrap();
        let waivers = vec![waiver("W-1", "javascript:S4790", "2026-12-20"), waiver("W-2", "qa:no-todo", "2027-06-01")];
        let s = suggest(&Input { sessions: &sessions, waivers: &waivers, report_only: &[], today, days: 30 });
        let kinds: Vec<(&str, &str)> = s.iter().map(|x| (x.kind, x.subject.as_str())).collect();
        assert_eq!(
            kinds,
            [
                ("waiver-expiring", "W-1"),
                ("waiver-recurring", "javascript:S4790"),
                ("waiver-unused", "W-2"),
                ("agent-cannot-fix", "qa:no-eval")
            ]
        );
        assert!(s[0].evidence.contains("6 day(s)"));

        // Report-only: 10+ tur ve hiç engelleme yok → zorlamaya geçilebilir.
        let clean: Vec<(QualitySession, Vec<GateDecision>)> = (0..10)
            .map(|n| (session(&format!("p{n}"), SessionState::Promoted), vec![decision(&format!("p{n}"), GateOutcome::Pass, vec![], &[])]))
            .collect();
        let s = suggest(&Input { sessions: &clean, waivers: &[], report_only: &["dependency-policy".into()], today, days: 30 });
        assert_eq!(s[0].kind, "report-only-ready");
        let noisy = vec![(
            session("n", SessionState::Promoted),
            vec![decision(
                "n",
                GateOutcome::Pass,
                vec![GateReason::ReportOnly { count: 1, rules: vec!["dependency:too-new".into()] }],
                &[],
            )],
        )];
        let s = suggest(&Input { sessions: &noisy, waivers: &[], report_only: &["dependency-policy".into()], today, days: 30 });
        assert_eq!((s[0].kind, s[0].subject.as_str()), ("report-only-backlog", "dependency:too-new"));
    }
}
