//! Elle promotion, bilinçli override ve iptal (MVP §10.2–10.3, platform §14.3).

use crate::validate::drop_snapshot_ref;
use crate::{CANDIDATE_PATCH, Orchestrator, OrchestratorError, Result};
use qa_domain::*;
use qa_ipc::{PromoteRequest, PromoteResponse, SessionView};
use qa_session::SessionMachine;
use qa_workspace::{Git, changed_files, snapshot_of};
use std::path::Path;

impl Orchestrator {
    /// - PASS almış (ve elle doğrulama nedeniyle henüz aktarılmamış) worktree
    ///   oturumu: snapshot hash'i yeniden kontrol edilip aktarılır.
    /// - Override: BLOCK olmuş oturumun değişikliği, policy izin veriyorsa ve
    ///   gerekçe verilmişse bilinçli olarak uygulanır; audit'e yazılır.
    pub async fn promote(&self, id: &SessionId, req: &PromoteRequest) -> Result<PromoteResponse> {
        let lock = self.session_lock(id);
        let _g = lock.lock().await;
        let mut s = self.get(id)?;
        let policy = self.policy_for(Path::new(&s.repo_root))?;

        if !req.override_unverified {
            let d = self.store().latest_decision(id)?.ok_or_else(|| OrchestratorError::Forbidden("no gate decision".into()))?;
            if !d.outcome.allows_promotion() || s.state != SessionState::Passed {
                return Err(OrchestratorError::Forbidden(format!("gate outcome {:?}, state {:?}", d.outcome, s.state)));
            }
            // Candidate snapshot hash'i yeniden kontrol edilir (platform §14.3/1).
            let base = s.snapshot_ref.clone().unwrap_or_else(|| s.base_commit.clone());
            let changes = changed_files(Path::new(&s.candidate_root), &base)?;
            let paths: Vec<String> = changes.files.iter().map(|c| c.path.clone()).collect();
            if snapshot_of(Path::new(&s.candidate_root), &paths)?.id != d.snapshot_id {
                return Err(OrchestratorError::Forbidden("candidate changed after verification; validate again".into()));
            }
            let res = qa_workspace::promote_worktree(Path::new(&s.repo_root), Path::new(&s.candidate_root), &s.base_commit)?;
            s.transition(SessionState::Promoted)?;
            self.save(&s)?;
            self.emit(Some(&s.id), EventType::CandidatePromoted, serde_json::to_value(&res)?);
            return Ok(PromoteResponse { state: s.state, files: res.files, patch_hash: Some(res.patch_hash.0), overridden: false });
        }

        if !policy.allow_unverified_override {
            return Err(OrchestratorError::Forbidden("policy does not allow applying unverified changes".into()));
        }
        let justification = req
            .justification
            .clone()
            .filter(|j| !j.trim().is_empty())
            .ok_or_else(|| OrchestratorError::Forbidden("justification required".into()))?;
        if !matches!(s.state, SessionState::Blocked | SessionState::Conflicted) {
            return Err(OrchestratorError::Forbidden(format!("override only for blocked sessions, state {:?}", s.state)));
        }
        let (files, hash) = match s.isolation {
            IsolationStrategy::Worktree => {
                let r = qa_workspace::promote_worktree(Path::new(&s.repo_root), Path::new(&s.candidate_root), &s.base_commit)?;
                (r.files, r.patch_hash.0)
            }
            IsolationStrategy::SnapshotRevert => {
                let patch_path = Orchestrator::session_dir(&s).join(CANDIDATE_PATCH);
                let bytes = std::fs::read(&patch_path)?;
                Git::new(&s.repo_root)
                    .run_with_stdin(&["apply", "--whitespace=nowarn", "-"], &bytes)
                    .map_err(|e| OrchestratorError::Promotion(qa_workspace::PromotionError::Conflict(e.to_string())))?;
                (vec![patch_path.to_string_lossy().into_owned()], qa_workspace::hash_bytes(&bytes).0)
            }
        };
        // Override, durum makinesinin normal yolunun bilinçli istisnasıdır; audit'te ayrı event olarak kalır.
        s.state = SessionState::Promoted;
        s.updated_at = Timestamp::now();
        self.save(&s)?;
        self.emit(
            Some(&s.id),
            EventType::PromotionOverridden,
            serde_json::json!({"justification": justification, "patchHash": hash, "files": files}),
        );
        Ok(PromoteResponse { state: s.state, files, patch_hash: Some(hash), overridden: true })
    }

    /// Kullanıcı iptal etti: candidate promote edilmez (MVP §16/11). SnapshotRevert'te
    /// değişiklikler patch olarak saklanıp geri alınır.
    pub fn cancel(&self, id: &SessionId) -> Result<SessionView> {
        let mut s = self.get(id)?;
        if s.state.is_terminal() {
            return self.view(id);
        }
        if s.isolation == IsolationStrategy::SnapshotRevert
            && let Some(snap) = s.snapshot_ref.clone()
        {
            let changes = changed_files(Path::new(&s.candidate_root), &snap)?;
            let save = Orchestrator::session_dir(&s).join(CANDIDATE_PATCH);
            let r = qa_workspace::revert_session(Path::new(&s.candidate_root), &snap, &changes, &[], &save)?;
            self.emit(Some(&s.id), EventType::CandidateReverted, serde_json::to_value(&r)?);
            drop_snapshot_ref(&s);
        }
        s.transition(SessionState::Cancelled)?;
        self.save(&s)?;
        self.emit(Some(&s.id), EventType::UserCancelled, serde_json::json!({}));
        self.view(id)
    }

    /// Bitmiş bir worktree oturumunun candidate'ını temizler.
    pub fn cleanup(&self, id: &SessionId) -> Result<()> {
        let s = self.get(id)?;
        if !s.state.is_terminal() {
            return Err(OrchestratorError::Forbidden("session still active".into()));
        }
        if s.isolation == IsolationStrategy::Worktree && s.candidate_root != s.repo_root && Path::new(&s.candidate_root).exists() {
            // Aynı worktree'yi kullanan aktif başka oturum varsa dokunma.
            if let Some(other) = self.store().find_by_candidate_root(&s.candidate_root)?
                && other.id != s.id
                && !other.state.is_terminal()
            {
                return Err(OrchestratorError::Forbidden("candidate in use by another session".into()));
            }
            qa_workspace::remove_worktree(Path::new(&s.repo_root), Path::new(&s.candidate_root), Some(s.id.as_str()))?;
        }
        Ok(())
    }
}
