//! Session state machine (platform §4.2).
//!
//! ```text
//! CREATED → ACTIVE → VALIDATING ─┬─ PASS ───────────→ PASSED → PROMOTED
//!                    ↑           ├─ FAIL, n < N ────→ REMEDIATING → ACTIVE (agent düzeltiyor)
//!   REVALIDATING ←───┘           ├─ FAIL, n = N ────→ BLOCKED
//!                                └─ UNKNOWN ────────→ BLOCKED (fail-closed)
//! Her aktif durumdan: CANCELLED, INTERRUPTED, CONFLICTED, FAILED
//! ```
//!
//! Geçişler tek yerde tanımlıdır; geçersiz geçiş hata döner ve audit'e yazılır.

use qa_domain::{QualitySession, SessionState, Timestamp};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TransitionError {
    #[error("geçersiz durum geçişi: {from:?} → {to:?}")]
    Invalid { from: SessionState, to: SessionState },
    #[error("oturum zaten sonlanmış durumda: {0:?}")]
    Terminal(SessionState),
    #[error("düzeltme limiti aşıldı ({count}/{max})")]
    LoopLimit { count: u32, max: u32 },
}

/// İzin verilen geçişler.
pub fn can_transition(from: SessionState, to: SessionState) -> bool {
    use SessionState::*;
    if from == to {
        return matches!(from, Active | Validating | Revalidating);
    }
    // Her aktif durumdan kesinti/iptal/çakışma/hata durumlarına geçilebilir.
    if !from.is_terminal() && matches!(to, Cancelled | Interrupted | Conflicted | Failed) {
        return true;
    }
    matches!(
        (from, to),
        (Created, Active)
            | (Created, Validating)
            | (Active, Validating)
            | (Active, Revalidating)
            | (Validating, Passed)
            | (Validating, Remediating)
            | (Validating, Blocked)
            | (Validating, NeedsApproval)
            | (Validating, Active)
            | (Revalidating, Passed)
            | (Revalidating, Remediating)
            | (Revalidating, Blocked)
            | (Revalidating, NeedsApproval)
            | (Revalidating, Active)
            | (Remediating, Active)
            | (Remediating, Revalidating)
            | (Passed, Promoted)
            | (Passed, Active)
            | (NeedsApproval, Passed)
            | (NeedsApproval, Blocked)
            // Interrupted bir oturum yeniden doğrulanabilir; promotion yine gate'e bağlıdır.
            | (Interrupted, Revalidating)
    )
}

/// Oturum üzerinde doğrulanmış durum değişiklikleri.
pub trait SessionMachine {
    fn transition(&mut self, to: SessionState) -> Result<SessionState, TransitionError>;
    /// Doğrulama sonrası düzeltme turu başlatır; limit kontrolü burada yapılır.
    fn begin_repair(&mut self) -> Result<u32, TransitionError>;
    fn repairs_remaining(&self) -> u32;
    /// Bir sonraki doğrulama ilk mi yoksa yeniden doğrulama mı?
    fn next_validation_state(&self) -> SessionState;
}

impl SessionMachine for QualitySession {
    fn transition(&mut self, to: SessionState) -> Result<SessionState, TransitionError> {
        let from = self.state;
        if from.is_terminal() && !(from == SessionState::Interrupted && to == SessionState::Revalidating) {
            return Err(TransitionError::Terminal(from));
        }
        if !can_transition(from, to) {
            return Err(TransitionError::Invalid { from, to });
        }
        self.state = to;
        self.updated_at = Timestamp::now();
        Ok(from)
    }

    fn begin_repair(&mut self) -> Result<u32, TransitionError> {
        if self.repair_count >= self.max_repair_loops {
            return Err(TransitionError::LoopLimit { count: self.repair_count, max: self.max_repair_loops });
        }
        self.transition(SessionState::Remediating)?;
        self.repair_count += 1;
        Ok(self.repair_count)
    }

    fn repairs_remaining(&self) -> u32 {
        self.max_repair_loops.saturating_sub(self.repair_count)
    }

    fn next_validation_state(&self) -> SessionState {
        if self.repair_count == 0 && self.state != SessionState::Interrupted {
            SessionState::Validating
        } else {
            SessionState::Revalidating
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_domain::*;

    fn session(max: u32) -> QualitySession {
        QualitySession {
            id: SessionId::generate(),
            repo_root: "/r".into(),
            candidate_root: "/r".into(),
            agent: AgentBinding { adapter: "claude-code".into(), external_session_id: None },
            isolation: IsolationStrategy::Worktree,
            enforcement: EnforcementMode::Strict,
            base_commit: "abc".into(),
            snapshot_ref: None,
            preexisting_dirty: vec![],
            prompt_hash: None,
            minimum_assurance: AssuranceLevel::IdeLocal,
            max_repair_loops: max,
            repair_count: 0,
            state: SessionState::Created,
            created_at: Timestamp::now(),
            updated_at: Timestamp::now(),
        }
    }

    #[test]
    fn happy_path_to_promoted() {
        let mut s = session(5);
        s.transition(SessionState::Active).unwrap();
        s.transition(SessionState::Validating).unwrap();
        s.transition(SessionState::Passed).unwrap();
        s.transition(SessionState::Promoted).unwrap();
        assert!(s.transition(SessionState::Active).is_err(), "terminal");
    }

    #[test]
    fn repair_loop_is_bounded() {
        // AT-08: limit 2 → en fazla iki düzeltme.
        let mut s = session(2);
        s.transition(SessionState::Active).unwrap();
        for i in 1..=2 {
            s.transition(s.next_validation_state()).unwrap();
            assert_eq!(s.begin_repair().unwrap(), i);
            s.transition(SessionState::Active).unwrap();
        }
        s.transition(SessionState::Revalidating).unwrap();
        assert!(matches!(s.begin_repair(), Err(TransitionError::LoopLimit { .. })));
        s.transition(SessionState::Blocked).unwrap();
        assert_eq!(s.repairs_remaining(), 0);
    }

    #[test]
    fn cannot_promote_without_pass() {
        let mut s = session(5);
        s.transition(SessionState::Validating).unwrap();
        assert!(s.transition(SessionState::Promoted).is_err());
    }

    #[test]
    fn interrupted_can_only_revalidate() {
        let mut s = session(5);
        s.transition(SessionState::Active).unwrap();
        s.transition(SessionState::Interrupted).unwrap();
        assert!(s.transition(SessionState::Passed).is_err());
        s.transition(SessionState::Revalidating).unwrap();
    }
}
