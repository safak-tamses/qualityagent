//! Candidate workspace, snapshot ve change set modelleri (platform §4.4–4.5).

use crate::ids::{ContentHash, SnapshotId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Aday değişikliklerin nasıl izole edildiği (MVP tasarımı §6.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum IsolationStrategy {
    /// Agent ayrı bir git worktree'de çalışır. Strict için zorunlu (platform karar 4).
    Worktree,
    /// Agent ana workspace'e yazar; başlangıç durumu kaydedilir, gate geçmezse geri alınır.
    /// En fazla Assisted enforcement sağlar.
    SnapshotRevert,
}

/// Değişmez içerik görüntüsü.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub id: SnapshotId,
    /// Repository köküne göre yol → içerik hash'i. Silinmiş dosyalar listede yoktur.
    pub files: BTreeMap<String, ContentHash>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed { from: String },
}

/// Kapsayıcı satır aralığı (1 tabanlı).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LineRange {
    pub start: u32,
    pub end: u32,
}

impl LineRange {
    pub fn contains(&self, line: u32) -> bool {
        line >= self.start && line <= self.end
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangedFile {
    pub path: String,
    pub change: ChangeKind,
    /// Yeni sürümde değişen satır aralıkları.
    #[serde(default)]
    pub hunks: Vec<LineRange>,
}

impl ChangedFile {
    /// Önceki sürümdeki yol (rename ise eski yol).
    pub fn base_path(&self) -> &str {
        match &self.change {
            ChangeKind::Renamed { from } => from,
            _ => &self.path,
        }
    }

    pub fn is_deleted(&self) -> bool {
        matches!(self.change, ChangeKind::Deleted)
    }

    pub fn line_changed(&self, line: u32) -> bool {
        self.hunks.iter().any(|h| h.contains(line))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSet {
    /// Karşılaştırmanın yapıldığı başlangıç noktası (commit veya snapshot ref).
    pub base_ref: String,
    pub files: Vec<ChangedFile>,
}

impl ChangeSet {
    pub fn get(&self, path: &str) -> Option<&ChangedFile> {
        self.files.iter().find(|f| f.path == path)
    }

    /// Analiz edilmesi gereken (silinmemiş) dosyalar.
    pub fn analyzable(&self) -> impl Iterator<Item = &ChangedFile> {
        self.files.iter().filter(|f| !f.is_deleted())
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
