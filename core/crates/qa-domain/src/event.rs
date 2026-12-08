//! Normalize edilmiş lifecycle event zarfı (platform §17.1).
//!
//! Her adapter (Claude Code hook, Copilot hook, LLM Gateway, IDE eklentisi,
//! ileride CI/CD) kendi platform olayını bu zarfa çevirir. Core yalnızca bu
//! zarfı görür.

use crate::ids::{CorrelationId, EventId, OrganizationId, ProjectId, SessionId};
use crate::time::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Bilinen event türleri. Yeni türler `Other` ile geriye dönük uyumlu taşınır.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(from = "String", into = "String")]
pub enum EventType {
    ProjectOpened,
    SessionCreated,
    PromptSubmitted,
    ToolPre,
    ToolPost,
    FileChanged,
    /// Coding agent turu bitirmek üzere (Claude Code / Copilot `Stop`, gateway final cevabı).
    TurnCompleted,
    CandidateSnapshotCreated,
    AnalysisStarted,
    AnalysisCompleted,
    GateBlocked,
    GatePassed,
    FeedbackSent,
    RepairLimitReached,
    CandidatePromoted,
    CandidateReverted,
    SessionInterrupted,
    SessionConflicted,
    UserCancelled,
    PromotionOverridden,
    ManualValidate,
    Other(String),
}

impl EventType {
    pub fn as_str(&self) -> &str {
        match self {
            Self::ProjectOpened => "project.opened",
            Self::SessionCreated => "quality-session.created",
            Self::PromptSubmitted => "coding-agent.prompt-submitted",
            Self::ToolPre => "coding-agent.tool-pre",
            Self::ToolPost => "coding-agent.tool-post",
            Self::FileChanged => "candidate.file-changed",
            Self::TurnCompleted => "coding-agent.turn-completed",
            Self::CandidateSnapshotCreated => "candidate.snapshot.created",
            Self::AnalysisStarted => "analysis.started",
            Self::AnalysisCompleted => "analysis.completed",
            Self::GateBlocked => "quality-gate.blocked",
            Self::GatePassed => "quality-gate.passed",
            Self::FeedbackSent => "coding-agent.feedback-sent",
            Self::RepairLimitReached => "remediation.limit-reached",
            Self::CandidatePromoted => "candidate.promoted",
            Self::CandidateReverted => "candidate.reverted",
            Self::SessionInterrupted => "quality-session.interrupted",
            Self::SessionConflicted => "quality-session.conflicted",
            Self::UserCancelled => "quality-session.cancelled",
            Self::PromotionOverridden => "candidate.promotion-overridden",
            Self::ManualValidate => "manual.validate",
            Self::Other(s) => s,
        }
    }
}

impl From<String> for EventType {
    fn from(s: String) -> Self {
        match s.as_str() {
            "project.opened" => Self::ProjectOpened,
            "quality-session.created" => Self::SessionCreated,
            "coding-agent.prompt-submitted" => Self::PromptSubmitted,
            "coding-agent.tool-pre" => Self::ToolPre,
            "coding-agent.tool-post" => Self::ToolPost,
            "candidate.file-changed" => Self::FileChanged,
            "coding-agent.turn-completed" => Self::TurnCompleted,
            "candidate.snapshot.created" => Self::CandidateSnapshotCreated,
            "analysis.started" => Self::AnalysisStarted,
            "analysis.completed" => Self::AnalysisCompleted,
            "quality-gate.blocked" => Self::GateBlocked,
            "quality-gate.passed" => Self::GatePassed,
            "coding-agent.feedback-sent" => Self::FeedbackSent,
            "remediation.limit-reached" => Self::RepairLimitReached,
            "candidate.promoted" => Self::CandidatePromoted,
            "candidate.reverted" => Self::CandidateReverted,
            "quality-session.interrupted" => Self::SessionInterrupted,
            "quality-session.conflicted" => Self::SessionConflicted,
            "quality-session.cancelled" => Self::UserCancelled,
            "candidate.promotion-overridden" => Self::PromotionOverridden,
            "manual.validate" => Self::ManualValidate,
            _ => Self::Other(s),
        }
    }
}

impl From<EventType> for String {
    fn from(e: EventType) -> Self {
        e.as_str().to_owned()
    }
}

/// Olayı üreten bileşen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventSource {
    /// `coding-agent-adapter`, `ide-client`, `llm-gateway`, `core`, `ci` ...
    #[serde(rename = "type")]
    pub kind: String,
    /// Adapter kimliği, ör. `claude-code`, `copilot-vscode`, `llm-gateway`.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventEnvelope {
    pub event_id: EventId,
    pub event_type: EventType,
    pub schema_version: String,
    pub occurred_at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organization_id: Option<OrganizationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    pub correlation_id: CorrelationId,
    pub source: EventSource,
    #[serde(default)]
    pub payload: serde_json::Value,
}

impl EventEnvelope {
    pub fn new(event_type: EventType, source: EventSource, payload: serde_json::Value) -> Self {
        Self {
            event_id: EventId::generate(),
            event_type,
            schema_version: crate::SCHEMA_VERSION.to_owned(),
            occurred_at: Timestamp::now(),
            organization_id: None,
            project_id: None,
            session_id: None,
            correlation_id: CorrelationId::generate(),
            source,
            payload,
        }
    }

    pub fn with_session(mut self, id: SessionId) -> Self {
        self.session_id = Some(id);
        self
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn event_type_round_trips_and_keeps_unknown() {
        for t in [EventType::TurnCompleted, EventType::Other("x.y".into())] {
            let s = serde_json::to_string(&t).unwrap();
            let back: EventType = serde_json::from_str(&s).unwrap();
            assert_eq!(back, t);
        }
        let unknown: EventType = serde_json::from_str("\"future.event\"").unwrap();
        assert_eq!(unknown, EventType::Other("future.event".into()));
    }

    #[test]
    fn envelope_uses_platform_field_names() {
        let e = EventEnvelope::new(
            EventType::TurnCompleted,
            EventSource { kind: "coding-agent-adapter".into(), id: "claude-code".into(), version: None },
            serde_json::json!({}),
        );
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["eventType"], "coding-agent.turn-completed");
        assert_eq!(v["source"]["type"], "coding-agent-adapter");
        assert_eq!(v["schemaVersion"], "1.0");
    }
}
