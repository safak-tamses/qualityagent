//! Etkin kalite policy'si ve katmanlı birleştirme.
//!
//! Katman sırası (platform §16.1): platform baseline → enterprise → team →
//! repository → session override. Bir katman bir alanı `locked` ilan ederse
//! sonraki katmanlar o alanı değiştiremez. MVP'de enterprise/team katmanları
//! boştur ama mekanizma hazırdır.

use globset::{Glob, GlobSet, GlobSetBuilder};
use qa_domain::{AssuranceLevel, EnforcementMode, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Hangi bulgular engelleyicidir (MVP §7.1–7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NewIssuePolicy {
    ZeroNewIssues,
    ZeroIssuesInTouchedFiles,
}

/// Baseline üretilemediğinde davranış (MVP §7.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum BaselineUnavailable {
    BlockUntilBaseline,
    FallbackToTouchedFiles,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QualityPolicy {
    pub profile: String,
    pub new_issue_policy: NewIssuePolicy,
    pub max_repair_loops: u32,
    pub minimum_assurance: AssuranceLevel,
    pub baseline_unavailable: BaselineUnavailable,
    /// Bu seviyenin altındaki bulgular engellemez. `None` = hepsi engeller.
    pub blocking_severity: Option<Severity>,
    /// Gate'in PASS verebilmesi için sonuç üretmesi gereken provider'lar.
    pub required_providers: Vec<String>,
    pub requested_mode: EnforcementMode,
    pub allow_unverified_override: bool,
    pub gate_timeout_seconds: u64,
    /// Ardışık aynı bulgu kümesi bu kadar tekrarlarsa döngü durur (platform §13.3).
    pub no_progress_threshold: u32,
    pub exclusions: Vec<String>,
    /// Bulgu istisnalarına (waiver) izin verilir mi (bkz. `waivers`).
    #[serde(default = "yes")]
    pub allow_waivers: bool,
    /// Bir waiver'ın en uzun geçerlilik süresi (gün).
    #[serde(default = "ninety")]
    pub waiver_max_days: u32,
    /// Waiver'da `approvedBy` zorunlu mu.
    #[serde(default)]
    pub require_waiver_approver: bool,
    /// Waiver onaylayabilecek kişi ya da gruplar (glob). Boş değilse `approvedBy` bunlardan biri olmalı.
    #[serde(default)]
    pub waiver_approvers: Vec<String>,
    /// Managed Runtime'ın agent'a verdiği araç izinleri.
    #[serde(default)]
    pub runtime_permissions: RuntimePermissions,
    /// Oturum açabilecek agent adapter'ları (özel agent kaydı); `*` sonek joker. Boşsa hepsi.
    #[serde(default)]
    pub allowed_agents: Vec<String>,
    /// Doğrulayıcı plugin'lerini imzalayabilecek Ed25519 açık anahtarları (`ed25519:<hex>`).
    #[serde(default)]
    pub trusted_plugin_keys: Vec<String>,
    /// Artifact kanıtlarını (SLSA provenance, gate kanıtı) imzalayabilecek Ed25519 anahtarları.
    #[serde(default)]
    pub trusted_attestation_keys: Vec<String>,
    /// Yerel audit kayıtlarının saklanma süresi (gün). Süresi dolan, sonuçlanmış oturumlar kararları,
    /// olayları ve analizleriyle silinir. 0 = süresiz.
    #[serde(default)]
    pub audit_retention_days: u32,
    /// Agent'ların kullanabileceği MCP sunucuları (ad; `*` sonek joker). Boş değilse depodaki MCP
    /// yapılandırmasına eklenen başka bir sunucu engellenir. Boşsa her MCP değişikliği insan işidir.
    #[serde(default)]
    pub allowed_mcp_servers: Vec<String>,
    /// Kodun çağırabileceği LLM uç noktaları (host; `*.` önek joker). Boş değilse yeni kodda geçen
    /// başka bir bilinen LLM API host'u engellenir (veri residency, onaysız model kullanımı).
    #[serde(default)]
    pub allowed_model_endpoints: Vec<String>,
    /// Kademeli zorlama: bu sağlayıcıların (kimlik) ya da kuralların (`*` joker, ör.
    /// `agent-guard:suspicious-instruction`, `javascript:S*`) bulguları raporlanır ama engellemez.
    #[serde(default)]
    pub report_only: Vec<String>,
    /// Core olaylarının iletileceği hedefler (webhook, Slack, SIEM dosyası). Yalnızca kurum ve
    /// kullanıcı katmanları ayarlar; depo konfigürasyonu hedef ekleyemez.
    #[serde(default)]
    pub notifications: Vec<NotificationTarget>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NotificationTarget {
    /// `https://…` webhook ya da `file:///var/log/qualityagent/events.jsonl` (JSON Lines; SIEM ajanı okur).
    pub url: String,
    /// Olay türleri (ör. `quality-gate.blocked`, `remediation.limit-reached`); `*` hepsi. Boşsa
    /// varsayılan: tekrar sınırı, onaysız uygulama, kesinti, waiver'lı geçiş.
    #[serde(default)]
    pub events: Vec<String>,
    /// `json` (varsayılan) ya da `slack` (Slack / Teams / Mattermost gelen webhook'u).
    #[serde(default)]
    pub format: Option<String>,
    /// HMAC-SHA256 imza anahtarını taşıyan ortam değişkeni; imza `X-QualityAgent-Signature: sha256=<hex>`.
    #[serde(default)]
    pub secret_env: Option<String>,
}

impl QualityPolicy {
    /// Adapter `allowedAgents` listesinde mi (liste boşsa her adapter).
    pub fn agent_allowed(&self, adapter: &str) -> bool {
        self.allowed_agents.is_empty()
            || self.allowed_agents.iter().any(|p| p == adapter || p.strip_suffix('*').is_some_and(|pre| adapter.starts_with(pre)))
    }
}

/// Managed Runtime araç izinleri (platform §6.5 "tool permission control"). Bütün blok tek alan
/// olarak kilitlenir (`runtimePermissions`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RuntimePermissions {
    /// Agent'a sunulan araçlar: read_file, write_file, edit_file, list_dir, search, run_command.
    #[serde(default = "default_runtime_tools")]
    pub tools: Vec<String>,
    /// Yazılabilecek yollar (glob, köke göre).
    #[serde(default = "default_write_paths")]
    pub write_paths: Vec<String>,
    /// Okunamayan ve yazılamayan yollar (glob): secret dosyaları LLM'e gönderilmez.
    #[serde(default = "default_deny_paths")]
    pub deny_paths: Vec<String>,
    /// `run_command` ile çalıştırılabilecek komutlar (argv). Son öğe `*` ise ek argümanlara izin
    /// verilir, ör. `["npm", "test", "*"]`. Boş liste: komut aracı sunulmaz.
    #[serde(default)]
    pub commands: Vec<Vec<String>>,
    /// `run_command` zaman aşımı (sn).
    #[serde(default = "default_command_timeout")]
    pub command_timeout_seconds: u64,
}

fn default_runtime_tools() -> Vec<String> {
    ["read_file", "write_file", "edit_file", "list_dir", "search", "run_command"].map(String::from).to_vec()
}
fn default_write_paths() -> Vec<String> {
    vec!["**".into()]
}
fn default_deny_paths() -> Vec<String> {
    [
        ".env",
        ".env.*",
        "**/.env",
        "**/.env.*",
        "**/*.pem",
        "**/*.key",
        "**/*.p12",
        "**/*.pfx",
        "**/id_rsa*",
        "**/id_ed25519*",
        "**/.npmrc",
        "**/.pypirc",
        "**/.netrc",
    ]
    .map(String::from)
    .to_vec()
}
fn default_command_timeout() -> u64 {
    300
}

impl Default for RuntimePermissions {
    fn default() -> Self {
        Self {
            tools: default_runtime_tools(),
            write_paths: default_write_paths(),
            deny_paths: default_deny_paths(),
            commands: vec![],
            command_timeout_seconds: default_command_timeout(),
        }
    }
}

impl RuntimePermissions {
    pub fn validate(&self) -> Result<(), PolicyError> {
        for g in self.write_paths.iter().chain(&self.deny_paths) {
            Glob::new(g).map_err(|e| PolicyError::InvalidGlob(g.clone(), e.to_string()))?;
        }
        Ok(())
    }

    fn set(globs: &[String]) -> GlobSet {
        let mut b = GlobSetBuilder::new();
        for g in globs {
            if let Ok(g) = Glob::new(g) {
                b.add(g);
            }
        }
        b.build().unwrap_or_else(|_| GlobSet::empty())
    }

    pub fn may_read(&self, rel: &str) -> bool {
        !Self::set(&self.deny_paths).is_match(rel)
    }

    pub fn may_write(&self, rel: &str) -> bool {
        self.may_read(rel) && Self::set(&self.write_paths).is_match(rel)
    }

    pub fn allows_tool(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t == name) && (name != "run_command" || !self.commands.is_empty())
    }

    /// argv izin listesindeki bir girdiyle eşleşiyor mu?
    pub fn allows_command(&self, argv: &[String]) -> bool {
        self.commands.iter().any(|c| match c.split_last() {
            Some((last, prefix)) if last == "*" => argv.len() >= prefix.len() && argv[..prefix.len()] == *prefix,
            _ => argv == c.as_slice(),
        })
    }
}

fn yes() -> bool {
    true
}

fn ninety() -> u32 {
    90
}

impl Default for QualityPolicy {
    fn default() -> Self {
        Self {
            profile: "standard".into(),
            new_issue_policy: NewIssuePolicy::ZeroNewIssues,
            max_repair_loops: 5,
            minimum_assurance: AssuranceLevel::IdeLocal,
            baseline_unavailable: BaselineUnavailable::BlockUntilBaseline,
            blocking_severity: None,
            required_providers: vec![],
            requested_mode: EnforcementMode::Strict,
            allow_unverified_override: false,
            gate_timeout_seconds: 300,
            no_progress_threshold: 2,
            exclusions: vec!["**/generated/**".into(), "**/build/**".into(), "**/dist/**".into(), "**/target/**".into()],
            allow_waivers: true,
            waiver_max_days: 90,
            require_waiver_approver: false,
            waiver_approvers: vec![],
            runtime_permissions: RuntimePermissions::default(),
            allowed_agents: vec![],
            trusted_plugin_keys: vec![],
            trusted_attestation_keys: vec![],
            audit_retention_days: 0,
            allowed_mcp_servers: vec![],
            allowed_model_endpoints: vec![],
            report_only: vec![],
            notifications: vec![],
        }
    }
}

impl QualityPolicy {
    pub fn waiver_rules(&self) -> crate::waivers::WaiverRules {
        crate::waivers::WaiverRules {
            allowed: self.allow_waivers,
            max_days: self.waiver_max_days,
            require_approver: self.require_waiver_approver,
            approvers: self.waiver_approvers.clone(),
        }
    }

    pub fn is_blocking_severity(&self, s: Severity) -> bool {
        self.blocking_severity.is_none_or(|min| s >= min)
    }

    pub fn exclusion_set(&self) -> Result<GlobSet, PolicyError> {
        let mut b = GlobSetBuilder::new();
        for p in &self.exclusions {
            b.add(Glob::new(p).map_err(|e| PolicyError::InvalidGlob(p.clone(), e.to_string()))?);
        }
        b.build().map_err(|e| PolicyError::InvalidGlob("*".into(), e.to_string()))
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PolicyError {
    #[error("geçersiz glob '{0}': {1}")]
    InvalidGlob(String, String),
    #[error("'{field}' alanı '{layer}' katmanında kilitli; '{by}' katmanı değiştiremez")]
    Locked { field: String, layer: String, by: String },
    #[error("maxRepairLoops 0..=20 aralığında olmalı, bulunan {0}")]
    LoopRange(u32),
    #[error("bilinmeyen profil '{0}' (geçerli: fast-feedback, standard, strict-enterprise)")]
    UnknownProfile(String),
    #[error("'{layer}' katmanı bilinmeyen alanı kilitliyor: '{field}'")]
    UnknownLockField { field: String, layer: String },
}

/// Bir policy katmanının yaptığı değişiklikler. `None` = değiştirme.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PolicyOverrides {
    pub profile: Option<String>,
    pub new_issue_policy: Option<NewIssuePolicy>,
    pub max_repair_loops: Option<u32>,
    pub minimum_assurance: Option<AssuranceLevel>,
    pub baseline_unavailable: Option<BaselineUnavailable>,
    pub blocking_severity: Option<Severity>,
    pub required_providers: Option<Vec<String>>,
    pub requested_mode: Option<EnforcementMode>,
    pub allow_unverified_override: Option<bool>,
    pub gate_timeout_seconds: Option<u64>,
    pub no_progress_threshold: Option<u32>,
    pub exclusions: Option<Vec<String>>,
    pub allow_waivers: Option<bool>,
    pub waiver_max_days: Option<u32>,
    pub require_waiver_approver: Option<bool>,
    pub waiver_approvers: Option<Vec<String>>,
    pub runtime_permissions: Option<RuntimePermissions>,
    pub allowed_agents: Option<Vec<String>>,
    pub trusted_plugin_keys: Option<Vec<String>>,
    pub trusted_attestation_keys: Option<Vec<String>>,
    pub audit_retention_days: Option<u32>,
    pub allowed_mcp_servers: Option<Vec<String>>,
    pub allowed_model_endpoints: Option<Vec<String>>,
    pub report_only: Option<Vec<String>>,
    pub notifications: Option<Vec<NotificationTarget>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PolicyLayer {
    /// `platform`, `enterprise`, `team`, `repository`, `session`.
    pub name: String,
    #[serde(default)]
    pub overrides: PolicyOverrides,
    /// Sonraki katmanların değiştiremeyeceği alan adları (camelCase).
    #[serde(default)]
    pub locked: BTreeSet<String>,
}

/// Katmanların ayarlayıp kilitleyebileceği alanlar (camelCase).
pub const POLICY_FIELDS: &[&str] = &[
    "profile",
    "newIssuePolicy",
    "maxRepairLoops",
    "minimumAssurance",
    "baselineUnavailable",
    "blockingSeverity",
    "requiredProviders",
    "requestedMode",
    "allowUnverifiedOverride",
    "gateTimeoutSeconds",
    "noProgressThreshold",
    "exclusions",
    "allowWaivers",
    "waiverMaxDays",
    "requireWaiverApprover",
    "waiverApprovers",
    "runtimePermissions",
    "allowedAgents",
    "trustedPluginKeys",
    "trustedAttestationKeys",
    "auditRetentionDays",
    "allowedMcpServers",
    "allowedModelEndpoints",
    "reportOnly",
    "notifications",
];

/// Bir override kümesini policy'ye uygular. `strict` ise kilitli alanı değiştirmek hata
/// verir; değilse (profil varsayılanları) kilitli alan sessizce atlanır. Kilitli alana aynı
/// değeri yazmak değişiklik değildir. Kilitli `requiredProviders` yalnızca genişletilebilir:
/// depo kendi doğrulayıcısını ekleyebilir, kurumun zorunlu tuttuğunu çıkaramaz.
fn apply(p: &mut QualityPolicy, o: &PolicyOverrides, locks: &[(String, String)], layer: &str, strict: bool) -> Result<(), PolicyError> {
    // `Ok(true)` = alan değiştirilebilir.
    let may = |field: &str| -> Result<bool, PolicyError> {
        match locks.iter().find(|(f, _)| f == field) {
            None => Ok(true),
            Some(_) if !strict => Ok(false),
            Some((_, by)) => Err(PolicyError::Locked { field: field.into(), layer: by.clone(), by: layer.into() }),
        }
    };
    macro_rules! set {
        ($field:ident, $name:literal) => {
            if let Some(v) = &o.$field {
                if *v != p.$field && may($name)? {
                    p.$field = v.clone();
                }
            }
        };
    }
    set!(profile, "profile");
    set!(new_issue_policy, "newIssuePolicy");
    set!(max_repair_loops, "maxRepairLoops");
    set!(minimum_assurance, "minimumAssurance");
    set!(baseline_unavailable, "baselineUnavailable");
    if let Some(v) = o.blocking_severity
        && p.blocking_severity != Some(v)
        && may("blockingSeverity")?
    {
        p.blocking_severity = Some(v);
    }
    if let Some(v) = &o.required_providers
        && *v != p.required_providers
    {
        let widens = !p.required_providers.is_empty() && p.required_providers.iter().all(|r| v.contains(r));
        if widens || may("requiredProviders")? {
            p.required_providers = v.clone();
        }
    }
    set!(requested_mode, "requestedMode");
    set!(allow_unverified_override, "allowUnverifiedOverride");
    set!(gate_timeout_seconds, "gateTimeoutSeconds");
    set!(no_progress_threshold, "noProgressThreshold");
    set!(exclusions, "exclusions");
    set!(allow_waivers, "allowWaivers");
    set!(waiver_max_days, "waiverMaxDays");
    set!(require_waiver_approver, "requireWaiverApprover");
    set!(waiver_approvers, "waiverApprovers");
    set!(runtime_permissions, "runtimePermissions");
    set!(allowed_agents, "allowedAgents");
    set!(trusted_plugin_keys, "trustedPluginKeys");
    set!(trusted_attestation_keys, "trustedAttestationKeys");
    set!(audit_retention_days, "auditRetentionDays");
    set!(allowed_mcp_servers, "allowedMcpServers");
    set!(allowed_model_endpoints, "allowedModelEndpoints");
    set!(report_only, "reportOnly");
    set!(notifications, "notifications");
    Ok(())
}

/// Katmanları sırayla uygular; kilitli alanı değiştirmeye çalışan katman hata verir.
/// Bir katman `profile` seçerse önce profilin varsayılanları, sonra katmanın kendi
/// değerleri uygulanır (bkz. `profiles`).
pub fn resolve(layers: &[PolicyLayer]) -> Result<QualityPolicy, PolicyError> {
    let mut p = QualityPolicy::default();
    let mut locks: Vec<(String, String)> = vec![]; // (alan, kilitleyen katman)

    for layer in layers {
        if let Some(name) = &layer.overrides.profile {
            let preset = crate::profiles::preset(name).ok_or_else(|| PolicyError::UnknownProfile(name.clone()))?;
            apply(&mut p, &preset, &locks, &layer.name, false)?;
        }
        apply(&mut p, &layer.overrides, &locks, &layer.name, true)?;
        for f in &layer.locked {
            if !POLICY_FIELDS.contains(&f.as_str()) {
                return Err(PolicyError::UnknownLockField { field: f.clone(), layer: layer.name.clone() });
            }
            locks.push((f.clone(), layer.name.clone()));
        }
    }
    if p.max_repair_loops > 20 {
        return Err(PolicyError::LoopRange(p.max_repair_loops));
    }
    p.exclusion_set()?;
    p.runtime_permissions.validate()?;
    Ok(p)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn layer(name: &str, o: PolicyOverrides, locked: &[&str]) -> PolicyLayer {
        PolicyLayer { name: name.into(), overrides: o, locked: locked.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn defaults_match_mvp_design() {
        let p = resolve(&[]).unwrap();
        assert_eq!(p.new_issue_policy, NewIssuePolicy::ZeroNewIssues);
        assert_eq!(p.max_repair_loops, 5);
        assert_eq!(p.minimum_assurance, AssuranceLevel::IdeLocal);
        assert_eq!(p.baseline_unavailable, BaselineUnavailable::BlockUntilBaseline);
        assert!(!p.allow_unverified_override);
    }

    #[test]
    fn later_layer_overrides_unlocked_field() {
        let p = resolve(&[layer("repository", PolicyOverrides { max_repair_loops: Some(2), ..Default::default() }, &[])]).unwrap();
        assert_eq!(p.max_repair_loops, 2);
    }

    #[test]
    fn locked_field_cannot_be_relaxed() {
        let err = resolve(&[
            layer(
                "enterprise",
                PolicyOverrides { allow_unverified_override: Some(false), ..Default::default() },
                &["allowUnverifiedOverride"],
            ),
            layer("repository", PolicyOverrides { allow_unverified_override: Some(true), ..Default::default() }, &[]),
        ])
        .unwrap_err();
        assert!(matches!(err, PolicyError::Locked { .. }));
    }

    #[test]
    fn locked_field_accepts_same_value_and_wider_required_providers() {
        let org = layer(
            "enterprise",
            PolicyOverrides {
                required_providers: Some(vec!["secrets".into(), "sast".into()]),
                allow_waivers: Some(false),
                ..Default::default()
            },
            &["requiredProviders", "allowWaivers"],
        );
        let repo = |rp: &[&str]| {
            layer(
                "repository",
                PolicyOverrides {
                    required_providers: Some(rp.iter().map(|s| s.to_string()).collect()),
                    allow_waivers: Some(false),
                    ..Default::default()
                },
                &[],
            )
        };
        let p = resolve(&[org.clone(), repo(&["secrets", "sast", "build"])]).unwrap();
        assert_eq!(p.required_providers, ["secrets", "sast", "build"]);
        assert!(!p.allow_waivers);
        // Kurumun zorunlu tuttuğu doğrulayıcı çıkarılamaz.
        assert!(matches!(resolve(&[org.clone(), repo(&["secrets", "build"])]).unwrap_err(), PolicyError::Locked { .. }));
        let typo = layer("enterprise", PolicyOverrides::default(), &["requiredProvider"]);
        assert!(matches!(resolve(&[typo]).unwrap_err(), PolicyError::UnknownLockField { .. }));
    }

    #[test]
    fn runtime_permissions_guard_paths_tools_and_commands() {
        let mut r = RuntimePermissions::default();
        assert!(r.may_write("src/a.ts") && r.may_read("src/a.ts"));
        assert!(!r.may_read(".env") && !r.may_read("config/.env.production") && !r.may_read("certs/server.pem"));
        assert!(!r.allows_tool("run_command"), "izinli komut yoksa komut aracı sunulmaz");
        r.commands = vec![vec!["npm".into(), "test".into()], vec!["cargo".into(), "test".into(), "*".into()]];
        assert!(r.allows_tool("run_command"));
        let argv = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(r.allows_command(&argv(&["npm", "test"])));
        assert!(!r.allows_command(&argv(&["npm", "test", "--", "x"])), "joker yoksa tam eşleşme");
        assert!(r.allows_command(&argv(&["cargo", "test", "-p", "x"])));
        assert!(!r.allows_command(&argv(&["cargo", "publish"])));
        r.write_paths = vec!["src/**".into()];
        assert!(r.may_write("src/x.rs") && !r.may_write("Cargo.toml"));
    }

    #[test]
    fn blocking_severity_threshold() {
        let mut p = QualityPolicy::default();
        assert!(p.is_blocking_severity(Severity::Info));
        p.blocking_severity = Some(Severity::Major);
        assert!(!p.is_blocking_severity(Severity::Minor));
        assert!(p.is_blocking_severity(Severity::Critical));
    }

    #[test]
    fn exclusions_match() {
        let set = QualityPolicy::default().exclusion_set().unwrap();
        assert!(set.is_match("src/generated/A.java"));
        assert!(!set.is_match("src/main/A.java"));
    }

    #[test]
    fn profile_presets_apply_and_layer_values_win() {
        let p = resolve(&[layer("repository", PolicyOverrides { profile: Some("strict-enterprise".into()), ..Default::default() }, &[])])
            .unwrap();
        assert_eq!(p.profile, "strict-enterprise");
        assert_eq!(p.new_issue_policy, NewIssuePolicy::ZeroIssuesInTouchedFiles);
        assert_eq!(p.required_providers, vec!["sonarqube-ide".to_string(), "secrets".to_string(), "sast".to_string()]);

        let p = resolve(&[layer(
            "repository",
            PolicyOverrides { profile: Some("fast-feedback".into()), max_repair_loops: Some(1), ..Default::default() },
            &[],
        )])
        .unwrap();
        assert_eq!(p.blocking_severity, Some(Severity::Major));
        assert_eq!(p.max_repair_loops, 1, "katmanın açık değeri profilin üstüne yazar");
        assert!(!p.is_blocking_severity(Severity::Minor));
    }

    #[test]
    fn profile_cannot_relax_a_locked_field() {
        let p = resolve(&[
            layer("enterprise", PolicyOverrides { blocking_severity: Some(Severity::Info), ..Default::default() }, &["blockingSeverity"]),
            layer("repository", PolicyOverrides { profile: Some("fast-feedback".into()), ..Default::default() }, &[]),
        ])
        .unwrap();
        assert!(p.is_blocking_severity(Severity::Minor), "kilitli eşik profil tarafından gevşetilemez");
        assert_eq!(p.max_repair_loops, 3, "kilitli olmayan alanlar profilden gelir");
    }

    #[test]
    fn later_standard_profile_resets_severity_threshold() {
        let p = resolve(&[
            layer("team", PolicyOverrides { profile: Some("fast-feedback".into()), ..Default::default() }, &[]),
            layer("repository", PolicyOverrides { profile: Some("standard".into()), ..Default::default() }, &[]),
        ])
        .unwrap();
        assert!(p.is_blocking_severity(Severity::Info));
    }

    #[test]
    fn unknown_profile_is_rejected() {
        let err = resolve(&[layer("repository", PolicyOverrides { profile: Some("yolo".into()), ..Default::default() }, &[])]);
        assert_eq!(err.unwrap_err(), PolicyError::UnknownProfile("yolo".into()));
    }
}
