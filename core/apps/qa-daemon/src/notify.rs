//! Olay bildirimi (platform §15.4 "ihlal ve güvenlik olayı entegrasyonu", §3 SIEM).
//!
//! Policy'deki `notifications` hedeflerine Core olayları iletilir:
//! - `https://…` webhook: `json` (olay zarfı) ya da `slack` (`{"text": …}`) biçiminde POST;
//!   `secretEnv` verilirse gövde HMAC-SHA256 ile imzalanır.
//! - `file://…` JSON Lines dosyası: SIEM ajanları (Splunk UF, Filebeat, Fluent Bit) izler.
//!
//! Gönderim arka planda, en fazla 5 saniye ve tek denemedir; başarısızlık olay işlemeyi
//! etkilemez, günlüğe yazılır. Olay zarfı kaynak kod içermez (kural kimlikleri, dosya yolları, sayılar).

use qa_domain::{EventEnvelope, EventType};
use qa_policy::NotificationTarget;
use serde_json::{Value, json};
use std::io::Write;
use std::time::Duration;

pub const FORMAT: &str = "qualityagent-event/v1";

/// Varsayılan olaylar: insanın bilmesi gerekenler.
const DEFAULT_EVENTS: &[&str] =
    &["remediation.limit-reached", "candidate.promotion-overridden", "quality-session.interrupted", "quality-gate.waived"];

/// Bildirim için olay türü; geçişin waiver'la olduğu durum ayrı bir tür olarak görünür.
pub fn kind(e: &EventEnvelope) -> String {
    if e.event_type == EventType::GatePassed && e.payload["outcome"] == "WAIVED" {
        return "quality-gate.waived".into();
    }
    e.event_type.as_str().to_owned()
}

pub fn wants(t: &NotificationTarget, kind: &str) -> bool {
    if t.events.is_empty() {
        return DEFAULT_EVENTS.contains(&kind);
    }
    t.events.iter().any(|p| p == "*" || p == kind || p.strip_suffix('*').is_some_and(|pre| kind.starts_with(pre)))
}

pub fn envelope(e: &EventEnvelope) -> Value {
    json!({
        "format": FORMAT,
        "type": kind(e),
        "eventId": e.event_id,
        "occurredAt": e.occurred_at,
        "sessionId": e.session_id,
        "host": hostname(),
        "payload": e.payload,
    })
}

fn hostname() -> String {
    std::env::var("HOSTNAME").or_else(|_| std::env::var("COMPUTERNAME")).unwrap_or_default()
}

pub fn slack_text(e: &EventEnvelope) -> String {
    let k = kind(e);
    let session = e.session_id.as_ref().map(|s| s.as_str().to_owned()).unwrap_or_default();
    let what = match k.as_str() {
        "remediation.limit-reached" => "the agent reached the repair limit; the change was not promoted",
        "candidate.promotion-overridden" => "an unverified change was applied by override",
        "quality-session.interrupted" => "a session was interrupted; its change was not promoted",
        "quality-gate.waived" => "a change passed with waivers",
        "quality-gate.blocked" => "the gate blocked a change",
        "candidate.promoted" => "a verified change was promoted",
        _ => "event",
    };
    format!("QualityAgent: {what} ({k}, session {session})")
}

pub fn body(t: &NotificationTarget, e: &EventEnvelope) -> String {
    match t.format.as_deref() {
        Some("slack") => json!({"text": slack_text(e)}).to_string(),
        _ => envelope(e).to_string(),
    }
}

/// `key` imza anahtarı (`secretEnv` değişkeninin değeri).
fn deliver(t: &NotificationTarget, body: &str, key: Option<&str>) -> Result<(), String> {
    if let Some(path) = t.url.strip_prefix("file://") {
        if let Some(dir) = std::path::Path::new(path).parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(|e| format!("{path}: {e}"))?;
        return writeln!(f, "{body}").map_err(|e| e.to_string());
    }
    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(5))).build().into();
    let mut req = agent.post(&t.url).header("Content-Type", "application/json").header("User-Agent", "qualityagent");
    if let Some(key) = key {
        req = req.header("X-QualityAgent-Signature", format!("sha256={}", crate::evidence::hmac_sha256(key.as_bytes(), body.as_bytes())));
    }
    let res = req.send(body).map_err(|e| e.to_string())?;
    let s = res.status().as_u16();
    if (200..300).contains(&s) { Ok(()) } else { Err(format!("HTTP {s}")) }
}

pub struct Notifier {
    targets: Vec<NotificationTarget>,
}

impl Notifier {
    pub fn new(targets: Vec<NotificationTarget>) -> Self {
        Self { targets }
    }
}

impl qa_orchestrator::EventSink for Notifier {
    fn publish(&self, e: &EventEnvelope) {
        let k = kind(e);
        for t in self.targets.iter().filter(|t| wants(t, &k)) {
            let (t, b) = (t.clone(), body(t, e));
            let key = t.secret_env.as_deref().and_then(|v| std::env::var(v).ok());
            std::thread::spawn(move || {
                if let Err(err) = deliver(&t, &b, key.as_deref()) {
                    tracing::warn!(target = %redact(&t.url), error = %err, "bildirim gönderilemedi");
                }
            });
        }
    }
}

/// Webhook adreslerinde gizli kısım (Slack token'ı, sorgu parametreleri) günlüğe yazılmaz.
fn redact(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => format!("{scheme}://{}/…", rest.split('/').next().unwrap_or("")),
        None => "…".into(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_domain::{EventSource, SessionId};
    use qa_orchestrator::EventSink;

    fn event(t: EventType, payload: Value) -> EventEnvelope {
        let mut e = EventEnvelope::new(t, EventSource { kind: "core".into(), id: "qa".into(), version: None }, payload);
        e.session_id = Some(SessionId("qs_1".into()));
        e
    }

    fn target(url: &str, events: &[&str], format: Option<&str>) -> NotificationTarget {
        NotificationTarget {
            url: url.into(),
            events: events.iter().map(|s| s.to_string()).collect(),
            format: format.map(str::to_owned),
            secret_env: None,
        }
    }

    #[test]
    fn event_selection_and_formats() {
        let waived = event(EventType::GatePassed, json!({"outcome": "WAIVED"}));
        let passed = event(EventType::GatePassed, json!({"outcome": "PASS"}));
        let t = target("https://x", &[], None);
        assert!(wants(&t, &kind(&waived)));
        assert!(!wants(&t, &kind(&passed)), "plain passes are not notified by default");
        assert!(wants(&target("https://x", &["quality-gate.*"], None), &kind(&passed)));
        let v: Value = serde_json::from_str(&body(&t, &waived)).unwrap();
        assert_eq!(
            (v["format"].as_str(), v["type"].as_str(), v["sessionId"].as_str()),
            (Some(FORMAT), Some("quality-gate.waived"), Some("qs_1"))
        );
        let s: Value = serde_json::from_str(&body(&target("https://x", &[], Some("slack")), &waived)).unwrap();
        assert_eq!(s["text"], "QualityAgent: a change passed with waivers (quality-gate.waived, session qs_1)");
        assert_eq!(redact("https://hooks.slack.com/services/T0/B0/secret"), "https://hooks.slack.com/…");
    }

    #[test]
    fn file_targets_receive_json_lines_and_webhooks_are_signed() {
        let d = tempfile::tempdir().unwrap();
        let log = d.path().join("siem/events.jsonl");
        let t = target(&format!("file://{}", log.display()), &["*"], None);
        deliver(&t, &body(&t, &event(EventType::RepairLimitReached, json!({}))), None).unwrap();
        deliver(&t, &body(&t, &event(EventType::PromotionOverridden, json!({}))), None).unwrap();
        let lines: Vec<Value> = std::fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(
            lines.iter().map(|l| l["type"].as_str().unwrap()).collect::<Vec<_>>(),
            ["remediation.limit-reached", "candidate.promotion-overridden"]
        );

        // İmzalı webhook: gövde ve imza başlığı alınır.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/hook", l.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Read};
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut sig, mut len) = (String::new(), 0usize);
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h == "\r\n" {
                    break;
                }
                let lower = h.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("x-qualityagent-signature:") {
                    sig = v.trim().to_owned();
                }
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            let mut s = s;
            s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").unwrap();
            (sig, String::from_utf8(b).unwrap())
        });
        let t = target(&url, &["*"], None);
        let b = body(&t, &event(EventType::GateBlocked, json!({})));
        deliver(&t, &b, Some("k3y")).unwrap();
        let (sig, received) = got.join().unwrap();
        assert_eq!(received, b);
        assert_eq!(sig, format!("sha256={}", crate::evidence::hmac_sha256(b"k3y", b.as_bytes())));
        // Hedefi olmayan gönderici hiçbir şey yapmaz.
        Notifier::new(vec![]).publish(&event(EventType::GateBlocked, json!({})));
    }
}
