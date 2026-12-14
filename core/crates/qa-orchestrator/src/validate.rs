//! Doğrulama hattı (MVP §8.2):
//!
//! change set (git) → snapshot (önce) → provider analizi → snapshot (sonra)
//! → lazy baseline → karşılaştırma → gate → loop kararı → promote / feedback / block.

use crate::events::{KV_DIRTY, KV_USER_EDITED};
use crate::{CANDIDATE_PATCH, Orchestrator, Result};
use qa_domain::*;
use qa_findings::{FileBaseline, compare};
use qa_gate::{GateInput, ProviderOutcome, evaluate};
use qa_ipc::{Directive, EventResponse};
use qa_policy::QualityPolicy;
use qa_provider::{AnalyzerProvider, ProviderError};
use qa_remediation::{LoopDecision, LoopHistory, build_task, decide, render_for_agent, render_wait_message};
use qa_session::SessionMachine;
use qa_workspace::{Git, changed_files, hash_bytes, snapshot_of};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const KV_HISTORY: &str = "loopHistory";
const KV_WAITS: &str = "waitRounds";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Agent turu bitirmek üzere (Stop / gateway final cevabı).
    TurnCompleted,
    /// Kullanıcı veya IDE elle doğrulama istedi; döngü ilerlemez.
    Manual,
}

struct ProviderRun {
    outcomes: Vec<ProviderOutcome>,
    timed_out: bool,
}

impl Orchestrator {
    pub async fn validate(&self, id: &SessionId, trigger: Trigger) -> Result<EventResponse> {
        let lock = self.session_lock(id);
        let _guard = lock.lock().await;
        let mut s = self.get(id)?;

        if s.state.is_terminal() && s.state != SessionState::Interrupted {
            let msg = format!("QualityAgent session {} is already {:?}.", s.id, s.state);
            return Ok(EventResponse {
                session_id: Some(s.id.clone()),
                directive: Directive::Allow { message: Some(msg) },
                decision: self.store().latest_decision(id)?,
                task: None,
                state: Some(s.state),
                context: None,
            });
        }
        if s.state == SessionState::Created {
            s.transition(SessionState::Active)?;
        }
        if s.state == SessionState::Passed {
            s.transition(SessionState::Active)?;
        }
        let next = s.next_validation_state();
        s.transition(next)?;
        self.save(&s)?;

        // Konfigürasyon oturum başında sabitlenen kopyadır (agent değiştiremez).
        let cfg = self.session_config(&s)?;
        let policy = self.policy_with(&cfg)?;
        // Global doğrulayıcılar + deponun kendi doğrulayıcıları (build, test, harici araçlar).
        let root = PathBuf::from(&s.candidate_root);
        let registry = self.providers_with(&cfg, Some(&root));
        let base_ref = s.snapshot_ref.clone().unwrap_or_else(|| s.base_commit.clone());

        // 1. Değişenler: gerçek kaynak Git.
        let changes = changed_files(&root, &base_ref)?;
        let excl = policy.exclusion_set()?;
        let required: Vec<String> = changes.analyzable().map(|c| c.path.clone()).filter(|p| !excl.is_match(p)).collect();
        let all_paths: Vec<String> = changes.files.iter().map(|c| c.path.clone()).collect();

        // 2. Snapshot (önce).
        let before = snapshot_of(&root, &all_paths)?;
        self.emit(Some(&s.id), EventType::CandidateSnapshotCreated, serde_json::json!({"snapshotId": before.id, "files": all_paths}));

        // 3. Provider'lar.
        let run = if required.is_empty() {
            ProviderRun { outcomes: vec![], timed_out: false }
        } else {
            self.run_providers(&registry, &s, &policy, &root, &required, &before.id).await
        };

        // 4. Snapshot (sonra): analiz sırasında dosya değiştiyse sonuç geçersiz (AT-12).
        let after = snapshot_of(&root, &all_paths)?;

        // 5. Baseline + karşılaştırma (provider başına).
        let mut content: BTreeMap<String, String> = BTreeMap::new();
        for p in &required {
            if let Ok(c) = std::fs::read_to_string(root.join(p)) {
                content.insert(p.clone(), c);
            }
        }
        let mut comparison = qa_findings::Comparison::default();
        let mut missing: BTreeSet<String> = BTreeSet::new();
        for o in &run.outcomes {
            let (Some(r), Some(provider)) = (&o.result, registry.get(&o.provider_id)) else { continue };
            // Proje düzeyindeki kontroller (build, test) baseline'a göre değerlendirilmez.
            if provider.descriptor().category == crate::PROJECT_CHECK {
                comparison
                    .classified
                    .extend(compare(&r.findings, &content, &qa_findings::empty_baselines(&required), &changes, &policy).classified);
                continue;
            }
            let baselines = self.baselines_for(&s, provider, &changes, &required, &base_ref).await;
            let c = compare(&r.findings, &content, &baselines, &changes, &policy);
            comparison.classified.extend(c.classified);
            missing.extend(c.baseline_missing);
        }
        comparison.baseline_missing = missing.into_iter().collect();
        // Waiver'lar oturumun taban sürümünden okunur: agent'ın yazdığı waiver etkili olmaz.
        comparison.apply_report_only(&policy.report_only);
        comparison.apply_waivers(&crate::waivers_at(Path::new(&s.repo_root), &base_ref, &policy));

        // 6. Gate.
        let dirty: Vec<String> =
            self.store().get_kv::<Vec<String>>(&s.id, KV_DIRTY)?.unwrap_or_default().into_iter().filter(|d| required.contains(d)).collect();
        let decision = evaluate(&GateInput {
            session_id: s.id.clone(),
            policy: &policy,
            expected_snapshot: before.id.clone(),
            current_snapshot: after.id.clone(),
            providers: &run.outcomes,
            comparison: &comparison,
            required_files: &required,
            dirty_buffers: &dirty,
        });
        self.store().save_decision(&decision)?;
        let ev = if decision.outcome.allows_promotion() { EventType::GatePassed } else { EventType::GateBlocked };
        self.emit(
            Some(&s.id),
            ev,
            serde_json::json!({"decisionId": decision.id, "outcome": decision.outcome, "reasons": decision.reasons}),
        );
        tracing::info!(session = %s.id, outcome = ?decision.outcome, blocking = decision.blocking_findings.len(), "gate kararı");

        // 7. Karar → eylem.
        // Görev ve mesajlarda analizi yapan tüm provider'lar ve aralarındaki en düşük güvence gösterilir.
        let results: Vec<&AnalysisResult> = run.outcomes.iter().filter_map(|o| o.result.as_ref()).collect();
        let provider_id = if results.is_empty() {
            "none".to_owned()
        } else {
            results.iter().map(|r| r.provider_id.as_str()).collect::<Vec<_>>().join(", ")
        };
        let assurance = results.iter().map(|r| r.assurance_level).min().unwrap_or(AssuranceLevel::IdeLocal);

        let mut task = None;
        let directive = match decision.outcome {
            GateOutcome::Pass | GateOutcome::Waived => {
                self.store().put_kv(&s.id, KV_WAITS, &0u32)?;
                s.transition(SessionState::Passed)?;
                self.save(&s)?;
                if trigger == Trigger::Manual && s.isolation == IsolationStrategy::Worktree {
                    Directive::Allow { message: Some(self.pass_message(&decision, &required, &provider_id, assurance, None)) }
                } else {
                    let promo = self.finalize_pass(&mut s)?;
                    Directive::Allow { message: Some(self.pass_message(&decision, &required, &provider_id, assurance, promo)) }
                }
            }
            GateOutcome::Fail => {
                let blocking: Vec<&qa_findings::Classified> = comparison.blocking().collect();
                let mut hist: LoopHistory = self.store().get_kv(&s.id, KV_HISTORY)?.unwrap_or_default();
                if trigger == Trigger::TurnCompleted {
                    hist.record(blocking.iter().map(|c| c.finding.id.clone()).collect());
                    self.store().put_kv(&s.id, KV_HISTORY, &hist)?;
                }
                let loop_decision = if s.enforcement == EnforcementMode::Advisory || trigger == Trigger::Manual {
                    None
                } else {
                    Some(decide(s.repair_count, s.max_repair_loops, &hist, policy.no_progress_threshold))
                };
                match loop_decision {
                    Some(LoopDecision::Repair { iteration }) => {
                        let t = build_task(&s, iteration, &provider_id, assurance, &blocking);
                        let reason = render_for_agent(&t, blocking.len());
                        s.begin_repair()?;
                        s.transition(SessionState::Active)?;
                        self.save(&s)?;
                        self.emit(
                            Some(&s.id),
                            EventType::FeedbackSent,
                            serde_json::json!({"iteration": iteration, "findings": t.findings.len()}),
                        );
                        task = Some(t);
                        Directive::Continue { reason }
                    }
                    Some(LoopDecision::LimitReached) | Some(LoopDecision::NoProgress) => {
                        let why = if matches!(loop_decision, Some(LoopDecision::NoProgress)) { "no-progress" } else { "limit" };
                        self.emit(
                            Some(&s.id),
                            EventType::RepairLimitReached,
                            serde_json::json!({"cause": why, "repairCount": s.repair_count}),
                        );
                        let msg = self.block_session(&mut s, &decision, &format!("repair loop stopped ({why})"))?;
                        Directive::Allow { message: Some(msg) }
                    }
                    None => {
                        // Advisory veya elle doğrulama: bulgular rapor edilir, agent zorlanmaz.
                        let t = build_task(&s, s.repair_count, &provider_id, assurance, &blocking);
                        let msg = render_for_agent(&t, blocking.len());
                        task = Some(t);
                        if trigger == Trigger::Manual {
                            s.transition(SessionState::Active)?;
                            self.save(&s)?;
                            Directive::Allow { message: Some(msg) }
                        } else {
                            let m = self.block_session(&mut s, &decision, "advisory mode: findings reported, no automatic repair")?;
                            Directive::Allow { message: Some(format!("{m}\n{msg}")) }
                        }
                    }
                }
            }
            GateOutcome::Unknown => {
                let waits: u32 = self.store().get_kv(&s.id, KV_WAITS)?.unwrap_or(0);
                if run.timed_out
                    && trigger == Trigger::TurnCompleted
                    && waits < self.max_wait_rounds
                    && s.enforcement != EnforcementMode::Advisory
                {
                    // Analiz hook süresini aştı: loop sayacı artmaz (MVP §9.1.1, AT-23).
                    self.store().put_kv(&s.id, KV_WAITS, &(waits + 1))?;
                    s.transition(SessionState::Active)?;
                    self.save(&s)?;
                    Directive::Continue { reason: render_wait_message() }
                } else if trigger == Trigger::Manual {
                    s.transition(SessionState::Active)?;
                    self.save(&s)?;
                    Directive::Allow { message: Some(format!("QualityAgent could not verify the change: {}", reasons_text(&decision))) }
                } else {
                    let msg = self.block_session(&mut s, &decision, "evidence missing (fail-closed)")?;
                    Directive::Allow { message: Some(msg) }
                }
            }
        };

        Ok(EventResponse { session_id: Some(s.id.clone()), directive, decision: Some(decision), task, state: Some(s.state), context: None })
    }

    async fn run_providers(
        &self,
        registry: &qa_provider::ProviderRegistry,
        s: &QualitySession,
        policy: &QualityPolicy,
        root: &Path,
        files: &[String],
        snap: &SnapshotId,
    ) -> ProviderRun {
        let mut outcomes = vec![];
        let mut timed_out = false;
        let req = AnalysisRequest {
            session_id: Some(s.id.clone()),
            snapshot_id: snap.clone(),
            root: root.to_string_lossy().into(),
            files: files.to_vec(),
            base_ref: Some(s.snapshot_ref.clone().unwrap_or_else(|| s.base_commit.clone())),
        };
        // Zorunlu provider'lar paralel çalışır: toplam süre en yavaş provider'ınkine eşittir.
        // Sonuçlar policy'deki sırayla toplanır, böylece karar ve audit deterministik kalır.
        let runs = policy.required_providers.iter().filter_map(|pid| registry.get(pid).map(|p| (pid.clone(), p))).map(|(pid, p)| {
            let req = &req;
            async move {
                self.emit(Some(&s.id), EventType::AnalysisStarted, serde_json::json!({"provider": pid, "files": files.len()}));
                let health = p.health().await;
                if !health.is_healthy() {
                    return (ProviderOutcome { provider_id: pid, health, result: None, error: Some("unhealthy".into()) }, false);
                }
                let mut timed_out = false;
                let res = tokio::time::timeout(self.analysis_timeout, p.analyze(req)).await;
                let (result, error) = match res {
                    Ok(Ok(r)) => {
                        let _ = self.store().save_analysis(Some(&s.id), &r);
                        (Some(r), None)
                    }
                    Ok(Err(e)) => {
                        timed_out = matches!(e, ProviderError::Timeout(_));
                        (None, Some(e.to_string()))
                    }
                    Err(_) => {
                        timed_out = true;
                        (None, Some(format!("timeout after {}s", self.analysis_timeout.as_secs())))
                    }
                };
                self.emit(
                    Some(&s.id),
                    EventType::AnalysisCompleted,
                    serde_json::json!({"provider": pid, "ok": result.is_some(), "error": error, "findings": result.as_ref().map(|r| r.findings.len())}),
                );
                (ProviderOutcome { provider_id: pid, health, result, error }, timed_out)
            }
        });
        for (outcome, t) in futures_util::future::join_all(runs).await {
            timed_out |= t;
            outcomes.push(outcome);
        }
        ProviderRun { outcomes, timed_out }
    }

    /// Lazy, dosya bazlı baseline (MVP §7.3). Başlangıç sürümünün içerik hash'i ile
    /// cache'lenir; cache'te olmayanlar tek bir geçici baseline worktree'de analiz edilir.
    async fn baselines_for(
        &self,
        s: &QualitySession,
        provider: Arc<dyn AnalyzerProvider>,
        changes: &ChangeSet,
        required: &[String],
        base_ref: &str,
    ) -> BTreeMap<String, FileBaseline> {
        let git = Git::new(&s.repo_root);
        let pid = provider.id();
        let mut out: BTreeMap<String, FileBaseline> = BTreeMap::new();
        let mut misses: Vec<(String, String, String)> = vec![]; // (yeni yol, eski yol, cache key)

        for c in changes.analyzable().filter(|c| required.contains(&c.path)) {
            let base_path = c.base_path().to_owned();
            match git.show_file(base_ref, &base_path) {
                Ok(None) => {
                    out.insert(c.path.clone(), FileBaseline { findings: Some(vec![]), content: None });
                }
                Ok(Some(bytes)) => {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    let key = format!("{pid}|{}|{base_path}", hash_bytes(&bytes));
                    match self.store().get_baseline::<Vec<Finding>>(&key) {
                        Ok(Some(f)) => {
                            out.insert(c.path.clone(), FileBaseline { findings: Some(f), content: Some(text) });
                        }
                        _ => {
                            out.insert(c.path.clone(), FileBaseline { findings: None, content: Some(text) });
                            misses.push((c.path.clone(), base_path, key));
                        }
                    }
                }
                Err(_) => {
                    out.insert(c.path.clone(), FileBaseline::default());
                }
            }
        }
        if misses.is_empty() {
            return out;
        }

        let dir = Orchestrator::session_dir(s).join(format!("baseline-{}", AnalysisId::generate()));
        if let Err(e) = qa_workspace::materialize_ref(Path::new(&s.repo_root), &dir, base_ref) {
            tracing::warn!(%e, "baseline worktree açılamadı");
            return out;
        }
        let req = AnalysisRequest {
            session_id: Some(s.id.clone()),
            snapshot_id: SnapshotId(format!("baseline:{base_ref}")),
            root: dir.to_string_lossy().into(),
            files: misses.iter().map(|m| m.1.clone()).collect(),
            base_ref: None,
        };
        match tokio::time::timeout(self.analysis_timeout, provider.analyze(&req)).await {
            Ok(Ok(r)) if r.completed => {
                let analyzed: BTreeSet<&str> = r.analyzed_files.iter().map(String::as_str).collect();
                for (new_path, base_path, key) in &misses {
                    if !analyzed.contains(base_path.as_str()) {
                        continue;
                    }
                    let fs: Vec<Finding> = r.findings.iter().filter(|f| &f.location.path == base_path).cloned().collect();
                    let _ = self.store().put_baseline(key, &fs);
                    if let Some(b) = out.get_mut(new_path) {
                        b.findings = Some(fs);
                    }
                }
            }
            Ok(Ok(_)) => tracing::warn!("baseline analizi tamamlanmadı"),
            Ok(Err(e)) => tracing::warn!(%e, "baseline analizi başarısız"),
            Err(_) => tracing::warn!("baseline analizi zaman aşımı"),
        }
        let _ = qa_workspace::remove_worktree(Path::new(&s.repo_root), &dir, None);
        out
    }

    /// PASS sonrası: Worktree'de session diff'i ana çalışma ağacına aktarılır;
    /// SnapshotRevert'te değişiklikler zaten yerindedir. Çakışmada hedef değişmez.
    fn finalize_pass(&self, s: &mut QualitySession) -> Result<Option<String>> {
        match s.isolation {
            IsolationStrategy::Worktree => {
                match qa_workspace::promote_worktree(Path::new(&s.repo_root), Path::new(&s.candidate_root), &s.base_commit) {
                    Ok(res) => {
                        commit_candidate(s)?;
                        s.transition(SessionState::Promoted)?;
                        self.save(s)?;
                        self.emit(Some(&s.id), EventType::CandidatePromoted, serde_json::to_value(&res)?);
                        Ok(Some(format!("{} file(s) promoted to {}", res.files.len(), s.repo_root)))
                    }
                    Err(qa_workspace::PromotionError::Conflict(e)) => {
                        s.transition(SessionState::Conflicted)?;
                        self.save(s)?;
                        self.emit(Some(&s.id), EventType::SessionConflicted, serde_json::json!({"error": e}));
                        Ok(Some(format!(
                            "verified, but promotion stopped because the main workspace changed in the same files; candidate kept at {}",
                            s.candidate_root
                        )))
                    }
                    Err(e) => Err(e.into()),
                }
            }
            IsolationStrategy::SnapshotRevert => {
                s.transition(SessionState::Promoted)?;
                self.save(s)?;
                drop_snapshot_ref(s);
                self.emit(Some(&s.id), EventType::CandidatePromoted, serde_json::json!({"inPlace": true}));
                Ok(None)
            }
        }
    }

    /// BLOCK: kod kalıcı olmaz. SnapshotRevert'te session diff'i saklanıp geri alınır
    /// (Advisory modda geri alınmaz, yalnızca raporlanır).
    pub(crate) fn block_session(&self, s: &mut QualitySession, decision: &GateDecision, why: &str) -> Result<String> {
        let mut msg = format!("QualityAgent quality gate {:?}: {why}. {}", decision.outcome, reasons_text(decision));
        for f in decision.blocking_findings.iter().take(20) {
            let line = f.location.start_line.map(|l| format!(":{l}")).unwrap_or_default();
            msg.push_str(&format!("\n- {}{} {} ({})", f.location.path, line, f.message, f.source.rule_id));
        }
        let mut final_state = SessionState::Blocked;
        if s.isolation == IsolationStrategy::SnapshotRevert && s.enforcement != EnforcementMode::Advisory {
            if let Some(snap) = s.snapshot_ref.clone() {
                let changes = changed_files(Path::new(&s.candidate_root), &snap)?;
                let user_edited: BTreeSet<String> = self.store().get_kv(&s.id, KV_USER_EDITED)?.unwrap_or_default();
                let exclude: Vec<String> = changes.files.iter().map(|c| c.path.clone()).filter(|p| user_edited.contains(p)).collect();
                let save = Orchestrator::session_dir(s).join(CANDIDATE_PATCH);
                match qa_workspace::revert_session(Path::new(&s.candidate_root), &snap, &changes, &exclude, &save) {
                    Ok(r) => {
                        self.emit(Some(&s.id), EventType::CandidateReverted, serde_json::to_value(&r)?);
                        msg.push_str(&format!(
                            "\nThe unverified changes were reverted; they are saved in {} and can be re-applied after review.",
                            r.patch_path.display()
                        ));
                        if !r.skipped.is_empty() {
                            final_state = SessionState::Conflicted;
                            msg.push_str(&format!("\nNot reverted because you also edited them: {}", r.skipped.join(", ")));
                        }
                    }
                    Err(e) => {
                        final_state = SessionState::Conflicted;
                        msg.push_str(&format!("\nAutomatic revert failed ({e}); nothing was changed."));
                    }
                }
            }
        } else if s.isolation == IsolationStrategy::Worktree {
            msg.push_str(&format!("\nThe candidate stays isolated at {}; the main workspace was not changed.", s.candidate_root));
        }
        s.transition(final_state)?;
        self.save(s)?;
        Ok(msg)
    }

    fn pass_message(&self, d: &GateDecision, files: &[String], provider: &str, a: AssuranceLevel, promo: Option<String>) -> String {
        let label = match a {
            AssuranceLevel::IdeLocal => "Local IDE checks",
            AssuranceLevel::IdeConnected => "Connected IDE checks",
            AssuranceLevel::ServerAnalysis => "Server analysis",
        };
        let waived = d.reasons.iter().find_map(|r| match r {
            GateReason::Waived { count, waivers } => Some((*count, waivers.join(", "))),
            _ => None,
        });
        let mut m = if d.reasons.iter().any(|r| matches!(r, GateReason::NoChanges)) {
            "QualityAgent: no changed files to verify.".to_string()
        } else if let Some((count, ids)) = waived {
            format!(
                "QualityAgent quality gate WAIVED: {label} ({provider}) found no new issues except {count} accepted by approved waiver(s) {ids} in {} file(s).",
                files.len()
            )
        } else {
            format!("QualityAgent quality gate PASSED: {label} ({provider}) found no new issues in {} file(s).", files.len())
        };
        if let Some(p) = promo {
            m.push(' ');
            m.push_str(&p);
        }
        m
    }
}

/// Gate nedenlerinin okunur özeti (agent mesajları, MCP, CLI).
pub fn reasons_text(d: &GateDecision) -> String {
    d.reasons
        .iter()
        .map(|r| match r {
            GateReason::ProviderUnhealthy { provider, detail } => format!("{provider} unavailable ({detail})"),
            GateReason::RequiredProviderMissing { provider } => format!("required analyzer {provider} not available"),
            GateReason::AnalysisIncomplete { provider } => format!("{provider} analysis incomplete"),
            GateReason::SnapshotMismatch { .. } => "files changed during analysis".into(),
            GateReason::AssuranceTooLow { provider, actual, required } => format!("{provider} assurance {actual} < {required}"),
            GateReason::BaselineUnavailable { paths } => format!("baseline unavailable for {}", paths.join(", ")),
            GateReason::UnanalyzedFiles { paths } => format!("not analyzed: {}", paths.join(", ")),
            GateReason::BlockingFindings { count } => format!("{count} blocking issue(s)"),
            GateReason::DirtyBuffers { paths } => format!("unsaved editor buffers: {}", paths.join(", ")),
            GateReason::NoChanges => "no changes".into(),
            GateReason::Waived { count, waivers } => format!("{count} issue(s) accepted by waiver(s) {}", waivers.join(", ")),
            GateReason::ReportOnly { count, rules } => {
                format!("{count} issue(s) reported only (not enforced yet): {}", rules.join(", "))
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// Worktree promotion sonrası candidate branch'ini ilerletir; aynı worktree'deki
/// sonraki oturum yeni bir başlangıç noktasından başlar.
fn commit_candidate(s: &QualitySession) -> Result<()> {
    let g = Git::new(&s.candidate_root);
    g.run(&["add", "-A"])?;
    if g.run(&["diff", "--cached", "--quiet"]).is_err() {
        let msg = format!("qualityagent: verified session {}", s.id);
        g.run(&["-c", "user.name=QualityAgent", "-c", "user.email=qualityagent@localhost", "commit", "-q", "--no-verify", "-m", &msg])?;
    }
    Ok(())
}

pub(crate) fn drop_snapshot_ref(s: &QualitySession) {
    let r = format!("{}{}", qa_workspace::isolation::SNAPSHOT_REF_PREFIX, s.id);
    let _ = Git::new(&s.repo_root).run(&["update-ref", "-d", &r]);
}
