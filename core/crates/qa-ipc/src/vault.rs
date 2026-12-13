//! HashiCorp Vault'tan gizli değer okuma (platform Faz 5 "vault entegrasyonu").
//!
//! İki kullanım:
//!
//! - **Referans**: bir ortam değişkeninin değeri `vault:<yol>#<alan>` ise değer Vault'tan okunur,
//!   ör. `SONARQUBE_TOKEN=vault:secret/data/qualityagent#sonar`.
//! - **Varsayılan yol**: `QUALITYAGENT_VAULT_PATH` tanımlıysa ortamda ve anahtar zincirinde
//!   bulunmayan bir değer o yoldaki aynı adlı alandan okunur
//!   (`QUALITYAGENT_VAULT_PATH=secret/data/qualityagent` → alan `SONARQUBE_TOKEN`).
//!
//! Adres `VAULT_ADDR`, token `VAULT_TOKEN` ya da `~/.vault-token` (Vault CLI'ın girişi), isteğe bağlı
//! `VAULT_NAMESPACE`. KV v2 (`data.data.<alan>`) ve KV v1 (`data.<alan>`) okunur. Değerler süreç
//! içinde önbelleğe alınır; diske yazılmaz.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

pub const PREFIX: &str = "vault:";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VaultEnv {
    pub addr: String,
    pub token: String,
    pub namespace: Option<String>,
}

impl VaultEnv {
    /// Ortamdan; adres ya da token yoksa `None`.
    pub fn from_env() -> Option<Self> {
        let addr = std::env::var("VAULT_ADDR").ok().filter(|a| !a.is_empty())?;
        let token = std::env::var("VAULT_TOKEN").ok().filter(|t| !t.is_empty()).or_else(|| {
            let home = std::env::var_os("HOME")?;
            std::fs::read_to_string(std::path::Path::new(&home).join(".vault-token")).ok().map(|t| t.trim().to_owned())
        })?;
        Some(Self { addr, token, namespace: std::env::var("VAULT_NAMESPACE").ok().filter(|n| !n.is_empty()) })
    }
}

/// `vault:<yol>#<alan>` → (yol, alan).
pub fn parse_ref(v: &str) -> Option<(String, String)> {
    let r = v.strip_prefix(PREFIX)?;
    let (path, field) = r.rsplit_once('#')?;
    let path = path.trim_matches('/');
    (!path.is_empty() && !field.is_empty()).then(|| (path.to_owned(), field.to_owned()))
}

fn cache() -> &'static Mutex<HashMap<String, serde_json::Value>> {
    static C: OnceLock<Mutex<HashMap<String, serde_json::Value>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Bir KV yolunun verisi (`data`); KV v2'de iç `data`.
pub fn read_path(env: &VaultEnv, path: &str) -> Result<serde_json::Value, String> {
    let key = format!("{}|{path}", env.addr);
    if let Some(v) = cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Ok(v);
    }
    let url = format!("{}/v1/{}", env.addr.trim_end_matches('/'), path.trim_matches('/'));
    let agent: ureq::Agent =
        ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(10))).build().into();
    let mut req = agent.get(&url).header("X-Vault-Token", &env.token);
    if let Some(ns) = &env.namespace {
        req = req.header("X-Vault-Namespace", ns);
    }
    let mut resp = req.call().map_err(|e| format!("vault {url}: {e}"))?;
    let status = resp.status().as_u16();
    let body: serde_json::Value = resp.body_mut().read_json().map_err(|e| format!("vault {url}: invalid response ({status}): {e}"))?;
    if status != 200 {
        let errs =
            body["errors"].as_array().map(|a| a.iter().filter_map(|e| e.as_str()).collect::<Vec<_>>().join("; ")).unwrap_or_default();
        return Err(format!("vault {url}: HTTP {status} {errs}"));
    }
    let data = &body["data"];
    // KV v2: data.data + data.metadata; KV v1: data.
    let v = if data.get("metadata").is_some() && data["data"].is_object() { data["data"].clone() } else { data.clone() };
    if let Ok(mut c) = cache().lock() {
        c.insert(key, v.clone());
    }
    Ok(v)
}

pub fn read_field(env: &VaultEnv, path: &str, field: &str) -> Result<String, String> {
    let data = read_path(env, path)?;
    match &data[field] {
        serde_json::Value::String(s) if !s.is_empty() => Ok(s.clone()),
        serde_json::Value::Null => Err(format!("vault {path}: field {field} not found")),
        other => Ok(other.to_string()),
    }
}

/// Ortam değişkeninin değeri bir Vault referansıysa çözer.
pub fn resolve(value: &str) -> Option<Result<String, String>> {
    let (path, field) = parse_ref(value)?;
    Some(match VaultEnv::from_env() {
        Some(env) => read_field(&env, &path, &field),
        None => Err("vault reference but VAULT_ADDR / VAULT_TOKEN are not set".into()),
    })
}

/// `QUALITYAGENT_VAULT_PATH` yolundaki `name` alanı.
pub fn default_lookup(name: &str) -> Option<String> {
    let path = std::env::var("QUALITYAGENT_VAULT_PATH").ok().filter(|p| !p.is_empty())?;
    let env = VaultEnv::from_env()?;
    match read_field(&env, &path, name) {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("qualityagent: {e}");
            None
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// Tek istek yanıtlayan sahte Vault; gelen token ve yol döner.
    fn fake_vault(status: u16, body: &'static str) -> (String, std::thread::JoinHandle<(String, String)>) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = format!("http://{}", l.local_addr().unwrap());
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut token = String::new();
            loop {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                if l.trim().is_empty() {
                    break;
                }
                if let Some(t) = l.to_ascii_lowercase().strip_prefix("x-vault-token:") {
                    token = t.trim().to_owned();
                }
            }
            write!(
                s,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            (first.split_whitespace().nth(1).unwrap_or("").to_owned(), token)
        });
        (addr, h)
    }

    #[test]
    fn references_parse() {
        assert_eq!(parse_ref("vault:secret/data/qa#sonar"), Some(("secret/data/qa".into(), "sonar".into())));
        assert_eq!(parse_ref("vault:/kv/app/#k"), Some(("kv/app".into(), "k".into())));
        assert_eq!(parse_ref("plain-token"), None);
        assert_eq!(parse_ref("vault:no-field"), None);
    }

    #[test]
    fn reads_kv_v2_and_v1() {
        let (addr, h) = fake_vault(200, r#"{"data":{"data":{"sonar":"squ_abc"},"metadata":{"version":3}}}"#);
        let env = VaultEnv { addr, token: "hvs.t1".into(), namespace: None };
        assert_eq!(read_field(&env, "secret/data/qa-v2", "sonar").unwrap(), "squ_abc");
        assert_eq!(h.join().unwrap(), ("/v1/secret/data/qa-v2".into(), "hvs.t1".into()));
        let (addr, _h) = fake_vault(200, r#"{"data":{"llm":"sk-1"}}"#);
        let env = VaultEnv { addr, token: "t".into(), namespace: None };
        assert_eq!(read_field(&env, "kv/qa-v1", "llm").unwrap(), "sk-1");
        assert!(read_field(&env, "kv/qa-v1", "missing").unwrap_err().contains("not found"), "önbellekten okunur");
    }

    #[test]
    fn errors_are_reported_not_empty_values() {
        let (addr, _h) = fake_vault(403, r#"{"errors":["permission denied"]}"#);
        let env = VaultEnv { addr, token: "bad".into(), namespace: None };
        let e = read_field(&env, "secret/data/denied", "x").unwrap_err();
        assert!(e.contains("403") && e.contains("permission denied"), "{e}");
    }
}
