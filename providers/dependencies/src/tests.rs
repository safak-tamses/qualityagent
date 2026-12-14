use super::*;
use std::io::{BufRead, BufReader, Write};
use std::process::Command;

/// Yol → (durum, gövde) yanıtları veren küçük bir HTTP sunucusu. Bilinmeyen yol 500.
fn registry(routes: Vec<(&'static str, u16, String)>) -> String {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap() == 0 || h == "\r\n" {
                    break;
                }
            }
            let path = first.split_whitespace().nth(1).unwrap_or("").to_owned();
            let (code, body) = routes.iter().find(|(p, _, _)| *p == path).map_or((500, String::new()), |(_, c, b)| (*c, b.clone()));
            let mut s = s;
            let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    format!("http://{addr}")
}

fn npm_created(days_ago: i64) -> String {
    let t = ::time::OffsetDateTime::now_utc() - ::time::Duration::days(days_ago);
    format!(r#"{{"time":{{"created":"{}"}}}}"#, t.format(&::time::format_description::well_known::Rfc3339).unwrap())
}

fn git(dir: &Path, args: &[&str]) {
    assert!(Command::new("git").arg("-C").arg(dir).args(args).status().unwrap().success());
}

fn req(root: &Path, files: &[&str], base: Option<&str>) -> AnalysisRequest {
    AnalysisRequest {
        session_id: None,
        snapshot_id: SnapshotId("s".into()),
        root: root.to_string_lossy().into(),
        files: files.iter().map(|s| s.to_string()).collect(),
        base_ref: base.map(str::to_owned),
    }
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    git(d.path(), &["config", "user.email", "t@t"]);
    git(d.path(), &["config", "user.name", "t"]);
    std::fs::write(d.path().join("package.json"), r#"{"dependencies":{"express":"^4"}}"#).unwrap();
    git(d.path(), &["add", "-A"]);
    git(d.path(), &["commit", "-qm", "base"]);
    d
}

#[tokio::test]
async fn new_dependencies_are_checked_against_the_registry_and_policy() {
    let d = repo();
    std::fs::write(
        d.path().join("package.json"),
        r#"{
  "dependencies": {
    "express": "^4",
    "left-pad": "^1.3.0",
    "fresh-helper": "^0.0.1",
    "ghost-utils": "^1.0.0",
    "lodahs": "^4.17.21",
    "event-stream": "^3.3.6"
  }
}"#,
    )
    .unwrap();
    let url =
        registry(vec![("/left-pad", 200, npm_created(3000)), ("/fresh-helper", 200, npm_created(2)), ("/ghost-utils", 404, "{}".into())]);
    let cfg = DependencyPolicyConfig {
        deny: vec!["npm:event-stream".into()],
        registries: [("npm".to_string(), url)].into(),
        ..Default::default()
    };
    let p = DependencyPolicyProvider::new(cfg).unwrap();
    let r = p.analyze(&req(d.path(), &["package.json"], Some("HEAD"))).await.unwrap();
    let got: Vec<(&str, &str, Option<u32>)> =
        r.findings.iter().map(|f| (f.source.rule_id.as_str(), f.message.split(' ').next().unwrap(), f.location.start_line)).collect();
    assert_eq!(
        got,
        vec![
            ("dependency:denied", "event-stream", Some(8)),
            ("dependency:too-new", "fresh-helper", Some(5)),
            ("dependency:not-found", "ghost-utils", Some(6)),
            ("dependency:typosquat", "lodahs", Some(7)),
        ],
        "express was already there; left-pad is old enough"
    );
    assert!(r.findings.iter().all(|f| f.severity >= Severity::Critical));
}

#[tokio::test]
async fn allow_list_and_registry_outage() {
    let d = repo();
    std::fs::write(d.path().join("package.json"), r#"{"dependencies":{"express":"^4","@acme/ui":"1","left-pad":"1"}}"#).unwrap();
    let files = ["package.json"];

    // Kurum izin listesi: yalnızca @acme paketleri.
    let p = DependencyPolicyProvider::new(DependencyPolicyConfig {
        allow: vec!["npm:@acme/*".into()],
        registry: Some(false),
        ..Default::default()
    })
    .unwrap();
    let r = p.analyze(&req(d.path(), &files, Some("HEAD"))).await.unwrap();
    let rules: Vec<(&str, &str)> = r.findings.iter().map(|f| (f.source.rule_id.as_str(), f.message.split(' ').next().unwrap())).collect();
    assert_eq!(rules, vec![("dependency:not-allowed", "left-pad")]);

    // Registry yanıt vermezse analiz tamamlanmaz (fail-closed).
    let url = registry(vec![]);
    let p = DependencyPolicyProvider::new(DependencyPolicyConfig { registries: [("npm".to_string(), url)].into(), ..Default::default() })
        .unwrap()
        .with_timeout(Duration::from_secs(5));
    assert!(matches!(p.analyze(&req(d.path(), &files, Some("HEAD"))).await, Err(ProviderError::Unavailable(_))));

    // Manifest değişmediyse ağa çıkılmaz.
    assert!(p.analyze(&req(d.path(), &["src/a.ts"], Some("HEAD"))).await.unwrap().findings.is_empty());
}

#[test]
fn invalid_patterns_fail_closed() {
    assert!(DependencyPolicyProvider::new(DependencyPolicyConfig { deny: vec!["npm:[".into()], ..Default::default() }).is_err());
}
