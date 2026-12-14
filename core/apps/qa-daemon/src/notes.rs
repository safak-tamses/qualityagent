//! `qualityagent notes`: AI kodunun izlenebilirliği (git notes).
//!
//! Bir commit'in değiştirdiği her dosya, commit'ten önceki 7 gün içinde o dosyayı gate'ten geçiren
//! QualityAgent oturumuyla eşleştirilir (`telemetry::attribute`). Sonuç commit'e
//! `refs/notes/qualityagent` altında JSON not olarak yazılır: hangi dosyayı hangi agent, hangi
//! oturumda yazdı ve gate kararı neydi. Not yalnızca gate'ten geçmiş değişiklikleri "AI" sayar;
//! doğrulanmamış AI kodu bu kanıtı alamaz.
//!
//! Notlar depoyla birlikte paylaşılır: `git push origin refs/notes/qualityagent`.

use crate::telemetry::{Gated, attribute, gated_sessions};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use time::OffsetDateTime;

pub const NOTES_REF: &str = "qualityagent";
pub const FORMAT: &str = "qualityagent-attribution/v1";
const HOOK_MARKER: &str = "# qualityagent notes hook";

fn git(root: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git").arg("-C").arg(root).args(args).output()?;
    if !o.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Commit'in değiştirdiği dosyalar ve commit zamanı.
fn commit_info(root: &Path, rev: &str) -> Result<(String, OffsetDateTime, Vec<String>)> {
    let head = git(root, &["show", "-s", "--format=%H %ct", rev])?;
    let (sha, t) = head.trim().split_once(' ').context("unexpected git output")?;
    let at = OffsetDateTime::from_unix_timestamp(t.parse()?)?;
    let files = git(root, &["diff-tree", "--root", "--no-commit-id", "--name-only", "-r", "--no-renames", sha])?;
    Ok((sha.to_owned(), at, files.lines().filter(|l| !l.is_empty()).map(str::to_owned).collect()))
}

/// Commit için atıf notu; AI oturumu eşleşmezse `None`.
pub fn note_for(gated: &[Gated], sha: &str, at: OffsetDateTime, files: &[String]) -> Option<Value> {
    let mut by_session: BTreeMap<String, (Value, BTreeSet<String>)> = BTreeMap::new();
    let mut human = vec![];
    for f in files {
        match attribute(gated, f, at) {
            Some(a) => {
                by_session
                    .entry(a.session_id.clone())
                    .or_insert_with(|| {
                        (json!({"sessionId": a.session_id, "agent": a.agent, "outcome": a.outcome, "gatedAt": a.gated_at}), BTreeSet::new())
                    })
                    .1
                    .insert(f.clone());
            }
            None => human.push(f.clone()),
        }
    }
    if by_session.is_empty() {
        return None;
    }
    let sessions: Vec<Value> = by_session
        .into_values()
        .map(|(mut v, files)| {
            v["files"] = json!(files);
            v
        })
        .collect();
    Some(json!({"format": FORMAT, "commit": sha, "sessions": sessions, "otherFiles": human}))
}

pub fn read_note(root: &Path, rev: &str) -> Option<Value> {
    let o = Command::new("git").arg("-C").arg(root).args(["notes", &format!("--ref={NOTES_REF}"), "show", rev]).output().ok()?;
    if !o.status.success() {
        return None;
    }
    serde_json::from_slice(&o.stdout).ok().filter(|v: &Value| v["format"] == FORMAT)
}

fn write_note(root: &Path, sha: &str, note: &Value) -> Result<()> {
    let mut c = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["notes", &format!("--ref={NOTES_REF}"), "add", "-f", "-F", "-", sha])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    c.stdin.take().context("git stdin")?.write_all(serde_json::to_string_pretty(note)?.as_bytes())?;
    let o = c.wait_with_output()?;
    if !o.status.success() {
        bail!("git notes add: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(())
}

/// `notes add`: commit'e atıf notu yazar. Dönüş: yazılan not (yoksa `None`).
pub fn add(home: &Path, root: &Path, rev: &str) -> Result<Option<Value>> {
    let store = qa_audit::Store::open(&home.join("qualityagent.db"))?;
    let gated = gated_sessions(&store, root)?;
    let (sha, at, files) = commit_info(root, rev)?;
    let note = note_for(&gated, &sha, at, &files);
    if let Some(n) = &note {
        write_note(root, &sha, n)?;
    }
    Ok(note)
}

/// Not, `path` dosyasını hangi oturumun yazdığını söylüyor mu: (agent, oturum).
fn who(note: &Value, path: &str) -> Option<(String, String)> {
    note["sessions"].as_array()?.iter().find_map(|s| {
        s["files"]
            .as_array()?
            .iter()
            .any(|f| f == path)
            .then(|| (s["agent"].as_str().unwrap_or("?").to_owned(), s["sessionId"].as_str().unwrap_or("?").to_owned()))
    })
}

/// `notes blame`: dosyanın her satırı için commit ve AI atfı.
/// (satır, kısa commit, (agent, oturum), kod).
pub type BlameRow = (u32, String, Option<(String, String)>, String);

pub fn blame(root: &Path, path: &str) -> Result<Vec<BlameRow>> {
    let out = git(root, &["blame", "--line-porcelain", "HEAD", "--", path])?;
    let mut notes: BTreeMap<String, Option<Value>> = BTreeMap::new();
    let mut rows = vec![];
    let mut sha = String::new();
    let mut line_no = 0u32;
    for l in out.lines() {
        if let Some(code) = l.strip_prefix('\t') {
            let note = notes.entry(sha.clone()).or_insert_with(|| read_note(root, &sha));
            rows.push((line_no, sha[..sha.len().min(8)].to_owned(), note.as_ref().and_then(|n| who(n, path)), code.to_owned()));
        } else if let Some((h, rest)) = l.split_once(' ')
            && h.len() == 40
            && h.chars().all(|c| c.is_ascii_hexdigit())
        {
            sha = h.to_owned();
            line_no = rest.split(' ').nth(1).and_then(|n| n.parse().ok()).unwrap_or(0);
        }
    }
    Ok(rows)
}

/// `notes report`: aralıktaki commit'lerde eklenen satırların AI payı (agent başına).
pub fn report(root: &Path, range: &str) -> Result<Value> {
    let log = git(root, &["log", "--format=%H", "--no-merges", range])?;
    let (mut total, mut ai) = (0u64, 0u64);
    let mut by_agent: BTreeMap<String, u64> = BTreeMap::new();
    let (mut commits, mut annotated) = (0u64, 0u64);
    for sha in log.lines().filter(|l| !l.is_empty()) {
        commits += 1;
        let note = read_note(root, sha);
        annotated += u64::from(note.is_some());
        let stat = git(root, &["show", "--numstat", "--format=", "--no-renames", sha])?;
        for l in stat.lines() {
            let mut p = l.split('\t');
            let (Some(added), Some(_), Some(path)) = (p.next(), p.next(), p.next()) else { continue };
            let Ok(n) = added.parse::<u64>() else { continue };
            total += n;
            if let Some((agent, _)) = note.as_ref().and_then(|v| who(v, path)) {
                ai += n;
                *by_agent.entry(agent).or_default() += n;
            }
        }
    }
    let share = if total == 0 { 0.0 } else { ((ai as f64 / total as f64) * 1000.0).round() / 1000.0 };
    Ok(
        json!({"range": range, "commits": commits, "annotatedCommits": annotated, "addedLines": total, "aiAddedLines": ai, "aiShare": share, "byAgent": by_agent}),
    )
}

/// `notes install-hook`: her commit'ten sonra notu ekleyen `post-commit` hook'u.
pub fn install_hook(root: &Path, exe: &Path) -> Result<std::path::PathBuf> {
    let dir = git(root, &["rev-parse", "--git-path", "hooks"])?;
    let dir = root.join(dir.trim());
    std::fs::create_dir_all(&dir)?;
    let hook = dir.join("post-commit");
    let line = format!("\"{}\" notes add --quiet || true", exe.display());
    match std::fs::read_to_string(&hook) {
        Ok(t) if t.contains(HOOK_MARKER) => return Ok(hook),
        Ok(t) => {
            // Var olan hook'a dokunmadan ekle.
            std::fs::write(&hook, format!("{}\n{HOOK_MARKER}\n{line}\n", t.trim_end()))?;
        }
        Err(_) => std::fs::write(&hook, format!("#!/bin/sh\n{HOOK_MARKER}\n{line}\n"))?,
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755))?;
    }
    Ok(hook)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn gated(files: &[&str], at: OffsetDateTime, session: &str, agent: &str) -> Gated {
        Gated {
            files: files.iter().map(|s| s.to_string()).collect(),
            at,
            session: session.into(),
            agent: agent.into(),
            outcome: "PASS".into(),
        }
    }

    #[test]
    fn commit_files_are_grouped_by_the_session_that_gated_them() {
        let now = OffsetDateTime::now_utc();
        let g = vec![
            gated(&["src/a.ts", "src/b.ts"], now - time::Duration::hours(2), "qs_1", "claude-code"),
            gated(&["src/c.ts"], now - time::Duration::days(9), "qs_old", "cursor"),
        ];
        let files: Vec<String> = ["src/a.ts", "src/c.ts", "README.md"].iter().map(|s| s.to_string()).collect();
        let n = note_for(&g, "abc", now, &files).unwrap();
        assert_eq!(n["sessions"][0]["files"], json!(["src/a.ts"]));
        assert_eq!(n["sessions"][0]["agent"], "claude-code");
        assert_eq!(n["otherFiles"], json!(["src/c.ts", "README.md"]), "older than 7 days is not attributed");
        assert_eq!(who(&n, "src/a.ts"), Some(("claude-code".into(), "qs_1".into())));
        assert!(note_for(&g, "abc", now, &["docs/x.md".to_string()]).is_none());
    }

    #[test]
    fn notes_round_trip_blame_and_report() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let run = |a: &[&str]| assert!(Command::new("git").arg("-C").arg(r).args(a).status().unwrap().success());
        run(&["init", "-q"]);
        run(&["config", "user.email", "t@t"]);
        run(&["config", "user.name", "t"]);
        std::fs::write(r.join("a.ts"), "one\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-qm", "human"]);
        std::fs::write(r.join("a.ts"), "one\ntwo\nthree\n").unwrap();
        run(&["commit", "-qam", "agent"]);
        let (sha, at, files) = commit_info(r, "HEAD").unwrap();
        assert_eq!(files, vec!["a.ts".to_string()]);
        let n = note_for(&[gated(&["a.ts"], at, "qs_9", "copilot-vscode")], &sha, at, &files).unwrap();
        write_note(r, &sha, &n).unwrap();
        assert_eq!(read_note(r, "HEAD").unwrap()["sessions"][0]["sessionId"], "qs_9");
        assert!(read_note(r, "HEAD~1").is_none());

        let rows = blame(r, "a.ts").unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[0].2.is_none(), "line 1 was written by a person");
        assert_eq!(rows[2].2, Some(("copilot-vscode".into(), "qs_9".into())));

        let rep = report(r, "HEAD").unwrap();
        assert_eq!((rep["addedLines"].as_u64(), rep["aiAddedLines"].as_u64()), (Some(3), Some(2)));
        assert_eq!(rep["byAgent"], json!({"copilot-vscode": 2}));
    }
}
