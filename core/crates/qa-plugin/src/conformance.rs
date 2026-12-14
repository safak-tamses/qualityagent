//! Plugin uyumluluk test seti: bir plugin'i `qualityagent-provider/v1` sözleşmesine karşı dener.
//!
//! Örnek bir depo kurulur ve plugin sandbox'ı içinde çalıştırılır. Denetimler: sıfır çıkış kodu,
//! geçerli JSON yanıt, bulguların istenen dosyalarla sınırlı olması, geçerli önem ve satır
//! değerleri, aynı girdiye aynı yanıt, boş istekte bulgu olmaması, depoya yazılmaması ve süre.

use crate::{Launch, Manifest, PROTOCOL};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

const SEVERITIES: &[&str] = &["info", "minor", "major", "critical", "blocker"];
const SAMPLE: &[(&str, &[u8])] = &[
    ("src/app.py", b"import os\n\ndef run(cmd):\n    print(cmd)\n    return os.system(cmd)\n"),
    ("src/app.js", b"export function run(x) {\n  console.log(x);\n  return eval(x);\n}\n"),
    ("src/App.java", b"class App {\n  public static void main(String[] a) { System.out.println(a[0]); }\n}\n"),
    ("README.md", b"# Sample\n"),
    ("assets/logo.png", &[0x89, b'P', b'N', b'G', 0, 0, 0, 0]),
];

#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Check {
    pub name: &'static str,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub plugin: String,
    pub version: String,
    pub checks: Vec<Check>,
}

impl Report {
    pub fn passed(&self) -> bool {
        self.checks.iter().all(|c| c.passed)
    }
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn rec(base: &Path, d: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                rec(base, &p, out);
            } else if let Ok(b) = std::fs::read(&p) {
                out.insert(p.strip_prefix(base).unwrap_or(&p).to_string_lossy().into_owned(), b);
            }
        }
    }
    let mut out = BTreeMap::new();
    rec(root, root, &mut out);
    out
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    took: Duration,
}

fn run(l: &Launch, root: &Path, files: &[&str], timeout: Duration) -> Result<Run> {
    let req = json!({"protocol": PROTOCOL, "root": root, "files": files, "snapshotId": "sha256:conformance"});
    let (prog, args) = l.argv.split_first().context("empty command")?;
    let mut cmd = std::process::Command::new(prog);
    cmd.args(args).current_dir(root).env_clear();
    for k in ["PATH", "HOME", "LANG", "TMPDIR", "SYSTEMROOT"].iter().map(|s| (*s).to_owned()).chain(l.env_allow.iter().cloned()) {
        if let Some(v) = std::env::var_os(&k) {
            cmd.env(k, v);
        }
    }
    let started = Instant::now();
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("start {prog}"))?;
    if let Some(mut i) = child.stdin.take() {
        let _ = i.write_all(req.to_string().as_bytes());
    }
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(timeout) {
        Ok(out) => {
            let out = out?;
            Ok(Run {
                code: out.status.code(),
                stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
                took: started.elapsed(),
            })
        }
        Err(_) => {
            if cfg!(windows) {
                let _ = std::process::Command::new("taskkill").args(["/F", "/T", "/PID", &pid.to_string()]).status();
            } else {
                let _ = std::process::Command::new("kill").arg("-9").arg(pid.to_string()).status();
            }
            Ok(Run { code: None, stdout: String::new(), stderr: format!("timed out after {}s", timeout.as_secs()), took: timeout })
        }
    }
}

/// Yanıtın sözleşmeye uygunluğu; hata listesi ve sıralı bulgu imzaları.
fn validate(v: &Value, files: &[&str]) -> (Vec<String>, Vec<String>) {
    let mut errs = vec![];
    if !v.is_object() {
        return (vec!["response is not a JSON object".into()], vec![]);
    }
    if !v["completed"].is_boolean() {
        errs.push("`completed` must be a boolean".into());
    }
    let mut sigs = vec![];
    match v["findings"].as_array() {
        None => errs.push("`findings` must be an array".into()),
        Some(fs) => {
            for (i, f) in fs.iter().enumerate() {
                for k in ["ruleId", "message", "path", "severity"] {
                    if !f[k].is_string() || f[k].as_str() == Some("") {
                        errs.push(format!("findings[{i}].{k} is missing"));
                    }
                }
                if let Some(p) = f["path"].as_str()
                    && !files.contains(&p)
                    && p != "."
                {
                    errs.push(format!("findings[{i}].path {p} was not requested"));
                }
                if let Some(s) = f["severity"].as_str()
                    && !SEVERITIES.contains(&s)
                {
                    errs.push(format!("findings[{i}].severity {s} is not one of {SEVERITIES:?}"));
                }
                if !f["line"].is_null() && f["line"].as_u64().is_none_or(|l| l == 0) {
                    errs.push(format!("findings[{i}].line must be a positive integer"));
                }
                sigs.push(format!("{}|{}|{}|{}", f["ruleId"], f["path"], f["line"], f["severity"]));
            }
        }
    }
    for k in ["analyzedFiles", "skippedFiles"] {
        if !v[k].is_null() && !v[k].is_array() {
            errs.push(format!("`{k}` must be an array"));
        }
    }
    sigs.sort();
    (errs, sigs)
}

/// Uyumluluk testi. `launch` sandbox'lı komuttur (bkz. [`crate::plan`]); `root` boş bir dizin olmalı.
pub fn conformance(m: &Manifest, launch: &Launch, root: &Path) -> Result<Report> {
    for (p, b) in SAMPLE {
        let f = root.join(p);
        std::fs::create_dir_all(f.parent().context("path")?)?;
        std::fs::write(f, b)?;
    }
    let files: Vec<&str> = SAMPLE.iter().map(|(p, _)| *p).collect();
    let before = snapshot(root);
    let timeout = Duration::from_secs(120);
    let mut checks = vec![];
    let mut check = |name: &'static str, passed: bool, detail: String| checks.push(Check { name, passed, detail });

    let r1 = run(launch, root, &files, timeout)?;
    check(
        "exits with status 0",
        r1.code == Some(0),
        format!(
            "exit {:?}{}",
            r1.code,
            if r1.stderr.trim().is_empty() { String::new() } else { format!(": {}", r1.stderr.trim().lines().last().unwrap_or_default()) }
        ),
    );
    let v1: Option<Value> = serde_json::from_str(r1.stdout.trim()).ok();
    check(
        "writes one JSON response to stdout",
        v1.is_some(),
        if v1.is_some() { "ok".into() } else { format!("stdout: {}", r1.stdout.chars().take(200).collect::<String>()) },
    );
    let (errs, sig1) = v1.as_ref().map(|v| validate(v, &files)).unwrap_or_else(|| (vec!["no response".into()], vec![]));
    check(
        "response matches the v1 contract",
        errs.is_empty(),
        if errs.is_empty() { format!("{} finding(s)", sig1.len()) } else { errs.join("; ") },
    );
    check("finishes within 60 s", r1.took < Duration::from_secs(60), format!("{:.1}s", r1.took.as_secs_f64()));

    let r2 = run(launch, root, &files, timeout)?;
    let sig2 = serde_json::from_str::<Value>(r2.stdout.trim()).ok().map(|v| validate(&v, &files).1).unwrap_or_default();
    check(
        "is deterministic",
        r2.code == Some(0) && sig1 == sig2,
        if sig1 == sig2 { "same findings on a second run".into() } else { format!("{} vs {} finding(s)", sig1.len(), sig2.len()) },
    );

    let r3 = run(launch, root, &[], timeout)?;
    let v3: Option<Value> = serde_json::from_str(r3.stdout.trim()).ok();
    let empty_ok = r3.code == Some(0) && v3.as_ref().is_some_and(|v| v["findings"].as_array().is_some_and(Vec::is_empty));
    check("reports nothing for an empty request", empty_ok, format!("exit {:?}", r3.code));

    let after = snapshot(root);
    let writes: std::collections::BTreeSet<&String> = after
        .keys()
        .chain(before.keys())
        .filter(|k| before.get(*k) != after.get(*k))
        .filter(|k| !m.permissions.write_paths.iter().any(|w| k.starts_with(w.as_str())))
        .collect();
    check(
        "does not modify the repository",
        writes.is_empty(),
        if writes.is_empty() { "ok".into() } else { format!("changed: {writes:?}") },
    );

    Ok(Report { plugin: m.name.clone(), version: m.version.clone(), checks })
}

/// Bir plugin dizinini (imzalı olması gerekmez) sandbox içinde dener.
pub fn test_dir(dir: &Path) -> Result<Report> {
    let m = crate::read_manifest(dir)?;
    m.validate()?;
    let root = std::env::temp_dir().join(format!("qa-plugin-conformance-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root)?;
    let r = crate::plan(&m, dir, &root).and_then(|l| conformance(&m, &l, &root));
    let _ = std::fs::remove_dir_all(&root);
    r
}
