//! `qualityagent setup`: çalışma zamanı bağımlılıklarını kurar.
//!
//! - **SonarQube MCP Server** jar'ını `~/.qualityagent/bin/` altına indirir. Bilinen sürümün
//!   SHA-256 değeri bu ikiliye sabitlenmiştir; uzaktaki `.sha256` dosyasına tek başına güvenilmez.
//!   Başka bir sürüm istenirse (`--sonar-mcp-version`) SonarSource'un yayınladığı `.sha256` ile
//!   doğrulanır ve bu durum açıkça bildirilir.
//! - İndirme önce `.part` dosyasına yapılır, hash doğrulandıktan sonra yerine taşınır; dosya zaten
//!   varsa ve hash'i tutuyorsa yeniden indirilmez.
//! - SAST motoru (OpenGrep/Semgrep) kurulmaz: üçüncü taraf bir araçtır; varlığı kontrol edilir ve
//!   kurulum yolu gösterilir.

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Sabitlenmiş SonarQube MCP Server sürümü ve SHA-256 değeri (binaries.sonarsource.com).
pub const SONAR_MCP_VERSION: &str = "1.34.0.5518";
pub const SONAR_MCP_SHA256: &str = "d0acd4ed66e5e7625e8ac5fcf28251cabb6e3641b59d99ac19551b7e672f0170";
const SONAR_MCP_BASE: &str = "https://binaries.sonarsource.com/Distribution/sonarqube-mcp-server";

pub fn jar_name(version: &str) -> String {
    format!("sonarqube-mcp-server-{version}.jar")
}

pub fn sha256_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex(&h.finalize()))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `.sha256` dosyasının ilk alanı (bazı yayınlar `<hash>  <dosya>` biçimindedir).
pub fn parse_sha256(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit())).then_some(h)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(300))).build().into()
}

/// `url` içeriğini `dest` dosyasına `.part` üzerinden indirir ve `expected` hash'i ile doğrular.
pub fn download_verified(url: &str, dest: &Path, expected: &str) -> Result<()> {
    let part = dest.with_extension("jar.part");
    let mut resp = agent().get(url).call().with_context(|| format!("download {url}"))?;
    let mut reader = resp.body_mut().with_config().limit(512 * 1024 * 1024).reader();
    let mut out = std::fs::File::create(&part).with_context(|| format!("create {}", part.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    out.sync_all()?;
    drop(out);
    let got = hex(&h.finalize());
    if got != expected {
        let _ = std::fs::remove_file(&part);
        bail!("SHA-256 mismatch for {url}: expected {expected}, got {got}; the file was discarded");
    }
    std::fs::rename(&part, dest)?;
    Ok(())
}

pub enum JarState {
    AlreadyInstalled(PathBuf),
    Installed(PathBuf),
}

/// MCP Server jar'ını kurar. `version` verilmezse sabitlenmiş sürüm kullanılır.
pub fn install_sonar_mcp(home: &Path, version: Option<&str>) -> Result<JarState> {
    let version = version.unwrap_or(SONAR_MCP_VERSION);
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin)?;
    let dest = bin.join(jar_name(version));
    let url = format!("{SONAR_MCP_BASE}/{}", jar_name(version));
    let expected = if version == SONAR_MCP_VERSION {
        SONAR_MCP_SHA256.to_owned()
    } else {
        let text =
            agent().get(&format!("{url}.sha256")).call().with_context(|| format!("download {url}.sha256"))?.body_mut().read_to_string()?;
        let h = parse_sha256(&text).with_context(|| format!("{url}.sha256 is not a SHA-256 value"))?;
        eprintln!("! {version} is not the pinned version; verifying against SonarSource's published SHA-256 ({h})");
        h
    };
    if dest.is_file() {
        if sha256_file(&dest)? == expected {
            return Ok(JarState::AlreadyInstalled(dest));
        }
        eprintln!("! {} does not match the expected SHA-256; downloading it again", dest.display());
    }
    download_verified(&url, &dest, &expected)?;
    Ok(JarState::Installed(dest))
}

pub fn run(home: &Path, sonar_mcp_version: Option<&str>) -> Result<()> {
    match install_sonar_mcp(home, sonar_mcp_version)? {
        JarState::AlreadyInstalled(p) => println!("✔ sonarqube mcp server  {} (SHA-256 verified, already installed)", p.display()),
        JarState::Installed(p) => println!("✔ sonarqube mcp server  {} (downloaded, SHA-256 verified)", p.display()),
    }
    match crate::doctor::java_version() {
        Some(v) => println!("✔ java                  {v}"),
        None => println!("! java                  not found: the MCP server needs Java 21 (or configure Docker in config.yaml)"),
    }
    println!("✔ secret detection      built in");
    let sast = qa_provider_sast::SastConfig { home: Some(home.to_owned()), ..Default::default() };
    match qa_provider_sast::find_engine(&sast) {
        Some((bin, tool)) => println!("✔ sast engine           {tool}: {}", bin.display()),
        None => println!(
            "! sast engine           not installed (optional; required by the strict-enterprise profile)\n\
             \x20                       install with `pipx install semgrep`, or put an OpenGrep binary at {}",
            home.join("bin/opengrep").display()
        ),
    }
    println!("\nNext: run `qualityagent doctor` inside your repository.");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn sha256_file_and_parse() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x");
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(
            parse_sha256("BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD  x.jar\n").as_deref(),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        assert_eq!(parse_sha256("<html>not found</html>"), None);
    }

    /// Tek isteğe `body` ile cevap veren yerel HTTP sunucusu.
    fn serve_once(body: &'static [u8]) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut req = [0u8; 1024];
            let _ = s.read(&mut req);
            let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            s.write_all(head.as_bytes()).unwrap();
            s.write_all(body).unwrap();
        });
        format!("http://{addr}/x.jar")
    }

    #[test]
    fn download_is_kept_only_when_the_hash_matches() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("x.jar");
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

        let err = download_verified(&serve_once(b"evil"), &dest, abc).unwrap_err();
        assert!(err.to_string().contains("SHA-256 mismatch"), "{err}");
        assert!(!dest.exists() && !dest.with_extension("jar.part").exists(), "doğrulanmayan dosya silinir");

        download_verified(&serve_once(b"abc"), &dest, abc).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"abc");
    }
}
