//! Registry sorgusu: paket yayımlanmış mı, ilk yayımı ne zaman. Kurum aynası adresleri
//! `registries` ile verilir. Ağ hatası "yok" sayılmaz: çağıran analizi tamamlanmamış sayar.

use crate::manifest::Ecosystem;
use std::time::Duration;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    /// Yayımlanmış; biliniyorsa ilk yayım zamanı.
    Published(Option<OffsetDateTime>),
    NotFound,
}

pub fn default_base(eco: Ecosystem) -> &'static str {
    match eco {
        Ecosystem::Npm => "https://registry.npmjs.org",
        Ecosystem::PyPi => "https://pypi.org/pypi",
        Ecosystem::Crates => "https://crates.io/api/v1/crates",
        Ecosystem::Go => "https://proxy.golang.org",
    }
}

/// Go modül yolu kaçışı: büyük harf → `!` + küçük harf.
fn go_escape(m: &str) -> String {
    let mut out = String::new();
    for c in m.chars() {
        if c.is_ascii_uppercase() {
            out.push('!');
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

pub fn url(eco: Ecosystem, base: &str, name: &str) -> String {
    let base = base.trim_end_matches('/');
    match eco {
        Ecosystem::Npm => format!("{base}/{}", name.replace('/', "%2f")),
        Ecosystem::PyPi => format!("{base}/{name}/json"),
        Ecosystem::Crates => format!("{base}/{name}"),
        Ecosystem::Go => format!("{base}/{}/@v/list", go_escape(name)),
    }
}

fn parse_time(s: &str) -> Option<OffsetDateTime> {
    OffsetDateTime::parse(s, &Rfc3339).ok().or_else(|| OffsetDateTime::parse(&format!("{s}Z"), &Rfc3339).ok())
}

/// Registry yanıtından ilk yayım zamanı.
pub fn first_published(eco: Ecosystem, body: &str) -> Option<OffsetDateTime> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    match eco {
        Ecosystem::Npm => v["time"]["created"].as_str().and_then(parse_time),
        Ecosystem::Crates => v["crate"]["created_at"].as_str().and_then(parse_time),
        Ecosystem::PyPi => v["releases"]
            .as_object()?
            .values()
            .filter_map(|files| files.as_array())
            .flatten()
            .filter_map(|f| f["upload_time_iso_8601"].as_str().or(f["upload_time"].as_str()).and_then(parse_time))
            .min(),
        Ecosystem::Go => None,
    }
}

pub fn lookup(eco: Ecosystem, base: &str, name: &str, timeout: Duration) -> Result<Lookup, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into();
    let u = url(eco, base, name);
    let mut res = agent
        .get(&u)
        .header("User-Agent", concat!("qualityagent-dependency-policy/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("{u}: {e}"))?;
    match res.status().as_u16() {
        404 | 410 => Ok(Lookup::NotFound),
        200 => {
            let body = res.body_mut().read_to_string().map_err(|e| format!("{u}: {e}"))?;
            // Go proxy'si sürümü olmayan modül için boş liste döndürebilir.
            if eco == Ecosystem::Go && body.trim().is_empty() {
                return Ok(Lookup::NotFound);
            }
            Ok(Lookup::Published(first_published(eco, &body)))
        }
        s => Err(format!("{u}: HTTP {s}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_first_publish_times() {
        assert_eq!(url(Ecosystem::Npm, "https://r/", "@acme/x"), "https://r/@acme%2fx");
        assert_eq!(url(Ecosystem::Go, "https://p", "github.com/Masterminds/semver"), "https://p/github.com/!masterminds/semver/@v/list");
        let pypi = r#"{"releases":{"1.0":[{"upload_time_iso_8601":"2024-03-01T10:00:00.000000Z"}],"0.1":[{"upload_time":"2020-01-02T03:04:05"}],"2.0":[]}}"#;
        assert_eq!(first_published(Ecosystem::PyPi, pypi).map(|t| t.year()), Some(2020));
        assert_eq!(first_published(Ecosystem::Npm, r#"{"time":{"created":"2012-04-23T16:37:11.912Z"}}"#).map(|t| t.year()), Some(2012));
        assert_eq!(
            first_published(Ecosystem::Crates, r#"{"crate":{"created_at":"2015-05-03T05:59:57.471000+00:00"}}"#).map(|t| t.year()),
            Some(2015)
        );
    }
}
