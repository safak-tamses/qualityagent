//! IDE buffer ↔ disk senkron el sıkışması.
//!
//! SonarQube for IDE açık belgelerin editör BUFFER'ını analiz eder (Phase 0, Adım 1c). Agent dosyayı
//! diske yazdıktan sonra IDE açık belgeyi birkaç yüz milisaniye içinde yeniden yükler; analiz bu
//! pencereye denk gelirse ESKİ içerik analiz edilir. Phase 0 connected-mode testinde (2026-12-09)
//! düzeltilmiş dosya için eski içeriğin bulgusu döndü (yanlış FAIL). Tersi yanlış PASS'tir
//! (fail-open): temiz buffer, kötü disk.
//!
//! Çözüm: analizden önce provider dosyanın disk hash'iyle bir istek yayınlar
//! (`/v1/ide/sync`); dosya kendi workspace'inde olan QualityAgent IDE eklentisi, açık belge varsa
//! buffer'ın diskle aynı olup olmadığını bildirir (`/v1/ide/sync-acks`). Analiz yalnızca aynı hash
//! için "in sync" onayı geldikten sonra yapılır; gelmezse dosya analiz edilmemiş sayılır (UNKNOWN).
//!
//! El sıkışması yalnızca dosya, son birkaç saniyede yoklama yapan bir IDE eklentisinin workspace'i
//! içindeyse uygulanır. Eklentisi olmayan kurulumlarda davranış değişmez.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Bir eklentinin "canlı" sayılması için son yoklamadan bu yana geçebilecek en uzun süre.
const CLIENT_TTL: Duration = Duration::from_secs(5);
/// Onay bekleme aralığı.
const POLL: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    pub path: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncAck {
    pub path: String,
    pub sha256: String,
    pub in_sync: bool,
}

#[derive(Default)]
struct State {
    requests: BTreeMap<String, String>,
    acks: HashMap<String, (String, bool)>,
    clients: HashMap<String, (Vec<PathBuf>, Instant)>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Eklenti yoklaması: istemcinin workspace köklerini kaydeder (canlılık) ve bekleyen istekleri döner.
pub fn poll(client: &str, roots: &[String]) -> Vec<SyncRequest> {
    let mut s = state();
    s.clients.insert(client.to_owned(), (roots.iter().map(PathBuf::from).collect(), Instant::now()));
    s.requests.iter().map(|(p, h)| SyncRequest { path: p.clone(), sha256: h.clone() }).collect()
}

pub fn ack(a: &SyncAck) {
    let mut s = state();
    if s.requests.get(&a.path) == Some(&a.sha256) {
        s.acks.insert(a.path.clone(), (a.sha256.clone(), a.in_sync));
    }
}

/// Dosyayı workspace'inde tutan canlı bir IDE eklentisi var mı?
fn owner_live(abs: &Path) -> bool {
    let s = state();
    s.clients.values().any(|(roots, at)| at.elapsed() <= CLIENT_TTL && roots.iter().any(|r| abs.starts_with(r)))
}

pub fn file_sha256(abs: &Path) -> Option<String> {
    std::fs::read(abs).ok().map(|b| hex::encode(Sha256::digest(&b)))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Dosyanın sahibi canlı bir eklenti yok: el sıkışması uygulanmaz.
    NotRequired,
    InSync,
    /// Süre doldu: buffer diskle aynı değil (kirli / henüz yeniden yüklenmemiş) ya da onay gelmedi.
    NotInSync,
}

/// Buffer'ın verilen disk hash'iyle aynı olduğunun onayını bekler.
pub async fn await_in_sync(abs: &Path, sha256: &str, timeout: Duration) -> Outcome {
    if !owner_live(abs) {
        return Outcome::NotRequired;
    }
    let key = abs.to_string_lossy().into_owned();
    {
        let mut s = state();
        s.acks.remove(&key);
        s.requests.insert(key.clone(), sha256.to_owned());
    }
    let started = Instant::now();
    let outcome = loop {
        if state().acks.get(&key).is_some_and(|(h, ok)| *ok && h == sha256) {
            break Outcome::InSync;
        }
        if started.elapsed() >= timeout {
            break Outcome::NotInSync;
        }
        tokio::time::sleep(POLL).await;
    };
    tracing::debug!(path = %key, ?outcome, waited_ms = started.elapsed().as_millis() as u64, "IDE buffer sync");
    let mut s = state();
    if s.requests.get(&key).map(String::as_str) == Some(sha256) {
        s.requests.remove(&key);
    }
    s.acks.remove(&key);
    outcome
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn no_live_client_means_not_required() {
        let p = Path::new("/nowhere/qa-sync-test/a.js");
        assert_eq!(await_in_sync(p, "x", Duration::from_millis(50)).await, Outcome::NotRequired);
    }

    #[tokio::test]
    async fn waits_for_matching_in_sync_ack() {
        let root = "/tmp/qa-sync-test-ok".to_string();
        poll("c-ok", std::slice::from_ref(&root));
        let p = PathBuf::from(format!("{root}/a.js"));
        let key = p.to_string_lossy().into_owned();
        let k2 = key.clone();
        let acker = tokio::spawn(async move {
            // Önce bayat buffer, sonra eski hash, sonra doğru onay.
            loop {
                let reqs = poll("c-ok", &["/tmp/qa-sync-test-ok".to_string()]);
                if let Some(r) = reqs.iter().find(|r| r.path == k2) {
                    ack(&SyncAck { path: k2.clone(), sha256: r.sha256.clone(), in_sync: false });
                    ack(&SyncAck { path: k2.clone(), sha256: "old".into(), in_sync: true });
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    ack(&SyncAck { path: k2.clone(), sha256: r.sha256.clone(), in_sync: true });
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        assert_eq!(await_in_sync(&p, "h1", Duration::from_secs(5)).await, Outcome::InSync);
        acker.await.unwrap();
        assert!(!state().requests.contains_key(&key), "istek temizlenmeli");
    }

    #[tokio::test]
    async fn stale_buffer_times_out() {
        let root = "/tmp/qa-sync-test-stale".to_string();
        poll("c-stale", std::slice::from_ref(&root));
        let p = PathBuf::from(format!("{root}/a.js"));
        let key = p.to_string_lossy().into_owned();
        let k2 = key.clone();
        let acker = tokio::spawn(async move {
            for _ in 0..20 {
                if let Some(r) = poll("c-stale", &["/tmp/qa-sync-test-stale".to_string()]).iter().find(|r| r.path == k2) {
                    ack(&SyncAck { path: k2.clone(), sha256: r.sha256.clone(), in_sync: false });
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        assert_eq!(await_in_sync(&p, "h2", Duration::from_millis(300)).await, Outcome::NotInSync);
        acker.await.unwrap();
    }
}
