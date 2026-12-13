//! QualityAgent domain sözleşmeleri.
//!
//! Bu crate platformun **dil bağımsız** sözleşmelerinin tek kaynağıdır
//! (platform planı §12, §17). Her tip `serde` ile JSON'a çevrilir ve
//! `schemars` ile JSON Schema üretir; böylece Rust dışındaki agent'lar,
//! IDE eklentileri ve ileride Enterprise Control Plane aynı şemayı kullanır.
//!
//! Kurallar:
//! - Tipler araçtan bağımsızdır. "Sonar" kelimesi yalnızca `source.provider`
//!   gibi veri alanlarında geçer; hiçbir tip adı belirli bir araca bağlı değildir.
//! - Enum'lar ileri uyumluluk için bilinmeyen değerleri kabul eden biçimde
//!   tasarlanır (gerektiğinde `Other(String)`), çünkü eski bir Core yeni bir
//!   agent'ın ürettiği değeri görebilir.
//! - Her şema `SCHEMA_VERSION` taşır.

pub mod analysis;
pub mod capability;
pub mod event;
pub mod finding;
pub mod gate;
pub mod ids;
pub mod manifest;
pub mod metrics;
pub mod remediation;
pub mod session;
pub mod time;
pub mod workspace;

/// Bu crate'teki sözleşmelerin şema sürümü. Uyumsuz bir değişiklikte major artar.
pub const SCHEMA_VERSION: &str = "1.0";

pub use analysis::*;
pub use capability::*;
pub use event::*;
pub use finding::*;
pub use gate::*;
pub use ids::*;
pub use manifest::*;
pub use metrics::*;
pub use remediation::*;
pub use session::*;
pub use time::Timestamp;
pub use workspace::*;
