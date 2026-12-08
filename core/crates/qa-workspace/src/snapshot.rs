use crate::git::{Git, GitError};
use crate::hunks::parse_unified_zero;
use qa_domain::{ChangeKind, ChangeSet, ChangedFile, ContentHash, LineRange, Snapshot, SnapshotId};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

use std::path::Path;

pub fn hash_bytes(bytes: &[u8]) -> ContentHash {
    ContentHash::from_sha256_hex(&hex::encode(Sha256::digest(bytes)))
}

/// Verilen dosyaların içerik hash'lerinden değişmez bir snapshot üretir.
/// Var olmayan dosyalar (silinmiş) snapshot'a "deleted" olarak girer, böylece
/// silme işlemi de snapshot kimliğini değiştirir.
pub fn snapshot_of(root: &Path, paths: &[String]) -> std::io::Result<Snapshot> {
    let mut files = BTreeMap::new();
    let mut deleted = BTreeSet::new();
    for p in paths {
        match std::fs::read(root.join(p)) {
            Ok(b) => {
                files.insert(p.clone(), hash_bytes(&b));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                deleted.insert(p.clone());
            }
            Err(e) => return Err(e),
        }
    }
    let mut h = Sha256::new();
    for (p, c) in &files {
        h.update(p.as_bytes());
        h.update([0]);
        h.update(c.0.as_bytes());
        h.update(b"\n");
    }
    for p in &deleted {
        h.update(b"deleted\0");
        h.update(p.as_bytes());
        h.update(b"\n");
    }
    Ok(Snapshot { id: SnapshotId::from_sha256_hex(&hex::encode(h.finalize())), files })
}

/// Change set'teki tüm yolların (silinenler dahil) snapshot'ı.
pub fn snapshot_of_changes(root: &Path, changes: &ChangeSet) -> std::io::Result<Snapshot> {
    let paths: Vec<String> = changes.files.iter().map(|f| f.path.clone()).collect();
    snapshot_of(root, &paths)
}

fn split_z(s: &str) -> impl Iterator<Item = &str> {
    s.split('\0').filter(|x| !x.is_empty())
}

/// `root` çalışma ağacının `base_ref`'e (commit veya snapshot commit) göre
/// değişikliklerini hesaplar. Çalışma ağacı geçici bir index'e alınır; böylece
/// izlenen, izlenmeyen ve oturumdan önce var olan dosyalar tek yoldan ele alınır
/// ve kullanıcının index'i hiç değişmez. Rename tespiti ≥%50 benzerlikle yapılır.
pub fn changed_files(root: &Path, base_ref: &str) -> Result<ChangeSet, GitError> {
    let git = Git::new(root);
    let ix = git.temp_index_of_worktree()?;
    let g = git.with_index(&ix.path);
    let mut files: Vec<ChangedFile> = vec![];

    let status = g.run(&["diff", "--cached", "--name-status", "-z", "-M50%", base_ref, "--"])?;
    let mut it = split_z(&status);
    while let Some(code) = it.next() {
        let kind = code.chars().next().unwrap_or('M');
        match kind {
            'R' | 'C' => {
                let (Some(from), Some(to)) = (it.next(), it.next()) else { break };
                let change = if kind == 'R' { ChangeKind::Renamed { from: from.to_owned() } } else { ChangeKind::Added };
                files.push(ChangedFile { path: to.to_owned(), change, hunks: vec![] });
            }
            _ => {
                let Some(path) = it.next() else { break };
                let change = match kind {
                    'A' => ChangeKind::Added,
                    'D' => ChangeKind::Deleted,
                    _ => ChangeKind::Modified,
                };
                files.push(ChangedFile { path: path.to_owned(), change, hunks: vec![] });
            }
        }
    }

    for f in &mut files {
        f.hunks = match &f.change {
            ChangeKind::Deleted => vec![],
            ChangeKind::Added => whole_file(root, &f.path),
            ChangeKind::Renamed { from } => {
                let out = g.run(&["diff", "--cached", "-U0", "--no-ext-diff", "-M50%", base_ref, "--", from, &f.path])?;
                parse_unified_zero(&out)
            }
            ChangeKind::Modified => {
                let out = g.run(&["diff", "--cached", "-U0", "--no-ext-diff", base_ref, "--", &f.path])?;
                let h = parse_unified_zero(&out);
                if h.is_empty() { whole_file(root, &f.path) } else { h }
            }
        };
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(ChangeSet { base_ref: base_ref.to_owned(), files })
}

fn whole_file(root: &Path, path: &str) -> Vec<LineRange> {
    let n = std::fs::read(root.join(path)).map(|b| b.split(|c| *c == b'\n').count() as u32).unwrap_or(1);
    vec![LineRange { start: 1, end: n.max(1) }]
}
