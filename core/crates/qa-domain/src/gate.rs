//! Quality Gate kararı (platform §14). Gate bir LLM kararı değildir.

use crate::finding::Finding;
use crate::ids::{DecisionId, SessionId, SnapshotId};
use crate::time::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateOutcome {
    /// Promotion yapılabilir.
    Pass,
    /// Bir veya daha fazla policy ihlali.
    Fail,
    /// Analiz veya kanıt eksik; geçiş yapılamaz (fail-closed).
    Unknown,
    /// Yetkili insan istisna verdi.
    Waived,
}

impl GateOutcome {
    pub fn allows_promotion(self) -> bool {
        matches!(self, GateOutcome::Pass | GateOutcome::Waived)
    }
}

/// Kararın makine tarafından okunabilir gerekçesi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", tag = "code")]
pub enum GateReason {
    ProviderUnhealthy {
        provider: String,
        detail: String,
    },
    RequiredProviderMissing {
        provider: String,
    },
    AnalysisIncomplete {
        provider: String,
    },
    SnapshotMismatch {
        expected: String,
        actual: String,
    },
    AssuranceTooLow {
        provider: String,
        actual: String,
        required: String,
    },
    BaselineUnavailable {
        paths: Vec<String>,
    },
    UnanalyzedFiles {
        paths: Vec<String>,
    },
    BlockingFindings {
        count: usize,
    },
    DirtyBuffers {
        paths: Vec<String>,
    },
    NoChanges,
    /// Engelleyen bulguların tamamı etkin waiver'larla karşılandı.
    Waived {
        count: usize,
        waivers: Vec<String>,
    },
    /// Kademeli zorlama: `reportOnly` kapsamındaki kurallar zorlansaydı bu bulgular engellerdi.
    /// Kararı etkilemez.
    ReportOnly {
        count: usize,
        rules: Vec<String>,
    },
}

impl GateReason {
    /// Bu gerekçe kanıt eksikliğinden mi (UNKNOWN), ihlalden mi (FAIL) kaynaklanıyor?
    pub fn is_evidence_gap(&self) -> bool {
        !matches!(
            self,
            GateReason::BlockingFindings { .. } | GateReason::NoChanges | GateReason::Waived { .. } | GateReason::ReportOnly { .. }
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GateDecision {
    pub id: DecisionId,
    pub session_id: SessionId,
    pub snapshot_id: SnapshotId,
    pub outcome: GateOutcome,
    pub reasons: Vec<GateReason>,
    pub blocking_findings: Vec<Finding>,
    pub evaluated_at: Timestamp,
}
