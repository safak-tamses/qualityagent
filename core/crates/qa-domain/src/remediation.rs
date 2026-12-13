//! Remediation task: coding agent'a geri verilen bulgu paketi (MVP §8.3, platform §10.7).

use crate::analysis::AssuranceLevel;
use crate::ids::SessionId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackFinding {
    pub rule_key: String,
    pub severity: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remediation: Option<String>,
    pub introduced_by_current_session: bool,
    /// Aynı konumda aynı sorunu bildiren diğer provider'ların kural kimlikleri
    /// (bulgu korelasyonu, platform §12.2). Agent'a tek görev olarak gider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_reported_as: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RemediationDecision {
    BlockAndRepair,
    WaitForAnalysis,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemediationTask {
    pub quality_session_id: SessionId,
    /// 1 tabanlı: bu kaçıncı düzeltme turu.
    pub iteration: u32,
    pub max_repair_loops: u32,
    pub decision: RemediationDecision,
    pub provider: String,
    pub assurance_level: AssuranceLevel,
    pub findings: Vec<FeedbackFinding>,
    pub constraints: Vec<String>,
}

/// Bütün coding agent'lara verilen değişmez kurallar (MVP §8.4).
pub fn default_constraints() -> Vec<String> {
    [
        "Fix all findings introduced by this session.",
        "Do not suppress, deactivate, or mark findings as false positive (no NOSONAR, no rule exclusions).",
        "Do not modify unrelated files.",
        "Do not weaken tests or quality rules.",
        "Preserve existing behavior and public contracts.",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}
