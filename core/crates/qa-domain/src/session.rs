//! Quality session veri modeli (MVP §13.1, platform §4.2).

use crate::analysis::AssuranceLevel;
use crate::capability::EnforcementMode;
use crate::ids::{ExternalSessionId, SessionId};
use crate::time::Timestamp;
use crate::workspace::IsolationStrategy;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Platform §4.2 durumları + MVP'nin eklediği Interrupted / Conflicted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionState {
    Created,
    Active,
    Validating,
    Remediating,
    Revalidating,
    Passed,
    Promoted,
    Blocked,
    NeedsApproval,
    Failed,
    Cancelled,
    Interrupted,
    Conflicted,
}

impl SessionState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SessionState::Promoted
                | SessionState::Blocked
                | SessionState::Failed
                | SessionState::Cancelled
                | SessionState::Interrupted
                | SessionState::Conflicted
        )
    }
}

/// Coding agent'ın kodu nerede ve nasıl ürettiği.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentBinding {
    /// Adapter kimliği: `claude-code`, `copilot-vscode`, `llm-gateway`, `managed-runtime`.
    pub adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_session_id: Option<ExternalSessionId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QualitySession {
    pub id: SessionId,
    /// Kullanıcının asıl repository kökü (mutlak).
    pub repo_root: String,
    /// Agent'ın yazdığı kök: worktree'de candidate yolu, snapshot-revert'te repo kökü.
    pub candidate_root: String,
    pub agent: AgentBinding,
    pub isolation: IsolationStrategy,
    pub enforcement: EnforcementMode,
    /// Oturum başındaki commit.
    pub base_commit: String,
    /// SnapshotRevert'te başlangıç durumunu tutan ref (stash commit veya HEAD).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_ref: Option<String>,
    /// SnapshotRevert'te oturum başında zaten kirli olan dosyalar (kullanıcıya ait).
    #[serde(default)]
    pub preexisting_dirty: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_hash: Option<String>,
    pub minimum_assurance: AssuranceLevel,
    pub max_repair_loops: u32,
    pub repair_count: u32,
    pub state: SessionState,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
