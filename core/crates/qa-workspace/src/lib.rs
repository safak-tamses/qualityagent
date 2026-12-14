//! Workspace Manager + Change Tracker (platform §4.4–4.5, MVP §6).
//!
//! Git'e `git` CLI üzerinden, sabit argüman dizileriyle erişilir (shell yok).
//! Değişen dosyaların gerçek kaynağı her zaman Git'tir; hook'lardan gelen
//! dosya listeleri yalnızca ipucudur (MVP §6.3).

mod git;
mod hunks;
pub mod isolation;
pub mod snapshot;

pub use git::{Git, GitError};
pub use isolation::{
    AGENT_HOOK_FILES, PromotionError, PromotionResult, RevertResult, SnapshotRevertState, StagedPatch, begin_snapshot_revert,
    create_candidate_worktree, materialize_ref, promote_worktree, provision_agent_hooks, remove_worktree, revert_session, session_patch,
};
pub use snapshot::{changed_files, hash_bytes, snapshot_of, snapshot_of_changes};

/// Oturum kayıtlarında ve aramalarında kullanılan yol dizesi. Windows'ta `git rev-parse
/// --show-toplevel` `/` ayraçlı yol döndürür, `Path::join` ise `\` ekler; karşılaştırmaların
/// tutarlı olması için ayraçlar `/`'ye çevrilir.
pub fn path_key(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() }
}
