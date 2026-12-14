//! `qualityagent telemetry`: production olaylarından geri besleme.
//!
//! `import`, hata olaylarını (Sentry dışa aktarımı ya da genel JSON) okur:
//!
//! 1. Yığındaki uygulama çerçevelerini depodaki dosya ve satırlara eşler.
//! 2. `git blame` ile satırı son değiştiren commit'i bulur.
//! 3. O commit'ten önceki 7 gün içinde aynı dosyayı geçiren bir QualityAgent oturumu varsa olayı
//!    o oturuma (agent'a) bağlar: "gate'ten kaçan hata". Bu eşleşme sezgiseldir (zamana ve dosyaya
//!    göre).
//! 4. Sonucu `.qualityagent/hotspots.json`'a ekler. `hotspots` provider'ı bu dosyalara testsiz
//!    değişikliği engeller.
//!
//! `report`, dosya ve agent başına özet verir.

use anyhow::{Context, Result};
use qa_provider_hotspots::{Attribution, HotspotFile, Incident};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Bir olaydan çıkarılan yığın çerçevesi (en üstteki önce).
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub path: String,
    pub line: Option<u32>,
    pub in_app: Option<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RawIncident {
    pub id: String,
    pub title: String,
    pub severity: Option<String>,
    pub occurred_at: Option<String>,
    pub source: &'static str,
    pub frames: Vec<Frame>,
}

fn items(text: &str) -> Result<Vec<Value>> {
    let t = text.trim();
    if t.starts_with('[') {
        return Ok(serde_json::from_str(t)?);
    }
    match serde_json::from_str::<Value>(t) {
        Ok(Value::Object(o)) if o.contains_key("events") => Ok(o["events"].as_array().cloned().unwrap_or_default()),
        Ok(v) => Ok(vec![v]),
        Err(_) => t.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).context("not JSON or JSON Lines")).collect(),
    }
}

fn sentry_frames(e: &Value) -> Vec<Frame> {
    let mut values: Vec<&Value> = e["exception"]["values"].as_array().map(|v| v.iter().collect()).unwrap_or_default();
    if let Some(entries) = e["entries"].as_array() {
        for en in entries.iter().filter(|x| x["type"] == "exception") {
            values.extend(en["data"]["values"].as_array().into_iter().flatten());
        }
    }
    // Sentry çerçeveleri eskiden yeniye sıralıdır; hatanın atıldığı çerçeve sondadır.
    let mut out = vec![];
    for v in values.iter().rev() {
        for f in v["stacktrace"]["frames"].as_array().into_iter().flatten().rev() {
            let Some(path) = f["filename"].as_str().or_else(|| f["abs_path"].as_str()).or_else(|| f["module"].as_str()) else { continue };
            out.push(Frame {
                path: path.to_owned(),
                line: f["lineno"].as_u64().and_then(|n| u32::try_from(n).ok()),
                in_app: f["in_app"].as_bool(),
            });
        }
    }
    out
}

/// Sentry olayı ya da genel biçim: `{id, title, severity?, occurredAt?, frames: [{path, line}]}`.
pub fn parse(text: &str) -> Result<Vec<RawIncident>> {
    let mut out = vec![];
    for (n, e) in items(text)?.into_iter().enumerate() {
        let sentry =
            e.get("exception").is_some() || e.get("entries").is_some() || e.get("event_id").is_some() || e.get("eventID").is_some();
        let id = ["id", "event_id", "eventID"]
            .iter()
            .find_map(|k| e[*k].as_str().map(str::to_owned).or_else(|| e[*k].as_u64().map(|v| v.to_string())))
            .unwrap_or_else(|| format!("incident-{n}"));
        let title = e["title"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                let v = &e["exception"]["values"][0];
                v["type"].as_str().map(|t| format!("{t}: {}", v["value"].as_str().unwrap_or("")))
            })
            .or_else(|| e["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| "production error".into());
        let frames = if sentry {
            sentry_frames(&e)
        } else {
            e["frames"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| {
                    Some(Frame {
                        path: f["path"].as_str().or_else(|| f["file"].as_str())?.to_owned(),
                        line: f["line"].as_u64().and_then(|n| u32::try_from(n).ok()),
                        in_app: f["inApp"].as_bool(),
                    })
                })
                .collect()
        };
        out.push(RawIncident {
            id: if sentry { format!("sentry:{id}") } else { id },
            title: title.chars().take(200).collect(),
            severity: e["level"].as_str().or_else(|| e["severity"].as_str()).map(str::to_owned),
            occurred_at: ["occurredAt", "timestamp", "dateCreated"].iter().find_map(|k| e[*k].as_str().map(str::to_owned)),
            source: if sentry { "sentry" } else { "generic" },
            frames,
        });
    }
    Ok(out)
}

/// Çerçeve yolunu depodaki bir dosyaya eşler (en uzun son ek eşleşmesi).
pub fn resolve<'a>(frame_path: &str, repo_files: &'a [String]) -> Option<&'a str> {
    let mut p = frame_path.replace('\\', "/");
    for prefix in ["webpack:///", "app:///", "file://", "webpack://", "~/"] {
        if let Some(rest) = p.strip_prefix(prefix) {
            p = rest.to_owned();
        }
    }
    let p = p.split(['?', '#']).next().unwrap_or("").trim_start_matches("./");
    repo_files.iter().filter(|f| p == f.as_str() || p.ends_with(&format!("/{f}"))).max_by_key(|f| f.len()).map(String::as_str)
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new("git").arg("-C").arg(root).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

/// (commit, commit zamanı) — satır verilmezse dosyanın son commit'i.
fn blame(root: &Path, path: &str, line: Option<u32>) -> Option<(String, OffsetDateTime)> {
    match line {
        Some(n) => {
            let out = git(root, &["blame", "--porcelain", "-L", &format!("{n},{n}"), "HEAD", "--", path])?;
            let sha = out.split_whitespace().next()?.to_owned();
            let t: i64 = out.lines().find_map(|l| l.strip_prefix("committer-time "))?.trim().parse().ok()?;
            Some((sha, OffsetDateTime::from_unix_timestamp(t).ok()?))
        }
        None => {
            let out = git(root, &["log", "-1", "--format=%H %ct", "HEAD", "--", path])?;
            let (sha, t) = out.trim().split_once(' ')?;
            Some((sha.to_owned(), OffsetDateTime::from_unix_timestamp(t.parse().ok()?).ok()?))
        }
    }
}

/// Bu depoda gate'ten geçmiş oturumlar: (dosyalar, geçiş anı, oturum, agent, karar).
pub struct Gated {
    pub files: BTreeSet<String>,
    pub at: OffsetDateTime,
    pub session: String,
    pub agent: String,
    pub outcome: String,
}

pub fn gated_sessions(store: &qa_audit::Store, root: &Path) -> Result<Vec<Gated>> {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_owned());
    let root = canon(root);
    let mut out = vec![];
    for s in store.list_sessions(100_000)? {
        if canon(Path::new(&s.repo_root)) != root {
            continue;
        }
        let events = store.events_for(&s.id)?;
        let files: BTreeSet<String> = events
            .iter()
            .filter(|e| e.event_type == qa_domain::EventType::CandidateSnapshotCreated)
            .flat_map(|e| e.payload["files"].as_array().cloned().unwrap_or_default())
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        for e in events.iter().filter(|e| e.event_type == qa_domain::EventType::GatePassed) {
            if let Ok(at) = OffsetDateTime::parse(&e.occurred_at.0, &Rfc3339) {
                out.push(Gated {
                    files: files.clone(),
                    at,
                    session: s.id.0.clone(),
                    agent: s.agent.adapter.clone(),
                    outcome: e.payload["outcome"].as_str().unwrap_or("PASS").to_owned(),
                });
            }
        }
    }
    Ok(out)
}

/// Commit'ten önceki 7 gün (ve 10 dk saat kayması) içinde dosyayı geçiren en son oturum.
pub fn attribute(gated: &[Gated], path: &str, committed: OffsetDateTime) -> Option<Attribution> {
    let from = committed - time::Duration::days(7);
    let to = committed + time::Duration::minutes(10);
    gated.iter().filter(|g| g.files.contains(path) && g.at >= from && g.at <= to).max_by_key(|g| g.at).map(|g| Attribution {
        session_id: g.session.clone(),
        agent: g.agent.clone(),
        gated_at: g.at.format(&Rfc3339).unwrap_or_default(),
        outcome: g.outcome.clone(),
    })
}

pub struct Imported {
    pub total: usize,
    pub resolved: usize,
    pub added: usize,
    pub escaped: usize,
}

pub fn import(home: &Path, root: &Path, input: &str, out: &Path) -> Result<Imported> {
    let raw = parse(input)?;
    let files: Vec<String> = git(root, &["ls-files"]).context("git ls-files")?.lines().map(str::to_owned).collect();
    let db = home.join("qualityagent.db");
    let gated = if db.exists() { gated_sessions(&qa_audit::Store::open(&db)?, root)? } else { vec![] };
    let mut incidents = vec![];
    for r in &raw {
        // Uygulama çerçevesi (in_app false olmayan) içinde depoya eşlenen ilk çerçeve.
        let Some((path, line)) =
            r.frames.iter().filter(|f| f.in_app != Some(false)).find_map(|f| resolve(&f.path, &files).map(|p| (p.to_owned(), f.line)))
        else {
            continue;
        };
        let b = blame(root, &path, line);
        let attribution = b.as_ref().and_then(|(_, t)| attribute(&gated, &path, *t));
        incidents.push(Incident {
            id: r.id.clone(),
            title: r.title.clone(),
            severity: r.severity.clone(),
            source: r.source.into(),
            occurred_at: r.occurred_at.clone(),
            path,
            line,
            commit: b.as_ref().map(|(c, _)| c.clone()),
            committed_at: b.as_ref().and_then(|(_, t)| t.format(&Rfc3339).ok()),
            attribution,
        });
    }
    let resolved = incidents.len();
    let escaped = incidents.iter().filter(|i| i.attribution.is_some()).count();
    let mut file: HotspotFile = match std::fs::read_to_string(out) {
        Ok(t) => serde_json::from_str(&t).with_context(|| out.display().to_string())?,
        Err(_) => HotspotFile::default(),
    };
    let added = file.merge(incidents);
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::write(out, serde_json::to_string_pretty(&file)? + "\n")?;
    Ok(Imported { total: raw.len(), resolved, added, escaped })
}

/// Dosya ve agent başına özet.
pub fn report(file: &HotspotFile) -> Value {
    let files: Vec<Value> = file
        .by_path()
        .into_iter()
        .map(|(p, v)| {
            serde_json::json!({
                "path": p,
                "incidents": v.len(),
                "escapedAfterGate": v.iter().filter(|i| i.attribution.is_some()).count(),
                "lastSeen": v.iter().filter_map(|i| i.occurred_at.clone()).max(),
            })
        })
        .collect();
    let mut agents: BTreeMap<String, usize> = BTreeMap::new();
    for i in &file.incidents {
        if let Some(a) = &i.attribution {
            *agents.entry(a.agent.clone()).or_default() += 1;
        }
    }
    serde_json::json!({
        "incidents": file.incidents.len(),
        "escapedAfterGate": file.incidents.iter().filter(|i| i.attribution.is_some()).count(),
        "byAgent": agents,
        "files": files,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_sentry_and_generic_events() {
        let sentry = r#"{"event_id":"abc","level":"error","exception":{"values":[{"type":"TypeError","value":"x is undefined",
            "stacktrace":{"frames":[
              {"filename":"node_modules/express/lib/router.js","lineno":10,"in_app":false},
              {"filename":"app:///src/pay.js","lineno":7,"in_app":true},
              {"filename":"app:///src/util.js","lineno":3,"in_app":true}]}}]}}"#;
        let r = parse(sentry).unwrap();
        assert_eq!(r[0].id, "sentry:abc");
        assert_eq!(r[0].title, "TypeError: x is undefined");
        assert_eq!(r[0].frames[0].path, "app:///src/util.js", "throwing frame first");
        let generic = "{\"id\":\"INC-1\",\"title\":\"500 on /pay\",\"frames\":[{\"path\":\"/srv/app/src/pay.js\",\"line\":4}]}\n{\"id\":\"INC-2\",\"title\":\"t\",\"frames\":[]}";
        let g = parse(generic).unwrap();
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].frames[0].line, Some(4));
    }

    #[test]
    fn resolves_frames_to_repository_files() {
        let files: Vec<String> = ["src/pay.js", "pay.js", "lib/a.py"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve("webpack:///./src/pay.js?abc", &files), Some("src/pay.js"));
        assert_eq!(resolve("/srv/app/src/pay.js", &files), Some("src/pay.js"), "longest suffix wins");
        assert_eq!(resolve("C:\\app\\lib\\a.py", &files), Some("lib/a.py"));
        assert_eq!(resolve("/usr/lib/node/x.js", &files), None);
        assert_eq!(resolve("/srv/xpay.js", &files), None, "suffix must start at a path separator");
    }

    #[test]
    fn attributes_to_the_latest_session_that_gated_the_file_before_the_commit() {
        let t = |s: &str| OffsetDateTime::parse(s, &Rfc3339).unwrap();
        let g = |files: &[&str], at: &str, session: &str, agent: &str| Gated {
            files: files.iter().map(|s| s.to_string()).collect(),
            at: t(at),
            session: session.into(),
            agent: agent.into(),
            outcome: "PASS".into(),
        };
        let gated = vec![
            g(&["src/pay.js"], "2026-12-01T10:00:00Z", "s1", "claude-code"),
            g(&["src/pay.js"], "2026-12-03T10:00:00Z", "s2", "cursor"),
            g(&["src/other.js"], "2026-12-03T11:00:00Z", "s3", "copilot-cli"),
            g(&["src/pay.js"], "2026-12-05T10:00:00Z", "s4", "acp"),
        ];
        let a = attribute(&gated, "src/pay.js", t("2026-12-03T10:30:00Z")).unwrap();
        assert_eq!((a.session_id.as_str(), a.agent.as_str()), ("s2", "cursor"));
        assert!(attribute(&gated, "src/pay.js", t("2026-12-20T00:00:00Z")).is_none(), "older than 7 days");
        assert!(attribute(&gated, "src/x.js", t("2026-12-03T10:30:00Z")).is_none());
    }
}
