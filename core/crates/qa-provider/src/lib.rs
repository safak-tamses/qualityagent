//! Analyzer Provider SPI (platform §5.1 "Deterministic Tool", §19.2 `qa-providers`).
//!
//! Core yalnızca bu trait'i görür. MVP'de tek gerçek uygulama Sonar IDE
//! bridge'dir (`providers/sonar`); ESLint, Checkstyle, Fortify, SCA, test
//! provider'ları aynı trait'i uygulayarak Core değişmeden eklenir.
//!
//! `pattern` modülü kural tabanlı, deterministik ve harici bağımlılığı olmayan
//! bir provider içerir: uçtan uca testlerde ve Sonar kurulu olmayan
//! ortamlarda döngünün gösterilmesinde kullanılır.

pub mod diff;
pub mod pattern;

use async_trait::async_trait;
use qa_domain::{AnalysisRequest, AnalysisResult, ProviderCapabilities, ProviderHealth};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptor {
    pub id: String,
    pub display_name: String,
    /// Arkadaki araç, ör. `sonarqube`.
    pub tool: String,
    /// Platform kataloğundaki kategori, ör. `code-quality`.
    pub category: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("provider bağlantısı yok: {0}")]
    Unavailable(String),
    #[error("analiz zaman aşımına uğradı ({0} sn)")]
    Timeout(u64),
    #[error("provider protokol hatası: {0}")]
    Protocol(String),
    #[error("provider yapılandırma hatası: {0}")]
    Config(String),
    #[error("G/Ç hatası: {0}")]
    Io(#[from] std::io::Error),
}

#[async_trait]
pub trait AnalyzerProvider: Send + Sync {
    fn descriptor(&self) -> ProviderDescriptor;

    fn id(&self) -> String {
        self.descriptor().id
    }

    async fn health(&self) -> ProviderHealth;

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError>;

    /// Verilen dosyaları analiz eder. Provider, analiz edemediği dosyaları
    /// `skipped_files` içinde bildirmek zorundadır; sessizce atlamak yasaktır.
    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError>;

    async fn shutdown(&self) {}
}

/// Kurulu provider'lar. Agent manifest'leri provider'ları kimlikle referanslar.
#[derive(Clone, Default)]
pub struct ProviderRegistry {
    providers: BTreeMap<String, Arc<dyn AnalyzerProvider>>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, p: Arc<dyn AnalyzerProvider>) {
        self.providers.insert(p.id(), p);
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn AnalyzerProvider>> {
        self.providers.get(id).cloned()
    }

    pub fn ids(&self) -> Vec<String> {
        self.providers.keys().cloned().collect()
    }

    pub fn all(&self) -> impl Iterator<Item = &Arc<dyn AnalyzerProvider>> {
        self.providers.values()
    }

    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }
}
