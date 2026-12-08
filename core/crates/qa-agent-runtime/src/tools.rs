//! Candidate worktree'ye sınırlı dosya araçları. Mutlak yollar, `..`, `.git` ve
//! `.qualityagent` reddedilir; sembolik bağlantı ile kökün dışına çıkılamaz.

use regex::Regex;
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};

const MAX_READ: u64 = 512 * 1024;
const MAX_SEARCH_HITS: usize = 200;

/// OpenAI `tools` tanımları.
pub fn definitions() -> Value {
    let f = |name: &str, desc: &str, props: Value, req: &[&str]| {
        json!({"type": "function", "function": {"name": name, "description": desc,
            "parameters": {"type": "object", "properties": props, "required": req}}})
    };
    json!([
        f("read_file", "Read a UTF-8 text file of the workspace.", json!({"path": {"type": "string"}}), &["path"]),
        f(
            "write_file",
            "Create or overwrite a file with the given content.",
            json!({"path": {"type": "string"}, "content": {"type": "string"}}),
            &["path", "content"]
        ),
        f(
            "edit_file",
            "Replace exactly one occurrence of old_string with new_string.",
            json!({"path": {"type": "string"}, "old_string": {"type": "string"}, "new_string": {"type": "string"}}),
            &["path", "old_string", "new_string"]
        ),
        f("list_dir", "List a directory (directories end with /).", json!({"path": {"type": "string"}}), &[]),
        f(
            "search",
            "Search files with a regular expression; returns path:line: text.",
            json!({"pattern": {"type": "string"}, "path": {"type": "string"}}),
            &["pattern"]
        ),
    ])
}

#[derive(Debug, PartialEq, Eq)]
pub struct ToolOutcome {
    pub output: String,
    /// Yazılan dosya (göreli yol).
    pub wrote: Option<String>,
}

pub struct Sandbox {
    root: PathBuf,
}

fn err(m: impl Into<String>) -> ToolOutcome {
    ToolOutcome { output: format!("ERROR: {}", m.into()), wrote: None }
}

impl Sandbox {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        Ok(Self { root: std::fs::canonicalize(root)? })
    }

    /// Göreli yolu güvenli mutlak yola çevirir.
    pub fn resolve(&self, rel: &str) -> Result<PathBuf, String> {
        let p = Path::new(rel.trim());
        if p.is_absolute() {
            return Err(format!("absolute paths are not allowed: {rel}"));
        }
        let mut clean = PathBuf::new();
        for c in p.components() {
            match c {
                Component::Normal(x) => clean.push(x),
                Component::CurDir => {}
                _ => return Err(format!("path escapes the workspace: {rel}")),
            }
        }
        if let Some(Component::Normal(first)) = clean.components().next()
            && (first == ".git" || first == ".qualityagent")
        {
            return Err(format!("protected path: {rel}"));
        }
        let full = self.root.join(&clean);
        // Var olan en yakın atayı kanonikleştir: symlink ile dışarı çıkışı engelle.
        let mut probe = full.clone();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        let canon = std::fs::canonicalize(&probe).map_err(|e| e.to_string())?;
        if !canon.starts_with(&self.root) {
            return Err(format!("path escapes the workspace: {rel}"));
        }
        Ok(full)
    }

    fn rel(&self, p: &Path) -> String {
        p.strip_prefix(&self.root).unwrap_or(p).to_string_lossy().replace('\\', "/")
    }

    pub fn call(&self, name: &str, args: &Value) -> ToolOutcome {
        let s = |k: &str| args.get(k).and_then(Value::as_str);
        match name {
            "read_file" => {
                let Some(path) = s("path") else { return err("path required") };
                match self.resolve(path) {
                    Ok(p) => match std::fs::metadata(&p) {
                        Ok(m) if m.len() > MAX_READ => err("file too large"),
                        Ok(_) => std::fs::read_to_string(&p)
                            .map(|c| ToolOutcome { output: c, wrote: None })
                            .unwrap_or_else(|e| err(e.to_string())),
                        Err(e) => err(e.to_string()),
                    },
                    Err(e) => err(e),
                }
            }
            "write_file" => {
                let (Some(path), Some(content)) = (s("path"), s("content")) else { return err("path and content required") };
                match self.resolve(path) {
                    Ok(p) => {
                        if let Some(d) = p.parent()
                            && let Err(e) = std::fs::create_dir_all(d)
                        {
                            return err(e.to_string());
                        }
                        match std::fs::write(&p, content) {
                            Ok(()) => ToolOutcome {
                                output: format!("wrote {} bytes to {}", content.len(), self.rel(&p)),
                                wrote: Some(self.rel(&p)),
                            },
                            Err(e) => err(e.to_string()),
                        }
                    }
                    Err(e) => err(e),
                }
            }
            "edit_file" => {
                let (Some(path), Some(old), Some(new)) = (s("path"), s("old_string"), s("new_string")) else {
                    return err("path, old_string and new_string required");
                };
                let p = match self.resolve(path) {
                    Ok(p) => p,
                    Err(e) => return err(e),
                };
                let cur = match std::fs::read_to_string(&p) {
                    Ok(c) => c,
                    Err(e) => return err(e.to_string()),
                };
                match cur.matches(old).count() {
                    1 => match std::fs::write(&p, cur.replacen(old, new, 1)) {
                        Ok(()) => ToolOutcome { output: format!("edited {}", self.rel(&p)), wrote: Some(self.rel(&p)) },
                        Err(e) => err(e.to_string()),
                    },
                    0 => err("old_string not found"),
                    n => err(format!("old_string occurs {n} times; include more context")),
                }
            }
            "list_dir" => {
                let p = match self.resolve(s("path").unwrap_or(".")) {
                    Ok(p) => p,
                    Err(e) => return err(e),
                };
                match std::fs::read_dir(&p) {
                    Ok(rd) => {
                        let mut v: Vec<String> = rd
                            .flatten()
                            .filter(|e| e.file_name() != ".git" && e.file_name() != ".qualityagent")
                            .map(|e| {
                                let n = e.file_name().to_string_lossy().into_owned();
                                if e.path().is_dir() { format!("{n}/") } else { n }
                            })
                            .collect();
                        v.sort();
                        ToolOutcome { output: v.join("\n"), wrote: None }
                    }
                    Err(e) => err(e.to_string()),
                }
            }
            "search" => {
                let Some(pat) = s("pattern") else { return err("pattern required") };
                let re = match Regex::new(pat) {
                    Ok(r) => r,
                    Err(e) => return err(e.to_string()),
                };
                let base = match self.resolve(s("path").unwrap_or(".")) {
                    Ok(p) => p,
                    Err(e) => return err(e),
                };
                let mut hits = vec![];
                let mut stack = vec![base];
                while let Some(d) = stack.pop() {
                    if d.is_file() {
                        self.grep_file(&d, &re, &mut hits);
                        continue;
                    }
                    let Ok(rd) = std::fs::read_dir(&d) else { continue };
                    for e in rd.flatten() {
                        let n = e.file_name();
                        if n == ".git" || n == ".qualityagent" || n == "node_modules" || n == "target" {
                            continue;
                        }
                        stack.push(e.path());
                    }
                    if hits.len() >= MAX_SEARCH_HITS {
                        break;
                    }
                }
                hits.truncate(MAX_SEARCH_HITS);
                ToolOutcome { output: if hits.is_empty() { "no matches".into() } else { hits.join("\n") }, wrote: None }
            }
            other => err(format!("unknown tool {other}")),
        }
    }

    fn grep_file(&self, p: &Path, re: &Regex, hits: &mut Vec<String>) {
        if std::fs::metadata(p).map(|m| m.len() > MAX_READ).unwrap_or(true) {
            return;
        }
        let Ok(c) = std::fs::read_to_string(p) else { return };
        for (i, l) in c.lines().enumerate() {
            if re.is_match(l) {
                hits.push(format!("{}:{}: {}", self.rel(p), i + 1, l.trim()));
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sandbox_blocks_escapes_and_protected_paths() {
        let d = tempfile::tempdir().unwrap();
        let sb = Sandbox::new(d.path()).unwrap();
        assert!(sb.resolve("/etc/passwd").is_err());
        assert!(sb.resolve("../x").is_err());
        assert!(sb.resolve("a/../../x").is_err());
        assert!(sb.resolve(".git/config").is_err());
        assert!(sb.resolve(".qualityagent/x").is_err());
        assert!(sb.resolve("src/new/file.rs").is_ok());
        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            std::os::unix::fs::symlink(outside.path(), d.path().join("link")).unwrap();
            assert!(sb.resolve("link/evil.txt").is_err());
        }
    }

    #[test]
    fn write_edit_read_list_search() {
        let d = tempfile::tempdir().unwrap();
        let sb = Sandbox::new(d.path()).unwrap();
        let w = sb.call("write_file", &json!({"path": "src/a.js", "content": "let x = 1;\nlet y = 2;\n"}));
        assert_eq!(w.wrote.as_deref(), Some("src/a.js"));
        assert!(sb.call("edit_file", &json!({"path": "src/a.js", "old_string": "let", "new_string": "const"})).output.starts_with("ERROR"));
        assert_eq!(
            sb.call("edit_file", &json!({"path": "src/a.js", "old_string": "x = 1", "new_string": "x = 3"})).wrote.as_deref(),
            Some("src/a.js")
        );
        assert!(sb.call("read_file", &json!({"path": "src/a.js"})).output.contains("x = 3"));
        assert_eq!(sb.call("list_dir", &json!({})).output, "src/");
        assert_eq!(sb.call("search", &json!({"pattern": "y = \\d"})).output, "src/a.js:2: let y = 2;");
    }
}
