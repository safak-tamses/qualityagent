//! SonarQube for IDE yerel port keşfi (MVP §5.2). IDE eklentisi 64120–64130
//! aralığında bir yerel HTTP sunucusu açar; `GET /sonarlint/api/status` IDE adını
//! ve açıklamasını (çoğunlukla workspace adı) döndürür. Birden fazla pencere
//! açıksa workspace adıyla eşleşen port seçilir; eşleşme yoksa belirsizlik
//! "Unknown" olarak raporlanır ve otomatik seçim yapılmaz.

use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const PORT_RANGE: std::ops::RangeInclusive<u16> = 64120..=64130;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdeInstance {
    pub port: u16,
    pub ide_name: Option<String>,
    pub description: Option<String>,
}

async fn probe(port: u16) -> Option<IdeInstance> {
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        let req = format!(
            "GET /sonarlint/api/status HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://localhost\r\nConnection: close\r\n\r\n"
        );
        s.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.ok()?;
        let text = String::from_utf8_lossy(&buf);
        let body = text.split("\r\n\r\n").nth(1).unwrap_or("");
        let v: serde_json::Value = serde_json::from_str(body.trim()).unwrap_or_default();
        Some(IdeInstance {
            port,
            ide_name: v.get("ideName").and_then(|x| x.as_str()).map(str::to_owned),
            description: v.get("description").and_then(|x| x.as_str()).map(str::to_owned),
        })
    };
    tokio::time::timeout(Duration::from_millis(400), fut).await.ok().flatten()
}

/// Bu IDE penceresi dosyayı kendi workspace'inde tanıyor mu? Köprü, pencerenin
/// workspace klasörleri dışındaki dosyalar için 500 ("No files belong to any configured
/// scope") döner; gerçek ortamda `description` boş geldiği için pencere bu yolla bulunur.
pub async fn accepts_file(port: u16, abs_path: &str, timeout: Duration) -> bool {
    let fut = async {
        let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.ok()?;
        let body = serde_json::json!({ "fileAbsolutePaths": [abs_path] }).to_string();
        let req = format!(
            "POST /sonarlint/api/analysis/files HTTP/1.1\r\nHost: localhost:{port}\r\nOrigin: http://localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.ok()?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.ok()?;
        let text = String::from_utf8_lossy(&buf);
        Some(text.starts_with("HTTP/1.1 200") || text.starts_with("HTTP/1.0 200"))
    };
    tokio::time::timeout(timeout, fut).await.ok().flatten().unwrap_or(false)
}

/// Bu porttaki SonarQube for IDE köprüsü hâlâ yanıt veriyor mu? (Pencere kapanınca port boşalır.)
pub async fn is_alive(port: u16) -> bool {
    probe(port).await.is_some()
}

pub async fn discover() -> Vec<IdeInstance> {
    let mut set = tokio::task::JoinSet::new();
    for p in PORT_RANGE {
        set.spawn(probe(p));
    }
    let mut out: Vec<IdeInstance> = set.join_all().await.into_iter().flatten().collect();
    out.sort_by_key(|i| i.port);
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortChoice {
    Chosen(IdeInstance),
    None,
    /// Birden fazla IDE açık ve hiçbiri workspace ile eşleşmiyor.
    Ambiguous(Vec<IdeInstance>),
}

/// `workspace_name`: repo klasör adı. Tek instance varsa doğrudan seçilir.
pub fn choose(instances: &[IdeInstance], workspace_name: Option<&str>) -> PortChoice {
    match instances {
        [] => PortChoice::None,
        [one] => PortChoice::Chosen(one.clone()),
        many => {
            let hits: Vec<&IdeInstance> = match workspace_name {
                Some(w) => many.iter().filter(|i| i.description.as_deref().is_some_and(|d| d.contains(w))).collect(),
                None => vec![],
            };
            match hits.as_slice() {
                [one] => PortChoice::Chosen((*one).clone()),
                _ => PortChoice::Ambiguous(many.to_vec()),
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn i(port: u16, d: &str) -> IdeInstance {
        IdeInstance { port, ide_name: Some("Visual Studio Code".into()), description: Some(d.into()) }
    }

    #[test]
    fn chooses_by_workspace_name() {
        assert_eq!(choose(&[], Some("x")), PortChoice::None);
        assert_eq!(choose(&[i(64120, "a")], Some("x")), PortChoice::Chosen(i(64120, "a")));
        let many = [i(64120, "billing-api"), i(64121, "web-ui")];
        assert_eq!(choose(&many, Some("web-ui")), PortChoice::Chosen(i(64121, "web-ui")));
        assert!(matches!(choose(&many, Some("other")), PortChoice::Ambiguous(_)));
    }
}
