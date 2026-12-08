//! Normalize edilmiş bulgu modeli (platform §12.1).
//!
//! Tüm analiz motorları (MVP'de Sonar; ileride Fortify, ESLint, SCA ...) bu
//! modele çevrilir. Orijinal araç verisi `raw` alanında izlenebilir kalır.

use crate::ids::SnapshotId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Bulgunun kaynağı.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FindingSource {
    /// Provider kimliği, ör. `sonar-ide-bridge`.
    pub provider: String,
    /// Aracın adı, ör. `sonarqube`.
    pub tool: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_version: Option<String>,
    /// Aracın kural kimliği, ör. `java:S2259`.
    pub rule_id: String,
}

/// Araçtan bağımsız önem derecesi. Sıralama anlamlıdır (Info < ... < Blocker).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Minor,
    Major,
    Critical,
    Blocker,
}

impl Severity {
    /// Sonar (eski severity + yeni impact severity) ve genel araç değerlerini eşler.
    pub fn parse_lenient(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "info" | "information" | "note" => Some(Self::Info),
            "minor" | "low" => Some(Self::Minor),
            "major" | "medium" | "warning" => Some(Self::Major),
            "critical" | "high" | "error" => Some(Self::Critical),
            "blocker" => Some(Self::Blocker),
            _ => None,
        }
    }
}

/// Bulgu kategorisi. Ana planın agent kataloğu kategorileriyle hizalıdır.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FindingCategory {
    CodeQuality,
    Bug,
    Vulnerability,
    SecurityHotspot,
    Maintainability,
    Reliability,
    Security,
    Test,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FindingStatus {
    Open,
    Resolved,
}

/// Baseline karşılaştırma sonucu (MVP tasarımı §7.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BaselineMatch {
    /// Baseline'da yok: bu oturum getirdi.
    None,
    /// Fingerprint birebir eşleşti.
    Exact,
    /// Satır aynı, bağlam değişmiş.
    Fuzzy,
    /// Baseline üretilemedi; karşılaştırma yapılamadı.
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    /// Repository köküne göre, `/` ayraçlı yol.
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RemediationHint {
    /// AI'nın bu bulguyu düzeltmesine izin var mı? (False positive işaretleme asla.)
    pub allowed: bool,
    pub scope: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<String>,
}

impl Default for RemediationHint {
    fn default() -> Self {
        Self { allowed: true, scope: "finding-location-and-required-dependencies".into(), guidance: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    /// Fingerprint (bkz. `qa-findings`). Normalizer boş bırakabilir; Core doldurur.
    pub id: String,
    pub source: FindingSource,
    pub category: FindingCategory,
    pub severity: Severity,
    pub confidence: Confidence,
    pub status: FindingStatus,
    /// Bu oturumun getirdiği yeni bulgu mu? Karşılaştırmadan önce `false`.
    #[serde(default)]
    pub is_new: bool,
    pub baseline_match: BaselineMatch,
    pub location: Location,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_id: Option<SnapshotId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_issue_id: Option<String>,
    #[serde(default)]
    pub remediation: RemediationHint,
    /// Aracın orijinal çıktısı; izlenebilirlik için saklanır, kararlarda kullanılmaz.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<serde_json::Value>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn severity_ordering_and_lenient_parse() {
        assert!(Severity::Blocker > Severity::Major);
        assert_eq!(Severity::parse_lenient("HIGH"), Some(Severity::Critical));
        assert_eq!(Severity::parse_lenient("MAJOR"), Some(Severity::Major));
        assert_eq!(Severity::parse_lenient("?"), None);
    }
}
