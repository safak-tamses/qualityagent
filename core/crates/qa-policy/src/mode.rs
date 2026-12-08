//! Enforcement mode resolver (platform §8.7, §9, karar 4 ve 9).
//!
//! Core, adapter'ın bildirdiği yeteneklerden ve izolasyon stratejisinden
//! desteklenen en yüksek modu hesaplar. Kullanıcı Strict istese bile şartlar
//! sağlanmıyorsa sessizce kabul edilmez: eksik yetenekler raporlanır.

use qa_domain::{AdapterCapabilities, EnforcementMode, IsolationStrategy, Tri};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ModeResolution {
    pub requested: EnforcementMode,
    pub effective: EnforcementMode,
    /// Strict için eksik kalan şartlar (insan tarafından okunur).
    pub missing_for_strict: Vec<String>,
    /// Assisted için eksik kalan şartlar.
    pub missing_for_assisted: Vec<String>,
}

fn need(missing: &mut Vec<String>, name: &str, v: Tri) {
    if !v.is_true() {
        let state = match v {
            Tri::False => "desteklenmiyor",
            _ => "doğrulanmadı",
        };
        missing.push(format!("{name}: {state}"));
    }
}

/// Desteklenen en yüksek modu hesaplar ve istenen modla sınırlar.
pub fn resolve_mode(requested: EnforcementMode, caps: &AdapterCapabilities, isolation: IsolationStrategy) -> ModeResolution {
    // Assisted: otomatik döngü için oturum, bitişi engelleme ve aynı oturuma feedback gerekir.
    let mut assisted = vec![];
    need(&mut assisted, "sessionEvents", caps.session_events);
    need(&mut assisted, "stopInterception", caps.stop_interception);
    need(&mut assisted, "sameSessionFeedback", caps.same_session_feedback);

    // Strict: Assisted + gerçek candidate izolasyonu (platform karar 4).
    let mut strict = assisted.clone();
    need(&mut strict, "candidateWorkspaceRouting", caps.candidate_workspace_routing);
    if isolation != IsolationStrategy::Worktree {
        strict.push("isolation: worktree değil (ana workspace'e yazılıyor)".into());
    }

    let supported = if strict.is_empty() {
        EnforcementMode::Strict
    } else if assisted.is_empty() {
        EnforcementMode::Assisted
    } else {
        EnforcementMode::Advisory
    };

    ModeResolution { requested, effective: supported.min(requested), missing_for_strict: strict, missing_for_assisted: assisted }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn full() -> AdapterCapabilities {
        AdapterCapabilities {
            session_events: Tri::True,
            prompt_events: Tri::True,
            pre_tool_interception: Tri::True,
            post_tool_events: Tri::True,
            stop_interception: Tri::True,
            candidate_workspace_routing: Tri::True,
            same_session_feedback: Tri::True,
            tool_permission_control: Tri::True,
            reliable_cancellation: Tri::Unknown,
        }
    }

    #[test]
    fn worktree_with_all_caps_is_strict() {
        let r = resolve_mode(EnforcementMode::Strict, &full(), IsolationStrategy::Worktree);
        assert_eq!(r.effective, EnforcementMode::Strict);
        assert!(r.missing_for_strict.is_empty());
    }

    #[test]
    fn snapshot_revert_is_capped_at_assisted() {
        let r = resolve_mode(EnforcementMode::Strict, &full(), IsolationStrategy::SnapshotRevert);
        assert_eq!(r.effective, EnforcementMode::Assisted);
        assert!(!r.missing_for_strict.is_empty());
    }

    #[test]
    fn unknown_stop_interception_falls_to_advisory() {
        let mut c = full();
        c.stop_interception = Tri::Unknown;
        let r = resolve_mode(EnforcementMode::Strict, &c, IsolationStrategy::Worktree);
        assert_eq!(r.effective, EnforcementMode::Advisory);
        assert!(r.missing_for_assisted.iter().any(|m| m.contains("stopInterception")));
    }

    #[test]
    fn requested_mode_caps_effective() {
        let r = resolve_mode(EnforcementMode::Advisory, &full(), IsolationStrategy::Worktree);
        assert_eq!(r.effective, EnforcementMode::Advisory);
    }
}
