//! Core API sözleşmeleri (platform §18). Daemon, `qa-hook`, VS Code eklentisi,
//! LLM Gateway ve CLI aynı tipleri kullanır.
//!
//! Taşıma: `127.0.0.1` üzerinde HTTP. Her istek `Authorization: Bearer <token>`
//! taşır; token `~/.qualityagent/runtime.json` dosyasındadır ve dosya yalnızca
//! kullanıcıya okunabilir (0600). Yalnızca localhost'a bağlanmak tek başına
//! güvenlik sayılmaz (platform §18.2).

pub mod gate_switch;
pub mod vault;

use qa_domain::*;
use qa_policy::{ModeResolution, QualityPolicy};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const API_PREFIX: &str = "/v1";
pub const RUNTIME_FILE: &str = "runtime.json";
pub const ENV_HOME: &str = "QUALITYAGENT_HOME";

/// Kullanıcı başına QualityAgent dizini: `$QUALITYAGENT_HOME` veya `~/.qualityagent`.
pub fn home_dir() -> PathBuf {
    if let Some(h) = std::env::var_os(ENV_HOME) {
        return PathBuf::from(h);
    }
    let base = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join(".qualityagent")
}

/// Çalışan daemon'un keşif bilgisi.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
    /// LLM Gateway etkinse adresi (`http://127.0.0.1:<port>/v1`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_url: Option<String>,
}

impl RuntimeInfo {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("runtime dosyası okunamadı ({0}): {1}")]
    Io(PathBuf, std::io::Error),
    #[error("runtime dosyası bozuk: {0}")]
    Json(#[from] serde_json::Error),
}

pub fn runtime_path(home: &Path) -> PathBuf {
    home.join(RUNTIME_FILE)
}

pub fn read_runtime(home: &Path) -> Result<RuntimeInfo, RuntimeError> {
    let p = runtime_path(home);
    let s = std::fs::read_to_string(&p).map_err(|e| RuntimeError::Io(p, e))?;
    Ok(serde_json::from_str(&s)?)
}

/// Runtime bilgisini yalnızca kullanıcının okuyabileceği izinlerle yazar.
pub fn write_runtime(home: &Path, info: &RuntimeInfo) -> Result<(), RuntimeError> {
    std::fs::create_dir_all(home).map_err(|e| RuntimeError::Io(home.to_owned(), e))?;
    let p = runtime_path(home);
    let tmp = p.with_extension("json.tmp");
    let data = serde_json::to_vec_pretty(info)?;
    write_private(&tmp, &data).map_err(|e| RuntimeError::Io(tmp.clone(), e))?;
    std::fs::rename(&tmp, &p).map_err(|e| RuntimeError::Io(p, e))?;
    Ok(())
}

/// 0600 izinli dosya yazar (Unix). Windows'ta kullanıcı profil dizini ACL'lerine güvenilir.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

/// Kriptografik olarak güçlü yerel token.
pub fn generate_token() -> String {
    use rand::RngCore;
    let mut b = [0u8; 32];
    rand::rng().fill_bytes(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Sabit zamanlı karşılaştırma.
pub fn token_eq(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ---------------------------------------------------------------- istekler

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateSessionRequest {
    /// Repository içindeki herhangi bir yol; kök `git rev-parse` ile bulunur.
    pub path: String,
    pub adapter: String,
    #[serde(default)]
    pub external_session_id: Option<String>,
    /// Belirtilmezse adapter'ın varsayılanı kullanılır.
    #[serde(default)]
    pub isolation: Option<IsolationStrategy>,
    #[serde(default)]
    pub prompt_hash: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SessionView {
    pub session: QualitySession,
    pub mode: ModeResolution,
    pub policy: QualityPolicy,
    #[serde(default)]
    pub latest_decision: Option<GateDecision>,
    /// SnapshotRevert'te BLOCK sonrası saklanan patch.
    #[serde(default)]
    pub candidate_patch: Option<String>,
}

/// Bir adapter'ın Core'a ilettiği olay.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AdapterEventRequest {
    pub adapter: String,
    #[serde(default)]
    pub external_session_id: Option<String>,
    /// Agent'ın çalışma dizini.
    pub cwd: String,
    pub event: EventEnvelope,
    /// Claude Code / VS Code `stop_hook_active`.
    #[serde(default)]
    pub stop_hook_active: bool,
}

/// Core'un adapter'a verdiği talimat. Adapter bunu platformun formatına çevirir.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", tag = "action")]
pub enum Directive {
    /// Agent devam edebilir / durabilir.
    Allow {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
    },
    /// Agent'ı durdurma; `reason` bir sonraki turun prompt'u olsun.
    Continue { reason: String },
    /// Araç çağrısını engelle (PreToolUse).
    Deny { reason: String },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EventResponse {
    #[serde(default)]
    pub session_id: Option<SessionId>,
    pub directive: Directive,
    #[serde(default)]
    pub decision: Option<GateDecision>,
    #[serde(default)]
    pub task: Option<RemediationTask>,
    #[serde(default)]
    pub state: Option<SessionState>,
    /// Agent'a turun başında verilecek ek bağlam (prompt öncesi rehberlik: policy, sık engelleyen
    /// kurallar, hotspot dosyaları). Hook bunu agent'ın desteklediği biçimde iletir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromoteRequest {
    /// Doğrulanmamış değişikliği bilinçli olarak uygula (policy izin veriyorsa).
    #[serde(default)]
    pub override_unverified: bool,
    #[serde(default)]
    pub justification: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromoteResponse {
    pub state: SessionState,
    pub files: Vec<String>,
    pub patch_hash: Option<String>,
    pub overridden: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub id: String,
    pub display_name: String,
    pub tool: String,
    pub health: ProviderHealth,
    #[serde(default)]
    pub capabilities: Option<ProviderCapabilities>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesResponse {
    pub version: String,
    pub adapters: Vec<AdapterDescriptor>,
    pub providers: Vec<ProviderStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub error: String,
    #[serde(default)]
    pub code: Option<String>,
}

/// Gizli değer okuma (MVP §16): önce ortam değişkeni (değeri `vault:<yol>#<alan>` ise Vault'tan),
/// yoksa işletim sisteminin kimlik deposu (macOS Keychain `security`, Linux Secret Service
/// `secret-tool`, servis adı `qualityagent`, hesap adı = değişken adı; Windows Credential Manager,
/// genel kimlik bilgisi `qualityagent:<ad>`), o da yoksa
/// `QUALITYAGENT_VAULT_PATH` yolundaki aynı adlı alan (bkz. [`vault`]). Değer hiçbir zaman config
/// dosyasına veya komut satırı argümanına yazılmaz.
pub fn secret(name: &str) -> Option<String> {
    if let Ok(v) = std::env::var(name)
        && !v.is_empty()
    {
        return match vault::resolve(&v) {
            None => Some(v),
            Some(Ok(s)) => Some(s),
            Some(Err(e)) => {
                eprintln!("qualityagent: {name}: {e}");
                None
            }
        };
    }
    os_secret(name).or_else(|| vault::default_lookup(name))
}

fn os_secret(name: &str) -> Option<String> {
    let out = if cfg!(target_os = "macos") {
        std::process::Command::new("security").args(["find-generic-password", "-s", "qualityagent", "-a", name, "-w"]).output().ok()
    } else if cfg!(target_os = "linux") {
        std::process::Command::new("secret-tool").args(["lookup", "service", "qualityagent", "account", name]).output().ok()
    } else if cfg!(windows) && valid_secret_name(name) {
        powershell(&format!(
            "{WINCRED}\n$v = [QaCred]::Read('qualityagent:{name}'); if ($null -eq $v) {{ exit 1 }}; [Console]::Out.Write($v)"
        ))
        .output()
        .ok()
    } else {
        None
    }?;
    let v = String::from_utf8(out.stdout).ok()?.trim_end_matches(['\n', '\r']).to_owned();
    (out.status.success() && !v.is_empty()).then_some(v)
}

/// Gizli değeri işletim sisteminin kimlik deposuna yazar (`secret` ile okunur). Değer komut satırı
/// argümanı olarak hiçbir sürece verilmez: macOS'ta `security -i` stdin'inden, Linux'ta
/// `secret-tool store` stdin'inden okunur.
fn valid_secret_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Windows Credential Manager erişimi (advapi32 `CredReadW`/`CredWriteW`, PowerShell `Add-Type`).
/// Rust tarafında `unsafe` gerekmez; değer stdin/stdout ile taşınır, komut satırında görünmez.
const WINCRED: &str = r#"Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class QaCred {
  [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
  struct CREDENTIAL { public uint Flags; public uint Type; public string TargetName; public string Comment; public long LastWritten;
    public uint CredentialBlobSize; public IntPtr CredentialBlob; public uint Persist; public uint AttributeCount; public IntPtr Attributes;
    public string TargetAlias; public string UserName; }
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredReadW(string target, uint type, uint flags, out IntPtr cred);
  [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool CredWriteW(ref CREDENTIAL cred, uint flags);
  [DllImport("advapi32.dll")] static extern void CredFree(IntPtr cred);
  public static string Read(string target) {
    IntPtr p; if (!CredReadW(target, 1, 0, out p)) return null;
    try { var c = (CREDENTIAL)Marshal.PtrToStructure(p, typeof(CREDENTIAL)); return Marshal.PtrToStringUni(c.CredentialBlob, (int)c.CredentialBlobSize / 2); }
    finally { CredFree(p); }
  }
  public static bool Write(string target, string user, string value) {
    var b = Encoding.Unicode.GetBytes(value); var h = Marshal.AllocHGlobal(b.Length);
    try { Marshal.Copy(b, 0, h, b.Length);
      var c = new CREDENTIAL { Type = 1, TargetName = target, UserName = user, CredentialBlobSize = (uint)b.Length, CredentialBlob = h, Persist = 2 };
      return CredWriteW(ref c, 0); }
    finally { Marshal.FreeHGlobal(h); }
  }
}
'@"#;

fn powershell(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new("powershell");
    c.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", script]);
    c
}

pub fn store_secret(name: &str, value: &str) -> Result<(), String> {
    use std::io::Write;
    if !valid_secret_name(name) {
        return Err(format!("invalid secret name {name:?} (expected A-Z, 0-9, _)"));
    }
    // Token'lar boşluk, tırnak ya da ters bölü içermez; bunlara izin vermemek stdin komutunu güvenli tutar.
    if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '\\') {
        return Err("invalid secret value (empty or contains whitespace, quotes or backslashes)".into());
    }
    let (mut cmd, input) = if cfg!(target_os = "macos") {
        let mut c = std::process::Command::new("security");
        c.arg("-i");
        (c, format!("add-generic-password -U -s qualityagent -a {name} -w \"{value}\"\n"))
    } else if cfg!(target_os = "linux") {
        let mut c = std::process::Command::new("secret-tool");
        c.args(["store", &format!("--label=QualityAgent {name}"), "service", "qualityagent", "account", name]);
        (c, value.to_owned())
    } else if cfg!(windows) {
        let c = powershell(&format!(
            "{WINCRED}\n$v = [Console]::In.ReadToEnd(); if (-not [QaCred]::Write('qualityagent:{name}', '{name}', $v)) {{ [Console]::Error.Write('error: CredWrite failed'); exit 1 }}"
        ));
        (c, value.to_owned())
    } else {
        return Err("no supported OS credential store on this platform; set the environment variable instead".into());
    };
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start credential store tool: {e}"))?;
    child.stdin.take().ok_or("no stdin")?.write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let err = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() || err.contains("error") {
        return Err(format!("credential store refused the secret: {}", err.trim()));
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    /// Windows CI'da gerçek Credential Manager ile gidiş-dönüş.
    #[cfg(windows)]
    #[test]
    fn windows_credential_manager_round_trip() {
        let name = "QA_TEST_SECRET_ROUND_TRIP";
        super::store_secret(name, "s3cr3t-value").unwrap();
        assert_eq!(super::os_secret(name).as_deref(), Some("s3cr3t-value"));
        assert!(super::os_secret("QA_TEST_SECRET_MISSING").is_none());
    }

    use super::*;

    #[test]
    fn store_secret_validates_input_before_touching_the_store() {
        assert!(store_secret("bad name", "x").is_err());
        assert!(store_secret("lower", "x").is_err());
        assert!(store_secret("QA_X", "").is_err());
        assert!(store_secret("QA_X", "a b").is_err());
        assert!(store_secret("QA_X", "a\"; rm").is_err());
        assert!(store_secret("QA_X", "a\\b").is_err());
    }

    #[test]
    fn runtime_file_is_private_and_round_trips() {
        let d = tempfile::tempdir().unwrap();
        let info = RuntimeInfo { port: 1, token: generate_token(), pid: 2, version: "v".into(), gateway_url: None };
        write_runtime(d.path(), &info).unwrap();
        assert_eq!(read_runtime(d.path()).unwrap(), info);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(runtime_path(d.path())).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn token_compare() {
        assert!(token_eq("abc", "abc"));
        assert!(!token_eq("abc", "abd"));
        assert!(!token_eq("abc", "ab"));
        assert_eq!(generate_token().len(), 64);
    }

    #[test]
    fn directive_wire_format() {
        let d = Directive::Continue { reason: "fix".into() };
        assert_eq!(serde_json::to_value(&d).unwrap(), serde_json::json!({"action":"continue","reason":"fix"}));
    }
}
