//! Capability-based integration contract (platform §8.7) ve enforcement modları (§9).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Üç durumlu yetenek değeri. `Unknown` Strict için yeterli sayılmaz.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Tri {
    True,
    False,
    Unknown,
}

impl Tri {
    pub fn is_true(self) -> bool {
        matches!(self, Tri::True)
    }
}

impl From<bool> for Tri {
    fn from(b: bool) -> Self {
        if b { Tri::True } else { Tri::False }
    }
}

/// Coding agent adapter yetenekleri. Alan adları platform §8.7 ile birebir aynıdır.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdapterCapabilities {
    pub session_events: Tri,
    pub prompt_events: Tri,
    pub pre_tool_interception: Tri,
    pub post_tool_events: Tri,
    /// Turun bitişini engelleyip agent'ı devam ettirebilme.
    pub stop_interception: Tri,
    /// Değişikliklerin izole candidate workspace'e yönlendirilmesi (gerçek izolasyon).
    pub candidate_workspace_routing: Tri,
    /// Bulguların aynı oturuma geri verilebilmesi.
    pub same_session_feedback: Tri,
    pub tool_permission_control: Tri,
    pub reliable_cancellation: Tri,
}

impl AdapterCapabilities {
    pub fn unknown() -> Self {
        Self {
            session_events: Tri::Unknown,
            prompt_events: Tri::Unknown,
            pre_tool_interception: Tri::Unknown,
            post_tool_events: Tri::Unknown,
            stop_interception: Tri::Unknown,
            candidate_workspace_routing: Tri::Unknown,
            same_session_feedback: Tri::Unknown,
            tool_permission_control: Tri::Unknown,
            reliable_cancellation: Tri::Unknown,
        }
    }

    pub fn as_map(&self) -> BTreeMap<&'static str, Tri> {
        BTreeMap::from([
            ("sessionEvents", self.session_events),
            ("promptEvents", self.prompt_events),
            ("preToolInterception", self.pre_tool_interception),
            ("postToolEvents", self.post_tool_events),
            ("stopInterception", self.stop_interception),
            ("candidateWorkspaceRouting", self.candidate_workspace_routing),
            ("sameSessionFeedback", self.same_session_feedback),
            ("toolPermissionControl", self.tool_permission_control),
            ("reliableCancellation", self.reliable_cancellation),
        ])
    }
}

/// Bir adapter'ın kendini tanıttığı rapor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdapterDescriptor {
    pub adapter: String,
    /// `vscode`, `cli`, `intellij`, `any` ...
    pub surface: String,
    pub capabilities: AdapterCapabilities,
}

/// Platform §9: sistemin gerçekte ne kadar kontrol uyguladığı. Sıralama anlamlıdır.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EnforcementMode {
    Advisory,
    Assisted,
    Strict,
}
