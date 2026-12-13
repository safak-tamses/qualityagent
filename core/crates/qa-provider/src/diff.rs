//! Değişiklikte eklenen satırlar (`git diff -U0 <base>`).

use crate::ProviderError;
use std::collections::BTreeMap;
use std::path::Path;

/// Dosya → eklenen satırlar (satır no, metin).
pub type AddedLines = BTreeMap<String, Vec<(u32, String)>>;

/// Dosya başına eklenen satırlar (satır no, metin). Taban yoksa ya da dosya tabanda yoksa tamamı.
pub async fn added_lines(root: &Path, base: Option<&str>, files: &[String]) -> Result<AddedLines, ProviderError> {
    let mut out = AddedLines::new();
    let whole = |f: &str| -> Vec<(u32, String)> {
        std::fs::read_to_string(root.join(f))
            .map(|c| c.lines().enumerate().map(|(i, l)| ((i + 1) as u32, l.to_owned())).collect())
            .unwrap_or_default()
    };
    let Some(base) = base else {
        for f in files {
            out.insert(f.clone(), whole(f));
        }
        return Ok(out);
    };
    let mut args = vec![
        "-C".to_owned(),
        root.to_string_lossy().into_owned(),
        "diff".into(),
        "-U0".into(),
        "--no-color".into(),
        "--no-ext-diff".into(),
    ];
    args.extend([base.to_owned(), "--".into()]);
    args.extend(files.iter().cloned());
    let o = tokio::process::Command::new("git").args(&args).output().await?;
    if !o.status.success() {
        return Err(ProviderError::Protocol(format!("git diff {base}: {}", String::from_utf8_lossy(&o.stderr).trim())));
    }
    let (mut file, mut line) = (None::<String>, 0u32);
    for l in String::from_utf8_lossy(&o.stdout).lines() {
        if let Some(p) = l.strip_prefix("+++ ") {
            file = p.strip_prefix("b/").map(str::to_owned);
        } else if let Some(h) = l.strip_prefix("@@ ") {
            line = h.split_whitespace().find(|x| x.starts_with('+')).and_then(|p| p[1..].split(',').next()?.parse().ok()).unwrap_or(0);
        } else if let (Some(t), Some(f)) = (l.strip_prefix('+'), &file) {
            out.entry(f.clone()).or_default().push((line, t.to_owned()));
            line += 1;
        }
    }
    for f in files {
        if out.contains_key(f) {
            continue;
        }
        let spec = format!("{base}:{f}");
        let in_base =
            tokio::process::Command::new("git").arg("-C").arg(root).args(["cat-file", "-e", &spec]).output().await?.status.success();
        if !in_base {
            out.insert(f.clone(), whole(f));
        }
    }
    Ok(out)
}
