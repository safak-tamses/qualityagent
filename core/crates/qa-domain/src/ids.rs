//! Güçlü tipli kimlikler. Karıştırılması kolay string kimlikleri (session ile
//! analysis gibi) derleme zamanında ayırır.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

macro_rules! string_id {
    ($(#[$m:meta])* $name:ident, $prefix:literal) => {
        $(#[$m])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            /// Zaman sıralı (UUIDv7) yeni bir kimlik üretir.
            pub fn generate() -> Self {
                Self(format!(concat!($prefix, "_{}"), uuid::Uuid::now_v7().simple()))
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(s: &str) -> Self {
                Self(s.to_owned())
            }
        }

        impl From<String> for $name {
            fn from(s: String) -> Self {
                Self(s)
            }
        }
    };
}

string_id!(
    /// QualityAgent oturumu (bir kullanıcı isteği ve onun tüm remediation turları).
    SessionId,
    "qs"
);
string_id!(
    /// Dış coding agent'ın kendi oturum kimliği (ör. Claude Code `session_id`).
    ExternalSessionId,
    "ext"
);
string_id!(
    /// Tek bir analiz çalıştırması.
    AnalysisId,
    "an"
);
string_id!(
    /// Event kimliği; idempotency için de kullanılır.
    EventId,
    "ev"
);
string_id!(
    /// Bir işlem zincirini uçtan uca izlemek için korelasyon kimliği.
    CorrelationId,
    "cor"
);
string_id!(
    /// Proje / repository kimliği.
    ProjectId,
    "prj"
);
string_id!(
    /// Kurumsal tenant. Local modda boştur.
    OrganizationId,
    "org"
);
string_id!(
    /// Gate kararı kimliği.
    DecisionId,
    "gd"
);

/// Değişmez içerik kimliği: `sha256:<hex>`. Bir snapshot'ın dosya içerikleri
/// değişirse kimliği de değişir (platform §4.4).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct SnapshotId(pub String);

impl SnapshotId {
    pub fn from_sha256_hex(hex: &str) -> Self {
        Self(format!("sha256:{hex}"))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SnapshotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Bir dosyanın içerik hash'i: `sha256:<hex>`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ContentHash(pub String);

impl ContentHash {
    pub fn from_sha256_hex(hex: &str) -> Self {
        Self(format!("sha256:{hex}"))
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_have_prefix_and_are_unique() {
        let a = SessionId::generate();
        let b = SessionId::generate();
        assert!(a.as_str().starts_with("qs_"));
        assert_ne!(a, b);
    }

    #[test]
    fn ids_serialize_as_plain_strings() {
        let id = SessionId::from("qs_1");
        assert_eq!(serde_json::to_string(&id).unwrap(), "\"qs_1\"");
    }
}
