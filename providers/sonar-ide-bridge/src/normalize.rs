//! `analyze_file_list` çıktısı için toleranslı normalizer (MVP §5.4).
//!
//! Çıktı formatı resmi olarak belgelenmemiştir ve sürümler arasında değişebilir.
//! Bu yüzden: (1) structured content, (2) metin içindeki JSON, (3) metin
//! sezgileri sırayla denenir. Hiçbiri tanınmazsa sonuç `recognized = false`
//! olur ve gate bunu kanıt eksikliği sayar (fail-closed) — "bulgu yok"
//! varsayılmaz.

use qa_domain::{FindingCategory, Severity};
use regex::Regex;
use serde_json::Value;
use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub struct RawIssue {
    pub path: Option<String>,
    pub rule: String,
    pub message: String,
    pub severity: Severity,
    pub category: FindingCategory,
    pub start_line: Option<u32>,
    pub end_line: Option<u32>,
    pub key: Option<String>,
    pub raw: Value,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Normalized {
    pub issues: Vec<RawIssue>,
    /// Çıktı bilinen bir biçimde tanındı mı (boş sonuç dahil).
    pub recognized: bool,
}

const RULE_KEYS: &[&str] = &["ruleKey", "rule", "rule_key", "ruleId"];
const MSG_KEYS: &[&str] = &["message", "primaryMessage", "msg"];
const PATH_KEYS: &[&str] = &["filePath", "file", "path", "fileUri", "component", "absolutePath", "relativePath"];
const LIST_KEYS: &[&str] = &["issues", "findings", "rawIssues", "results", "files"];

fn str_of<'a>(o: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| o.get(*k).and_then(Value::as_str))
}

fn num(v: Option<&Value>) -> Option<u32> {
    v.and_then(|x| x.as_u64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).map(|n| n as u32)
}

fn line_of(o: &serde_json::Map<String, Value>) -> (Option<u32>, Option<u32>) {
    for k in ["textRange", "range", "location", "primaryLocation"] {
        if let Some(Value::Object(r)) = o.get(k) {
            let (s, e) = line_of(r);
            if s.is_some() {
                return (s, e);
            }
            if let Some(Value::Object(st)) = r.get("start") {
                let s = num(st.get("line"));
                let e = r.get("end").and_then(|x| x.as_object()).and_then(|en| num(en.get("line")));
                // LSP 0-tabanlı; Sonar 1-tabanlı. "start" nesnesi LSP biçimidir.
                return (s.map(|x| x + 1), e.map(|x| x + 1).or(s.map(|x| x + 1)));
            }
        }
    }
    let s = num(o.get("startLine")).or(num(o.get("line")));
    (s, num(o.get("endLine")).or(s))
}

fn severity_of(o: &serde_json::Map<String, Value>) -> Severity {
    // Yeni Clean Code modeli: impacts[].severity (HIGH/MEDIUM/LOW/BLOCKER/INFO); eski model: severity.
    let mut best: Option<Severity> = None;
    if let Some(Value::Array(imps)) = o.get("impacts") {
        for i in imps {
            if let Some(s) = i.get("severity").and_then(Value::as_str).and_then(Severity::parse_lenient) {
                best = Some(best.map_or(s, |b| b.max(s)));
            }
        }
    }
    let legacy =
        ["severity", "impactSeverity", "level"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)).and_then(Severity::parse_lenient);
    match (best, legacy) {
        (Some(a), Some(b)) => a.max(b),
        (a, b) => a.or(b).unwrap_or(Severity::Major),
    }
}

fn category_of(o: &serde_json::Map<String, Value>) -> FindingCategory {
    let t =
        ["type", "issueType", "softwareQuality"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)).unwrap_or("").to_ascii_uppercase();
    match t.as_str() {
        "BUG" | "RELIABILITY" => FindingCategory::Bug,
        "VULNERABILITY" | "SECURITY" => FindingCategory::Vulnerability,
        "SECURITY_HOTSPOT" => FindingCategory::SecurityHotspot,
        "CODE_SMELL" | "MAINTAINABILITY" => FindingCategory::Maintainability,
        _ => FindingCategory::CodeQuality,
    }
}

fn walk(v: &Value, ctx_path: Option<&str>, out: &mut Normalized) {
    match v {
        Value::Array(a) => a.iter().for_each(|x| walk(x, ctx_path, out)),
        Value::Object(o) => {
            if LIST_KEYS.iter().any(|k| o.get(*k).is_some_and(Value::is_array)) {
                out.recognized = true;
            }
            let here = str_of(o, PATH_KEYS).or(ctx_path);
            if let (Some(rule), Some(msg)) = (str_of(o, RULE_KEYS), str_of(o, MSG_KEYS)) {
                let (s, e) = line_of(o);
                out.recognized = true;
                out.issues.push(RawIssue {
                    path: here.map(str::to_owned),
                    rule: rule.to_owned(),
                    message: msg.to_owned(),
                    severity: severity_of(o),
                    category: category_of(o),
                    start_line: s,
                    end_line: e,
                    key: ["key", "issueKey", "id"].iter().find_map(|k| o.get(*k).and_then(Value::as_str)).map(str::to_owned),
                    raw: v.clone(),
                });
                return;
            }
            for (k, x) in o {
                if matches!(x, Value::Array(_) | Value::Object(_)) {
                    // Dosya adı anahtar olarak kullanılmış olabilir: {"src/a.js": [ ... ]}
                    let key_as_path = (k.contains('/') || k.contains('.')).then_some(k.as_str());
                    walk(x, key_as_path.or(here), out);
                }
            }
        }
        _ => {}
    }
}

fn embedded_json(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str(text.trim()) {
        return Some(v);
    }
    let start = text.find(['{', '['])?;
    let end = text.rfind(['}', ']'])?;
    (end > start).then(|| serde_json::from_str(&text[start..=end]).ok()).flatten()
}

/// `files`: istenen dosyaların mutlak yolları; metin sezgisinde başlık eşlemesi için.
pub fn normalize(structured: Option<&Value>, texts: &[String], files: &[String]) -> Normalized {
    let mut out = Normalized::default();
    if let Some(s) = structured {
        walk(s, None, &mut out);
    }
    if !out.recognized {
        for t in texts {
            if let Some(v) = embedded_json(t) {
                walk(&v, None, &mut out);
            }
        }
    }
    if !out.recognized {
        text_heuristics(texts, files, &mut out);
    }
    out
}

fn text_heuristics(texts: &[String], files: &[String], out: &mut Normalized) {
    static_regexes(|none, rule, line, sev| {
        let mut current: Option<String> = None;
        for t in texts {
            if none.is_match(t) && !rule.is_match(t) {
                out.recognized = true;
                continue;
            }
            for l in t.lines() {
                if let Some(f) = files
                    .iter()
                    .find(|f| l.contains(f.as_str()) || Path::new(f).file_name().is_some_and(|n| l.contains(&*n.to_string_lossy())))
                {
                    current = Some(f.clone());
                }
                if let Some(c) = rule.captures(l) {
                    let r = c.get(1).map(|m| m.as_str()).unwrap_or_default();
                    let n = line.captures(l).and_then(|x| x.get(1)).and_then(|m| m.as_str().parse().ok());
                    let severity =
                        sev.captures(l).and_then(|x| x.get(1)).and_then(|m| Severity::parse_lenient(m.as_str())).unwrap_or(Severity::Major);
                    let message = rule.replace(l, "").trim_matches(|ch: char| ch.is_whitespace() || "-:[]()|".contains(ch)).to_owned();
                    out.recognized = true;
                    out.issues.push(RawIssue {
                        path: current.clone(),
                        rule: r.to_owned(),
                        message,
                        severity,
                        category: FindingCategory::CodeQuality,
                        start_line: n,
                        end_line: n,
                        key: None,
                        raw: Value::String(l.to_owned()),
                    });
                }
            }
        }
    });
}

fn static_regexes(f: impl FnOnce(&Regex, &Regex, &Regex, &Regex)) {
    // Sabit desenler; derleme hatası olamaz.
    let none = Regex::new(r"(?i)\b(no (issues|findings|problems)( were)? found|found 0 issues|0 issues)\b").ok();
    let rule = Regex::new(r"\b((?:[a-z]+(?:secrets|security)?|[a-z]+):S\d{2,5})\b").ok();
    let line = Regex::new(r"(?i)\bline\s*[:#]?\s*(\d+)|:(\d+)(?::\d+)?\b").ok();
    let sev = Regex::new(r"(?i)\b(blocker|critical|major|minor|info|high|medium|low)\b").ok();
    if let (Some(a), Some(b), Some(c), Some(d)) = (none, rule, line, sev) {
        f(&a, &b, &c, &d);
    }
}

/// Bir yol, istenen dosyalardan birine göreli hale getirilir.
pub fn relativize(path: &str, root: &Path, requested: &[String]) -> Option<String> {
    let p = path.strip_prefix("file://").unwrap_or(path);
    let pp = Path::new(p);
    if let Ok(r) = pp.strip_prefix(root) {
        return Some(r.to_string_lossy().replace('\\', "/"));
    }
    // Göreli ya da "proje:yol" biçimi (Sonar component key).
    let tail = p.rsplit_once(':').map(|(_, t)| t).unwrap_or(p);
    requested.iter().find(|r| tail.ends_with(r.as_str()) || r.ends_with(tail)).cloned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn structured_issue_list_with_impacts() {
        let v = json!({"files": [{"filePath": "/r/src/a.js", "issues": [
            {"ruleKey": "javascript:S1523", "message": "Make sure that this dynamic injection is safe.",
             "textRange": {"startLine": 3, "endLine": 3}, "impacts": [{"softwareQuality": "SECURITY", "severity": "HIGH"}]}
        ]}]});
        let n = normalize(Some(&v), &[], &[]);
        assert!(n.recognized);
        assert_eq!(n.issues.len(), 1);
        let i = &n.issues[0];
        assert_eq!(i.path.as_deref(), Some("/r/src/a.js"));
        assert_eq!((i.rule.as_str(), i.start_line, i.severity), ("javascript:S1523", Some(3), Severity::Critical));
    }

    /// Gerçek SonarQube MCP Server 1.34.0.5518 `analyze_file_list` çıktısı (findings/findingsCount).
    #[test]
    fn real_mcp_server_1_34_output() {
        let raw: Value = serde_json::from_str(include_str!("../tests/fixtures/analyze_file_list-1.34.0.json")).unwrap();
        let texts: Vec<String> = raw["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str().map(String::from)).collect();
        let n = normalize(raw.get("structuredContent"), &texts, &["/repo/src/x.js".into()]);
        assert!(n.recognized);
        assert_eq!(n.issues.len(), 1);
        let i = &n.issues[0];
        assert_eq!(i.path.as_deref(), Some("/repo/src/x.js"));
        assert_eq!((i.rule.as_str(), i.start_line, i.severity), ("javascript:S1523", Some(2), Severity::Critical));
        let empty = normalize(None, &[r#"{"findings":[],"findingsCount":0}"#.into()], &[]);
        assert!(empty.recognized && empty.issues.is_empty());
    }

    /// Gerçek SonarQube for IDE 6.5 (VS Code) + MCP Server 1.34 çıktısı (Phase 0, 2026-12-08).
    #[test]
    fn real_ide_output_three_python_findings() {
        let raw: Value = serde_json::from_str(include_str!("../tests/fixtures/analyze_file_list-real-ide-6.5.json")).unwrap();
        let texts: Vec<String> = raw["content"].as_array().unwrap().iter().filter_map(|c| c["text"].as_str().map(String::from)).collect();
        let n = normalize(raw.get("structuredContent"), &texts, &["/repo/tools/qa-spike/fake-ide-bridge.py".into()]);
        assert!(n.recognized);
        let rules: Vec<&str> = n.issues.iter().map(|i| i.rule.as_str()).collect();
        assert_eq!(rules, vec!["python:S3776", "python:S1186", "python:S5332"]);
        assert!(n.issues.iter().all(|i| i.path.as_deref() == Some("/repo/tools/qa-spike/fake-ide-bridge.py") && i.start_line.is_some()));
    }

    #[test]
    fn json_inside_text_and_empty_list_is_recognized() {
        let n = normalize(None, &["Analysis result:\n{\"issues\": []}".into()], &[]);
        assert!(n.recognized && n.issues.is_empty());
    }

    #[test]
    fn lsp_ranges_are_converted_to_one_based() {
        let v = json!([{"file": "a.py", "rule": "python:S1481", "message": "Remove unused x",
            "range": {"start": {"line": 9, "character": 2}, "end": {"line": 9, "character": 5}}, "severity": "MINOR"}]);
        let n = normalize(Some(&v), &[], &[]);
        assert_eq!(n.issues[0].start_line, Some(10));
        assert_eq!(n.issues[0].severity, Severity::Minor);
    }

    #[test]
    fn text_heuristics_and_no_issue_phrase() {
        let files = vec!["/r/src/a.js".to_string()];
        let t = "File: /r/src/a.js\n- javascript:S1523 (CRITICAL) line 7: Make sure that this dynamic injection is safe.".to_string();
        let n = normalize(None, &[t], &files);
        assert!(n.recognized);
        assert_eq!(n.issues.len(), 1);
        assert_eq!(n.issues[0].path.as_deref(), Some("/r/src/a.js"));
        assert_eq!(n.issues[0].start_line, Some(7));
        assert_eq!(n.issues[0].severity, Severity::Critical);
        assert!(normalize(None, &["No issues found.".into()], &files).recognized);
    }

    #[test]
    fn unknown_output_is_not_recognized() {
        let n = normalize(None, &["Something went sideways".into()], &[]);
        assert!(!n.recognized, "bilinmeyen çıktı 'bulgu yok' sayılmaz");
    }

    #[test]
    fn relativize_paths() {
        let root = Path::new("/r");
        let req = vec!["src/a.js".to_string()];
        assert_eq!(relativize("/r/src/a.js", root, &req).as_deref(), Some("src/a.js"));
        assert_eq!(relativize("file:///r/src/a.js", root, &req).as_deref(), Some("src/a.js"));
        assert_eq!(relativize("myproj:src/a.js", root, &req).as_deref(), Some("src/a.js"));
        assert_eq!(relativize("/other/b.js", root, &req), None);
    }
}
