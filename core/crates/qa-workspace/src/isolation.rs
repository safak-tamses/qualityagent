//! İzolasyon stratejileri ve promotion (MVP §6.2.1, §10.3; platform §14.3).
//!
//! - **Worktree:** Candidate ayrı bir git worktree'dir. PASS'te yalnızca session
//!   diff'i ana çalışma ağacına `git apply` ile aktarılır; çakışmada hiçbir şey
//!   değişmez (sessiz overwrite yok).
//! - **SnapshotRevert:** Oturum başında çalışma ağacının tamamı (izlenmeyenler dahil)
//!   bir snapshot commit'ine yazılır ve `refs/qualityagent/snapshots/<id>` ile
//!   korunur. BLOCK'ta session diff'i patch olarak saklanır ve `git apply -R` ile
//!   atomik biçimde geri alınır.

use crate::git::{Git, GitError};
use crate::snapshot::{changed_files, hash_bytes};
use qa_domain::{ChangeSet, ContentHash};
use std::path::{Path, PathBuf};

pub const BRANCH_PREFIX: &str = "qualityagent/";
pub const SNAPSHOT_REF_PREFIX: &str = "refs/qualityagent/snapshots/";

/// Yeni bir candidate worktree açar ve başlangıç commit'ini döner.
/// Kullanıcının staged/unstaged değişiklikleri candidate'a karışmaz (MVP §6.2).
pub fn create_candidate_worktree(repo_root: &Path, dest: &Path, session_id: &str) -> Result<String, GitError> {
    let git = Git::new(repo_root);
    let base = git.head()?;
    let branch = format!("{BRANCH_PREFIX}{session_id}");
    let dest_s = dest.to_string_lossy();
    git.run(&["worktree", "add", "-b", &branch, &dest_s, &base])?;
    Ok(base)
}

/// Agent hook yapılandırma dosyaları (`qa-hook install` yazar). Repoda izlenmezler; bu yüzden
/// `git worktree add` candidate'a taşımaz. Candidate'a kopyalanmaları ve session diff'ine
/// girmemeleri gerekir (aksi halde promote ana repoya hook dosyası uygulamaya çalışır).
pub const AGENT_HOOK_FILES: &[&str] =
    &[".claude/settings.json", ".github/hooks/qualityagent.json", ".github/hooks/qualityagent-copilot-cli.json"];

/// Repodaki agent hook dosyalarını candidate worktree'ye kopyalar. Candidate'da zaten bir dosya
/// varsa (repoda izleniyorsa) dokunulmaz. Kopyalananların listesini döner.
pub fn provision_agent_hooks(repo_root: &Path, dest: &Path) -> std::io::Result<Vec<String>> {
    let mut copied = Vec::new();
    for rel in AGENT_HOOK_FILES {
        let src = repo_root.join(rel);
        let dst = dest.join(rel);
        if !src.is_file() || dst.exists() {
            continue;
        }
        if let Some(d) = dst.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::copy(&src, &dst)?;
        copied.push((*rel).to_owned());
    }
    Ok(copied)
}

/// Belirli bir ref'i (commit/snapshot) ayrık bir worktree'ye açar. Baseline analizi için.
pub fn materialize_ref(repo_root: &Path, dest: &Path, rev: &str) -> Result<(), GitError> {
    let dest_s = dest.to_string_lossy();
    Git::new(repo_root).run(&["worktree", "add", "--detach", &dest_s, rev])?;
    Ok(())
}

/// Worktree'yi kaldırır; `delete_branch` ise candidate branch'ini de siler.
pub fn remove_worktree(repo_root: &Path, dest: &Path, delete_branch: Option<&str>) -> Result<(), GitError> {
    let git = Git::new(repo_root);
    let dest_s = dest.to_string_lossy();
    git.run(&["worktree", "remove", "--force", &dest_s])?;
    if let Some(session_id) = delete_branch {
        let branch = format!("{BRANCH_PREFIX}{session_id}");
        let _ = git.run(&["branch", "-D", &branch]);
    }
    Ok(())
}

/// Session diff'i: `base_ref`'ten mevcut çalışma ağacına (izlenmeyenler dahil)
/// binary-güvenli patch. `paths` boşsa tüm değişiklikler.
pub fn session_patch(root: &Path, base_ref: &str, paths: &[String]) -> Result<StagedPatch, GitError> {
    let git = Git::new(root);
    let ix = git.temp_index_of_worktree()?;
    let mut args = vec!["diff", "--cached", "--binary", "--full-index", "--no-ext-diff", base_ref, "--"];
    let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
    args.extend(refs);
    let bytes = git.with_index(&ix.path).run_bytes(&args)?;
    Ok(StagedPatch { hash: hash_bytes(&bytes), bytes })
}

#[derive(Clone, Debug)]
pub struct StagedPatch {
    pub bytes: Vec<u8>,
    pub hash: ContentHash,
}

impl StagedPatch {
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PromotionError {
    #[error("git hatası: {0}")]
    Git(#[from] GitError),
    #[error("promotion çakışması; hedef değiştirilmedi: {0}")]
    Conflict(String),
    #[error("dosya hatası: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromotionResult {
    pub patch_hash: ContentHash,
    pub files: Vec<String>,
    /// Hedef HEAD'i base commit'ten farklıydı ama patch temiz uygulandı.
    pub target_moved: bool,
}

/// Worktree candidate'ındaki session diff'ini ana çalışma ağacına aktarır.
/// Önce `--check` ile dener; uygulanamıyorsa hedefe dokunmadan `Conflict` döner.
pub fn promote_worktree(repo_root: &Path, candidate_root: &Path, base_commit: &str) -> Result<PromotionResult, PromotionError> {
    let changes = changed_files(candidate_root, base_commit)?;
    let patch = session_patch(candidate_root, base_commit, &[])?;
    let files: Vec<String> = changes.files.iter().map(|f| f.path.clone()).collect();
    if patch.is_empty() {
        return Ok(PromotionResult { patch_hash: patch.hash, files, target_moved: false });
    }
    let target = Git::new(repo_root);
    let target_moved = target.head()? != base_commit;
    if let Err(e) = target.run_with_stdin(&["apply", "--check", "--whitespace=nowarn", "-"], &patch.bytes) {
        return Err(PromotionError::Conflict(e.to_string()));
    }
    target.run_with_stdin(&["apply", "--whitespace=nowarn", "-"], &patch.bytes).map_err(|e| PromotionError::Conflict(e.to_string()))?;
    Ok(PromotionResult { patch_hash: patch.hash, files, target_moved })
}

/// SnapshotRevert başlangıç durumu.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRevertState {
    pub head: String,
    /// Çalışma ağacının tamamını içeren snapshot commit'i.
    pub snapshot_commit: String,
    /// Oturum başında HEAD'e göre zaten değişmiş olan (kullanıcıya ait) yollar.
    pub preexisting_dirty: Vec<String>,
}

/// Oturum başında çalışma ağacının anlık görüntüsünü alır. Kullanıcının index'i
/// ve çalışma ağacı değişmez; yalnızca bir commit nesnesi ve koruyucu ref yazılır.
pub fn begin_snapshot_revert(root: &Path, session_id: &str) -> Result<SnapshotRevertState, GitError> {
    let git = Git::new(root);
    let head = git.head()?;
    let ix = git.temp_index_of_worktree()?;
    let g = git.with_index(&ix.path);
    let tree = g.run(&["write-tree"])?.trim().to_owned();
    let msg = format!("qualityagent snapshot {session_id}");
    let commit = git
        .run(&["-c", "user.name=QualityAgent", "-c", "user.email=qualityagent@localhost", "commit-tree", &tree, "-p", &head, "-m", &msg])?
        .trim()
        .to_owned();
    let refname = format!("{SNAPSHOT_REF_PREFIX}{session_id}");
    git.run(&["update-ref", &refname, &commit])?;
    let preexisting_dirty = changed_files(root, &head)?.files.into_iter().map(|f| f.path).collect();
    Ok(SnapshotRevertState { head, snapshot_commit: commit, preexisting_dirty })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevertResult {
    pub patch_path: PathBuf,
    pub patch_hash: ContentHash,
    pub reverted: Vec<String>,
    pub skipped: Vec<String>,
}

/// Oturumun değişikliklerini snapshot durumuna geri alır. `exclude` içindeki
/// yollar (ör. oturum sırasında kullanıcının da düzenlediği dosyalar) geri
/// alınmaz. Geri alınan diff `save_to` dosyasına yazılır; hiçbir şey silinmez.
pub fn revert_session(
    root: &Path,
    snapshot_commit: &str,
    changes: &ChangeSet,
    exclude: &[String],
    save_to: &Path,
) -> Result<RevertResult, PromotionError> {
    let (skipped, paths): (Vec<String>, Vec<String>) = changes.files.iter().map(|f| f.path.clone()).partition(|p| exclude.contains(p));
    // Rename'lerde eski yol da patch'e girmeli.
    let mut all_paths = paths.clone();
    for f in &changes.files {
        if let qa_domain::ChangeKind::Renamed { from } = &f.change
            && !exclude.contains(&f.path)
        {
            all_paths.push(from.clone());
        }
    }
    // Boş yol listesi git'te "tüm değişiklikler" demektir; geri alınacak dosya yoksa patch de boştur.
    let patch = if all_paths.is_empty() {
        StagedPatch { hash: hash_bytes(&[]), bytes: vec![] }
    } else {
        session_patch(root, snapshot_commit, &all_paths)?
    };
    if let Some(parent) = save_to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(save_to, &patch.bytes)?;
    if !patch.is_empty() {
        let git = Git::new(root);
        git.run_with_stdin(&["apply", "-R", "--check", "--whitespace=nowarn", "-"], &patch.bytes)
            .map_err(|e| PromotionError::Conflict(e.to_string()))?;
        git.run_with_stdin(&["apply", "-R", "--whitespace=nowarn", "-"], &patch.bytes)
            .map_err(|e| PromotionError::Conflict(e.to_string()))?;
    }
    Ok(RevertResult { patch_path: save_to.to_owned(), patch_hash: patch.hash, reverted: paths, skipped })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::snapshot::{changed_files, snapshot_of_changes};
    use qa_domain::ChangeKind;
    use std::fs;

    fn sh(dir: &Path, args: &[&str]) {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(st.status.success(), "{args:?}: {}", String::from_utf8_lossy(&st.stderr));
    }

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        sh(d.path(), &["init", "-q", "-b", "main"]);
        fs::write(d.path().join("a.txt"), "1\n2\n3\n").unwrap();
        fs::write(d.path().join("keep.txt"), "keep\n").unwrap();
        fs::write(d.path().join(".gitignore"), "ignored/\n").unwrap();
        sh(d.path(), &["add", "-A"]);
        sh(d.path(), &["commit", "-q", "-m", "init"]);
        d
    }

    #[test]
    fn change_detection_covers_modify_add_delete_rename_and_respects_gitignore() {
        let r = repo();
        let p = r.path();
        fs::write(p.join("a.txt"), "1\nTWO\n3\n").unwrap();
        fs::write(p.join("new.txt"), "x\ny\n").unwrap();
        fs::create_dir(p.join("ignored")).unwrap();
        fs::write(p.join("ignored/z.txt"), "z").unwrap();
        sh(p, &["mv", "keep.txt", "kept.txt"]);
        let head = Git::new(p).head().unwrap();
        let cs = changed_files(p, &head).unwrap();
        let by = |n: &str| cs.get(n).unwrap().clone();
        assert_eq!(by("a.txt").change, ChangeKind::Modified);
        assert_eq!(by("a.txt").hunks[0].start, 2);
        assert_eq!(by("new.txt").change, ChangeKind::Added);
        assert_eq!(by("kept.txt").change, ChangeKind::Renamed { from: "keep.txt".into() });
        assert!(cs.get("ignored/z.txt").is_none());
        // kullanıcının index'i değişmedi: new.txt hâlâ izlenmiyor
        let st = Git::new(p).run(&["status", "--porcelain"]).unwrap();
        assert!(st.contains("?? new.txt"), "{st}");
    }

    #[test]
    fn snapshot_id_changes_with_content() {
        let r = repo();
        let p = r.path();
        fs::write(p.join("a.txt"), "x\n").unwrap();
        let head = Git::new(p).head().unwrap();
        let cs = changed_files(p, &head).unwrap();
        let s1 = snapshot_of_changes(p, &cs).unwrap();
        fs::write(p.join("a.txt"), "y\n").unwrap();
        let s2 = snapshot_of_changes(p, &cs).unwrap();
        assert_ne!(s1.id, s2.id);
    }

    #[test]
    fn worktree_isolation_and_promotion() {
        let r = repo();
        let p = r.path();
        // Kullanıcının kendi bağımsız değişikliği candidate'a karışmamalı.
        fs::write(p.join("keep.txt"), "user edit\n").unwrap();
        let wt = tempfile::tempdir().unwrap();
        let wt_path = wt.path().join("cand");
        let base = create_candidate_worktree(p, &wt_path, "s1").unwrap();
        assert_eq!(fs::read_to_string(wt_path.join("keep.txt")).unwrap(), "keep\n");
        fs::write(wt_path.join("a.txt"), "1\n2\n3\n4\n").unwrap();
        fs::write(wt_path.join("b.txt"), "new\n").unwrap();
        let res = promote_worktree(p, &wt_path, &base).unwrap();
        assert_eq!(res.files, vec!["a.txt".to_string(), "b.txt".to_string()]);
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "1\n2\n3\n4\n");
        assert_eq!(fs::read_to_string(p.join("b.txt")).unwrap(), "new\n");
        assert_eq!(fs::read_to_string(p.join("keep.txt")).unwrap(), "user edit\n", "kullanıcı değişikliği korunur");
        remove_worktree(p, &wt_path, Some("s1")).unwrap();
    }

    #[test]
    fn promotion_conflict_leaves_target_untouched() {
        // AT-13: ana workspace aynı dosyada değiştiyse promotion durur.
        let r = repo();
        let p = r.path();
        let wt = tempfile::tempdir().unwrap();
        let wt_path = wt.path().join("cand");
        let base = create_candidate_worktree(p, &wt_path, "s2").unwrap();
        fs::write(wt_path.join("a.txt"), "1\nAI\n3\n").unwrap();
        fs::write(p.join("a.txt"), "1\nUSER\n3\n").unwrap();
        let err = promote_worktree(p, &wt_path, &base).unwrap_err();
        assert!(matches!(err, PromotionError::Conflict(_)));
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "1\nUSER\n3\n");
    }

    #[test]
    fn snapshot_revert_restores_exact_start_state() {
        // AT-17: SNAPSHOT_REVERT'te BLOCK → başlangıç durumuna dönüş + patch saklanır.
        let r = repo();
        let p = r.path();
        fs::write(p.join("keep.txt"), "user dirty\n").unwrap(); // oturumdan önceki kullanıcı değişikliği
        fs::write(p.join("draft.txt"), "user untracked\n").unwrap();
        let st = begin_snapshot_revert(p, "s3").unwrap();
        assert!(st.preexisting_dirty.contains(&"keep.txt".to_string()));

        // Agent değişiklikleri
        fs::write(p.join("a.txt"), "AI\n").unwrap();
        fs::write(p.join("draft.txt"), "AI touched\n").unwrap();
        fs::write(p.join("ai_new.txt"), "AI new\n").unwrap();

        let cs = changed_files(p, &st.snapshot_commit).unwrap();
        let mut paths: Vec<_> = cs.files.iter().map(|f| f.path.as_str()).collect();
        paths.sort();
        assert_eq!(paths, vec!["a.txt", "ai_new.txt", "draft.txt"], "kullanıcının önceki değişikliği oturum diff'ine girmez");

        let save = p.join(".qualityagent/s3/candidate.patch");
        let res = revert_session(p, &st.snapshot_commit, &cs, &[], &save).unwrap();
        assert_eq!(res.reverted.len(), 3);
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "1\n2\n3\n");
        assert_eq!(fs::read_to_string(p.join("draft.txt")).unwrap(), "user untracked\n");
        assert_eq!(fs::read_to_string(p.join("keep.txt")).unwrap(), "user dirty\n");
        assert!(!p.join("ai_new.txt").exists());
        assert!(fs::metadata(&save).unwrap().len() > 0, "patch saklandı");

        // Patch yeniden uygulanabilir (override senaryosu).
        let patch = fs::read(&save).unwrap();
        Git::new(p).run_with_stdin(&["apply", "-"], &patch).unwrap();
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "AI\n");
    }

    #[test]
    fn revert_skips_excluded_conflicted_files() {
        let r = repo();
        let p = r.path();
        let st = begin_snapshot_revert(p, "s4").unwrap();
        fs::write(p.join("a.txt"), "AI\n").unwrap();
        fs::write(p.join("keep.txt"), "AI and user\n").unwrap();
        let cs = changed_files(p, &st.snapshot_commit).unwrap();
        let res = revert_session(p, &st.snapshot_commit, &cs, &["keep.txt".into()], &p.join("x.patch")).unwrap();
        assert_eq!(res.skipped, vec!["keep.txt".to_string()]);
        assert_eq!(fs::read_to_string(p.join("keep.txt")).unwrap(), "AI and user\n");
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "1\n2\n3\n");
    }

    #[test]
    fn revert_with_everything_excluded_changes_nothing() {
        let r = repo();
        let p = r.path();
        let st = begin_snapshot_revert(p, "s5").unwrap();
        fs::write(p.join("a.txt"), "AI and user\n").unwrap();
        let cs = changed_files(p, &st.snapshot_commit).unwrap();
        let res = revert_session(p, &st.snapshot_commit, &cs, &["a.txt".into()], &p.join("y.patch")).unwrap();
        assert!(res.reverted.is_empty());
        assert_eq!(fs::read_to_string(p.join("a.txt")).unwrap(), "AI and user\n");
    }

    #[test]
    fn provision_copies_hooks_without_overwriting_tracked_files() {
        let r = repo();
        fs::create_dir_all(r.path().join(".claude")).unwrap();
        fs::write(r.path().join(".claude/settings.json"), "{\"hooks\":\"qa-hook\"}").unwrap();
        fs::create_dir_all(r.path().join(".github/hooks")).unwrap();
        fs::write(r.path().join(".github/hooks/qualityagent.json"), "{\"qa\":1}").unwrap();
        let wt = tempfile::tempdir().unwrap();
        let dest = wt.path().join("cand");
        let base = create_candidate_worktree(r.path(), &dest, "s1").unwrap();
        assert!(!base.is_empty());
        // Candidate's own (tracked) copy of a hook file must not be overwritten.
        fs::create_dir_all(dest.join(".github/hooks")).unwrap();
        fs::write(dest.join(".github/hooks/qualityagent.json"), "tracked").unwrap();
        let copied = provision_agent_hooks(r.path(), &dest).unwrap();
        assert_eq!(copied, vec![".claude/settings.json".to_owned()]);
        assert_eq!(fs::read_to_string(dest.join(".claude/settings.json")).unwrap(), "{\"hooks\":\"qa-hook\"}");
        assert_eq!(fs::read_to_string(dest.join(".github/hooks/qualityagent.json")).unwrap(), "tracked");
    }
}
