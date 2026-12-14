//! İmzalı doğrulayıcı plugin'leri (platform Faz 8).
//!
//! Bir plugin, `qualityagent-provider/v1` sözleşmesini konuşan bir program ve bir manifest'tir:
//!
//! ```text
//! acme-lint/
//!   qualityagent-plugin.json   ad, sürüm, komut, izinler, her dosyanın SHA-256'sı
//!   qualityagent-plugin.sig    manifest'in Ed25519 imzası ve imzalayan anahtar
//!   bin/lint …
//! ```
//!
//! - **İmza:** yalnızca güvenilen anahtarlarla (`trustedPluginKeys`) imzalanmış ve dosyaları
//!   manifest'le birebir aynı olan plugin çalışır. Doğrulama kurulumda ve her yüklemede yapılır.
//! - **Sandbox:** plugin, manifest'te istediği izinlerle çalışır. Ağ kapalıdır, depoya yazamaz
//!   (yalnızca geçici dizinler ve `writePaths`), ortamı temizlenir (yalnızca `env`'deki değişkenler).
//!   macOS'ta `sandbox-exec`, Linux'ta `bwrap` kullanılır; sandbox yoksa plugin çalışmaz.
//! - **Dağıtım:** `pack` tek dosyalık bir paket (`.qaplugin.json`) üretir. Registry, paketlerin
//!   adres ve SHA-256'larını listeleyen bir JSON dizinidir.
//! - **Uyumluluk:** [`conformance`] bir plugin'i sözleşmeye karşı dener.

pub mod conformance;

use anyhow::{Context, Result, bail};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const MANIFEST: &str = "qualityagent-plugin.json";
pub const SIGNATURE: &str = "qualityagent-plugin.sig";
pub const PROTOCOL: &str = "qualityagent-provider/v1";
const KEY_PREFIX: &str = "ed25519:";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Permissions {
    /// Ağ erişimi (varsayılan kapalı).
    #[serde(default)]
    pub network: bool,
    /// Plugin'in yazabileceği depo içi yollar (köke göre), ör. `.cache/acme`.
    #[serde(default)]
    pub write_paths: Vec<String>,
    /// Plugin'e geçirilecek ortam değişkenleri (adları). Geri kalan ortam temizlenir.
    #[serde(default)]
    pub env: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub protocol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Program ve argümanlar; `./` ile başlayan parçalar plugin dizinine göredir.
    pub command: Vec<String>,
    #[serde(default)]
    pub permissions: Permissions,
    /// Plugin dosyaları (manifest ve imza hariç) ve SHA-256'ları.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub key: String,
    pub signature: String,
}

impl Manifest {
    fn signed_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    fn validate(&self) -> Result<()> {
        let ok = |s: &str| {
            !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !s.starts_with('.')
        };
        if !ok(&self.name) || !ok(&self.version) {
            bail!("plugin name and version must be 1-64 characters of letters, digits, '-', '_' or '.'");
        }
        if self.protocol != PROTOCOL {
            bail!("plugin protocol {} is not supported (expected {PROTOCOL})", self.protocol);
        }
        if self.command.is_empty() {
            bail!("plugin command is empty");
        }
        for w in &self.permissions.write_paths {
            if Path::new(w).is_absolute() || w.split(['/', '\\']).any(|p| p == "..") {
                bail!("writePaths entry {w} must be a relative path inside the repository");
            }
        }
        Ok(())
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}

/// Yeni Ed25519 anahtarı: (PKCS#8 özel anahtar, hex), (açık anahtar, `ed25519:<hex>`).
pub fn keygen() -> Result<(String, String)> {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).map_err(|_| anyhow::anyhow!("key generation failed"))?;
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).map_err(|_| anyhow::anyhow!("key generation failed"))?;
    Ok((hex::encode(pkcs8.as_ref()), format!("{KEY_PREFIX}{}", hex::encode(kp.public_key().as_ref()))))
}

fn key_pair(private_hex: &str) -> Result<Ed25519KeyPair> {
    let der = hex::decode(private_hex.trim()).context("private key is not hex")?;
    Ed25519KeyPair::from_pkcs8(&der).map_err(|_| anyhow::anyhow!("private key is not an Ed25519 PKCS#8 key"))
}

/// Plugin dosyaları (manifest ve imza hariç), göreli ve `/` ayraçlı, sıralı.
fn walk(dir: &Path) -> Result<BTreeMap<String, String>> {
    fn rec(base: &Path, d: &Path, out: &mut BTreeMap<String, String>) -> Result<()> {
        for e in std::fs::read_dir(d).with_context(|| d.display().to_string())? {
            let e = e?;
            let p = e.path();
            let ft = e.file_type()?;
            if ft.is_symlink() {
                bail!("plugin contains a symbolic link: {}", p.display());
            }
            if ft.is_dir() {
                rec(base, &p, out)?;
                continue;
            }
            let rel = p.strip_prefix(base)?.to_string_lossy().replace('\\', "/");
            if rel == MANIFEST || rel == SIGNATURE {
                continue;
            }
            out.insert(rel, sha256_hex(&std::fs::read(&p)?));
        }
        Ok(())
    }
    let mut out = BTreeMap::new();
    rec(dir, dir, &mut out)?;
    Ok(out)
}

fn read_manifest(dir: &Path) -> Result<Manifest> {
    let text = std::fs::read(dir.join(MANIFEST)).with_context(|| format!("{} not found in {}", MANIFEST, dir.display()))?;
    serde_json::from_slice(&text).with_context(|| format!("invalid {MANIFEST}"))
}

/// Bir mesajı imzalar: (açık anahtar `ed25519:<hex>`, ham imza). Plugin dışında da kullanılır
/// (ör. artifact kanıtları).
pub fn sign_bytes(private_hex: &str, msg: &[u8]) -> Result<(String, Vec<u8>)> {
    let kp = key_pair(private_hex)?;
    Ok((format!("{KEY_PREFIX}{}", hex::encode(kp.public_key().as_ref())), kp.sign(msg).as_ref().to_vec()))
}

/// `key` güvenilen anahtarlardan biriyse ve imza geçerliyse `Ok`.
pub fn verify_bytes(key: &str, msg: &[u8], sig: &[u8], trusted: &[String]) -> Result<()> {
    if trusted.is_empty() {
        bail!("no trusted keys are configured");
    }
    if !trusted.iter().any(|k| k.trim() == key) {
        bail!("signed by {key}, which is not a trusted key");
    }
    let pk = hex::decode(key.strip_prefix(KEY_PREFIX).context("unknown key type")?)?;
    UnparsedPublicKey::new(&ED25519, pk).verify(msg, sig).map_err(|_| anyhow::anyhow!("signature is invalid"))
}

/// Dosya özetlerini manifest'e yazar ve imzalar.
pub fn sign(dir: &Path, private_hex: &str) -> Result<Manifest> {
    let mut m = read_manifest(dir)?;
    m.validate()?;
    m.files = walk(dir)?;
    let kp = key_pair(private_hex)?;
    std::fs::write(dir.join(MANIFEST), serde_json::to_string_pretty(&m)? + "\n")?;
    let sig = Signature {
        key: format!("{KEY_PREFIX}{}", hex::encode(kp.public_key().as_ref())),
        signature: hex::encode(kp.sign(&m.signed_bytes()?).as_ref()),
    };
    std::fs::write(dir.join(SIGNATURE), serde_json::to_string_pretty(&sig)? + "\n")?;
    Ok(m)
}

fn check_signature(m: &Manifest, sig: &Signature, trusted: &[String]) -> Result<()> {
    if trusted.is_empty() {
        bail!("no trusted plugin keys are configured (trustedPluginKeys)");
    }
    if !trusted.iter().any(|k| k.trim() == sig.key) {
        bail!("plugin {} is signed by {}, which is not a trusted key", m.name, sig.key);
    }
    let pk = hex::decode(sig.key.strip_prefix(KEY_PREFIX).context("unknown key type")?)?;
    let s = hex::decode(&sig.signature)?;
    UnparsedPublicKey::new(&ED25519, pk)
        .verify(&m.signed_bytes()?, &s)
        .map_err(|_| anyhow::anyhow!("plugin {} signature is invalid", m.name))
}

/// İmzayı ve dosyaları doğrular.
pub fn verify(dir: &Path, trusted: &[String]) -> Result<Manifest> {
    let m = read_manifest(dir)?;
    m.validate()?;
    let sig: Signature =
        serde_json::from_slice(&std::fs::read(dir.join(SIGNATURE)).with_context(|| format!("plugin {} is not signed", m.name))?)?;
    check_signature(&m, &sig, trusted)?;
    let actual = walk(dir)?;
    if actual != m.files {
        let changed: Vec<&String> = actual.keys().chain(m.files.keys()).filter(|k| actual.get(*k) != m.files.get(*k)).collect();
        bail!(
            "plugin {} files do not match its signed manifest: {:?}",
            m.name,
            changed.into_iter().collect::<std::collections::BTreeSet<_>>()
        );
    }
    Ok(m)
}

/// Tek dosyalık paket.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bundle {
    pub format: String,
    pub manifest: Manifest,
    pub signature: Signature,
    /// Göreli yol → içerik (hex).
    pub files: BTreeMap<String, String>,
}

const BUNDLE_FORMAT: &str = "qualityagent-plugin-bundle/v1";

pub fn pack(dir: &Path, trusted: &[String]) -> Result<Bundle> {
    let manifest = verify(dir, trusted)?;
    let signature: Signature = serde_json::from_slice(&std::fs::read(dir.join(SIGNATURE))?)?;
    let mut files = BTreeMap::new();
    for f in manifest.files.keys() {
        files.insert(f.clone(), hex::encode(std::fs::read(dir.join(f))?));
    }
    Ok(Bundle { format: BUNDLE_FORMAT.into(), manifest, signature, files })
}

/// Paketi doğrulayıp `plugins_dir/<ad>/` altına kurar (aynı adın önceki sürümünün yerine).
pub fn install_bundle(b: &Bundle, plugins_dir: &Path, trusted: &[String]) -> Result<Manifest> {
    if b.format != BUNDLE_FORMAT {
        bail!("unsupported bundle format {}", b.format);
    }
    b.manifest.validate()?;
    check_signature(&b.manifest, &b.signature, trusted)?;
    std::fs::create_dir_all(plugins_dir)?;
    let tmp = plugins_dir.join(format!(".{}.tmp-{}", b.manifest.name, std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    for (rel, content) in &b.files {
        if Path::new(rel).is_absolute() || rel.split('/').any(|p| p == ".." || p.is_empty()) {
            bail!("bundle contains an unsafe path {rel}");
        }
        let p = tmp.join(rel);
        std::fs::create_dir_all(p.parent().context("path")?)?;
        std::fs::write(&p, hex::decode(content)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Komutun kendisi ve `bin/` altındakiler çalıştırılabilir.
            let exec = b.manifest.command.iter().any(|c| c.trim_start_matches("./") == rel) || rel.starts_with("bin/");
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(if exec { 0o755 } else { 0o644 }))?;
        }
    }
    std::fs::write(tmp.join(MANIFEST), serde_json::to_string_pretty(&b.manifest)? + "\n")?;
    std::fs::write(tmp.join(SIGNATURE), serde_json::to_string_pretty(&b.signature)? + "\n")?;
    let m = verify(&tmp, trusted)?;
    let target = plugins_dir.join(&m.name);
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&tmp, &target)?;
    Ok(m)
}

pub fn install_dir(src: &Path, plugins_dir: &Path, trusted: &[String]) -> Result<Manifest> {
    install_bundle(&pack(src, trusted)?, plugins_dir, trusted)
}

/// `file://`, yerel yol ya da `https://`.
pub fn fetch(src: &str) -> Result<Vec<u8>> {
    if src.starts_with("https://") {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(60))).build().into();
        let mut r = agent.get(src).call().with_context(|| format!("GET {src}"))?;
        return Ok(r.body_mut().with_config().limit(64 << 20).read_to_vec()?);
    }
    if src.starts_with("http://") {
        bail!("plugins and registries must be fetched over https://");
    }
    let p = src.strip_prefix("file://").unwrap_or(src);
    std::fs::read(p).with_context(|| p.to_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegistryEntry {
    pub name: String,
    pub version: String,
    /// Paketin adresi (`https://`, `file://` ya da registry dosyasına göre yol).
    pub url: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Registry {
    pub plugins: Vec<RegistryEntry>,
}

fn version_key(v: &str) -> Vec<u64> {
    v.split(['.', '-']).map(|p| p.parse().unwrap_or(0)).collect()
}

/// Registry'den bir plugin kurar (`version` verilmezse en yüksek sürüm). Paket özeti registry'dekiyle
/// eşleşmeli ve imza güvenilen bir anahtardan olmalı.
pub fn install_from_registry(
    registry: &str,
    name: &str,
    version: Option<&str>,
    plugins_dir: &Path,
    trusted: &[String],
) -> Result<Manifest> {
    let reg: Registry = serde_json::from_slice(&fetch(registry)?).context("invalid registry index")?;
    let e = reg
        .plugins
        .iter()
        .filter(|e| e.name == name && version.is_none_or(|v| v == e.version))
        .max_by_key(|e| version_key(&e.version))
        .with_context(|| format!("{name} is not in the registry"))?;
    let url = if e.url.contains("://") || Path::new(&e.url).is_absolute() {
        e.url.clone()
    } else {
        // Registry'ye göre göreli yol: yerel dosyada dizin (Windows ayraçları dahil), URL'de son `/`.
        if registry.contains("://") && !registry.starts_with("file://") {
            match registry.rfind('/') {
                Some(i) => format!("{}/{}", &registry[..i], e.url),
                None => e.url.clone(),
            }
        } else {
            let base = Path::new(registry.strip_prefix("file://").unwrap_or(registry));
            base.parent().unwrap_or(Path::new(".")).join(&e.url).to_string_lossy().into_owned()
        }
    };
    let bytes = fetch(&url)?;
    if sha256_hex(&bytes) != e.sha256.to_ascii_lowercase() {
        bail!("{name} {}: bundle sha256 does not match the registry", e.version);
    }
    let b: Bundle = serde_json::from_slice(&bytes)?;
    if b.manifest.name != e.name || b.manifest.version != e.version {
        bail!("bundle is {} {}, registry says {} {}", b.manifest.name, b.manifest.version, e.name, e.version);
    }
    install_bundle(&b, plugins_dir, trusted)
}

/// Varsayılan plugin dizini: `$QUALITYAGENT_HOME/plugins` ya da `~/.qualityagent/plugins`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("QUALITYAGENT_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".qualityagent")))
        .unwrap_or_else(|| PathBuf::from(".qualityagent"))
        .join("plugins")
}

pub fn list(plugins_dir: &Path) -> Vec<Manifest> {
    let mut out: Vec<Manifest> = std::fs::read_dir(plugins_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| read_manifest(&e.path()).ok())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Çalıştırma planı: sandbox'lı argv ve geçirilecek ortam değişkenleri.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<String>,
    pub env_allow: Vec<String>,
}

fn sb_quote(p: &Path) -> String {
    format!("\"{}\"", p.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\""))
}

fn on_path(bin: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(bin)).find(|c| c.is_file()))
}

/// Kurulu plugin'i doğrular ve `root` deposu için sandbox'lı komutu kurar.
pub fn launch(plugins_dir: &Path, name: &str, trusted: &[String], root: &Path) -> Result<Launch> {
    let dir = plugins_dir.join(name);
    let m = verify(&dir, trusted).with_context(|| format!("plugin {name}"))?;
    plan(&m, &dir, root)
}

/// Doğrulanmış bir manifest için sandbox'lı komut.
pub fn plan(m: &Manifest, dir: &Path, root: &Path) -> Result<Launch> {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let resolve =
        |a: &String| if a.starts_with("./") { dir.join(a.trim_start_matches("./")).to_string_lossy().into_owned() } else { a.clone() };
    let cmd: Vec<String> = m.command.iter().map(resolve).collect();
    let root = root.canonicalize().unwrap_or_else(|_| root.to_owned());
    let writes: Vec<PathBuf> = m.permissions.write_paths.iter().map(|w| root.join(w)).collect();
    for w in &writes {
        std::fs::create_dir_all(w)?;
    }
    let mut argv = vec![];
    if cfg!(target_os = "macos") {
        let mut profile = String::from("(version 1)\n(allow default)\n");
        if !m.permissions.network {
            profile.push_str("(deny network*)\n");
        }
        // SBPL'de sonraki kural öncelidir: geçici dizinler açık, depo kökü (geçici dizinde olsa bile)
        // kapalı, yalnızca writePaths açık.
        profile.push_str("(deny file-write*)\n(allow file-write* (literal \"/dev/null\") (literal \"/dev/tty\") (subpath \"/private/tmp\") (subpath \"/private/var/folders\"))\n");
        profile.push_str(&format!("(deny file-write* (subpath {}))\n", sb_quote(&root)));
        if !writes.is_empty() {
            profile.push_str("(allow file-write*");
            for w in &writes {
                let w = w.canonicalize().unwrap_or_else(|_| w.clone());
                profile.push_str(&format!(" (subpath {})", sb_quote(&w)));
            }
            profile.push_str(")\n");
        }
        argv.extend(["/usr/bin/sandbox-exec".to_owned(), "-p".to_owned(), profile]);
    } else if cfg!(target_os = "linux") {
        let bwrap = on_path("bwrap").context("no sandbox is available for plugins: install bubblewrap (bwrap)")?;
        argv.push(bwrap.to_string_lossy().into_owned());
        argv.extend(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp", "--die-with-parent"].map(str::to_owned));
        if !m.permissions.network {
            argv.push("--unshare-net".into());
        }
        for w in &writes {
            let w = w.to_string_lossy().into_owned();
            argv.extend(["--bind".to_owned(), w.clone(), w]);
        }
    } else {
        bail!("plugin sandboxing is not supported on this platform");
    }
    argv.extend(cmd);
    Ok(Launch { argv, env_allow: m.permissions.env.clone() })
}

/// Çalıştırılamayan plugin doğrulayıcısı: her analiz hata verir (fail-closed, UNKNOWN).
pub struct Broken {
    pub id: String,
    pub reason: String,
}

#[async_trait::async_trait]
impl qa_provider::AnalyzerProvider for Broken {
    fn descriptor(&self) -> qa_provider::ProviderDescriptor {
        qa_provider::ProviderDescriptor {
            id: self.id.clone(),
            display_name: self.id.clone(),
            tool: "qualityagent-plugin".into(),
            category: "project-check".into(),
        }
    }
    async fn health(&self) -> qa_domain::ProviderHealth {
        qa_domain::ProviderHealth::Unhealthy { reason: self.reason.clone() }
    }
    async fn capabilities(&self) -> Result<qa_domain::ProviderCapabilities, qa_provider::ProviderError> {
        Err(qa_provider::ProviderError::Config(self.reason.clone()))
    }
    async fn analyze(&self, _req: &qa_domain::AnalysisRequest) -> Result<qa_domain::AnalysisResult, qa_provider::ProviderError> {
        Err(qa_provider::ProviderError::Config(self.reason.clone()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
