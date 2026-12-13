//! Analyzer provider sözleşmesinin veri tipleri. Araçtan bağımsızdır: Sonar MVP'nin
//! ilk provider'ıdır; ESLint, Fortify, test, SCA provider'ları aynı tipleri kullanır.

use crate::finding::Finding;
use crate::ids::{AnalysisId, SessionId, SnapshotId};
use crate::time::Timestamp;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Analizin kapsamı/güvence seviyesi (MVP §4.3). Sıralama anlamlıdır.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssuranceLevel {
    IdeLocal,
    IdeConnected,
    ServerAnalysis,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub file_analysis: bool,
    pub project_analysis: bool,
    pub issue_details: bool,
    pub quality_gate: bool,
    pub supported_languages: Vec<String>,
    pub assurance_level: AssuranceLevel,
    /// Analizin diskteki içeriği okuduğu doğrulandı mı (IDE buffer riski, MVP §6.4).
    pub reads_disk_content: crate::capability::Tri,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum ProviderHealth {
    Healthy,
    Degraded { reason: String },
    Unhealthy { reason: String },
}

impl ProviderHealth {
    pub fn is_healthy(&self) -> bool {
        matches!(self, ProviderHealth::Healthy)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    pub snapshot_id: SnapshotId,
    /// Analiz edilen ağacın mutlak kökü (candidate worktree veya ana workspace).
    pub root: String,
    /// Köke göre göreli yollar.
    pub files: Vec<String>,
    /// Değişikliğin karşılaştırıldığı git sürümü (değişen satırları bilmesi gereken provider'lar için,
    /// ör. coverage). Baseline analizinde ve bilinmediğinde `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
    /// Dosya bu provider'ın kapsamı dışında (ör. secrets taraması için ikili dosya).
    /// `true` ise gate dosyayı bu provider için "analiz edilmedi" saymaz; `false`
    /// (varsayılan) bir analiz eksiğidir ve fail-closed değerlendirilir.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_applicable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AnalysisResult {
    pub analysis_id: AnalysisId,
    pub provider_id: String,
    pub assurance_level: AssuranceLevel,
    pub snapshot_id: SnapshotId,
    pub analyzed_files: Vec<String>,
    pub skipped_files: Vec<SkippedFile>,
    pub findings: Vec<Finding>,
    /// Provider analizin eksiksiz tamamlandığını bildirdi mi.
    pub completed: bool,
    pub started_at: Timestamp,
    pub finished_at: Timestamp,
    /// Provider'ın ham yanıtı (teşhis için). Kararlarda kullanılmaz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<serde_json::Value>,
}

/// Dosyaya bağlı olmayan, proje kapsamlı bulguların yolu (ör. derleme ya da test hatası).
/// Bu bulgular baseline'a göre değil, "değişiklik sonrası geçmeli" kuralıyla değerlendirilir.
pub const PROJECT_SCOPE: &str = ".";
