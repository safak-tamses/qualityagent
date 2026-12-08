//! Agent Manifest (platform §7.1). Her agent Core tarafından yüklenebilir ve
//! denetlenebilir bir manifest yayımlar. MVP'de tek agent `sonar-quality`'dir.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MANIFEST_API_VERSION: &str = "qualityagent.io/v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ManifestMetadata {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ExecutionType {
    DeterministicWrapper,
    Analyzer,
    Reasoning,
    Remediation,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Permissions {
    #[serde(default)]
    pub filesystem: Vec<String>,
    #[serde(default)]
    pub network: Vec<String>,
    #[serde(default)]
    pub secrets: Vec<String>,
    #[serde(default)]
    pub shell: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    pub timeout_seconds: u64,
    #[serde(default)]
    pub max_retries: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ValidationSpec {
    #[serde(default)]
    pub independent_provider_required: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentSpec {
    pub category: String,
    pub execution_type: ExecutionType,
    #[serde(default)]
    pub triggers: Vec<String>,
    #[serde(default)]
    pub inputs: Vec<String>,
    #[serde(default)]
    pub outputs: Vec<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    pub limits: Limits,
    #[serde(default)]
    pub validation: ValidationSpec,
    /// Bu agent'ın kullandığı provider kimlikleri (ör. `sonar-ide-bridge`).
    #[serde(default)]
    pub providers: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AgentManifest {
    pub api_version: String,
    pub kind: String,
    pub metadata: ManifestMetadata,
    pub spec: AgentSpec,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ManifestError {
    #[error("desteklenmeyen apiVersion: {0}")]
    ApiVersion(String),
    #[error("kind 'Agent' olmalı, bulunan: {0}")]
    Kind(String),
    #[error("metadata.id boş olamaz")]
    EmptyId,
    #[error("limits.timeoutSeconds sıfırdan büyük olmalı")]
    ZeroTimeout,
}

impl AgentManifest {
    /// Şema dışındaki anlamsal kuralları doğrular (platform §7.2).
    pub fn validate(&self) -> Result<(), ManifestError> {
        if self.api_version != MANIFEST_API_VERSION {
            return Err(ManifestError::ApiVersion(self.api_version.clone()));
        }
        if self.kind != "Agent" {
            return Err(ManifestError::Kind(self.kind.clone()));
        }
        if self.metadata.id.trim().is_empty() {
            return Err(ManifestError::EmptyId);
        }
        if self.spec.limits.timeout_seconds == 0 {
            return Err(ManifestError::ZeroTimeout);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn shipped_sonar_manifest_is_valid() {
        let m: AgentManifest = serde_yaml::from_str(include_str!("../../../../agents/manifests/sonar-quality.yaml")).expect("parse");
        m.validate().expect("valid");
        assert_eq!(m.spec.execution_type, ExecutionType::DeterministicWrapper);
        assert_eq!(m.spec.providers, vec!["sonarqube-ide".to_string()]);
    }
}
