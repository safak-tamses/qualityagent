//! Proje konfigürasyonu: `.qualityagent/config.yaml` (MVP §15).
//!
//! Dosya yoksa varsayılanlar kullanılır. Konfigürasyon "repository" policy
//! katmanına dönüştürülür; enterprise katmanları onu kilitleyebilir.

use crate::policy::{BaselineUnavailable, NewIssuePolicy, PolicyLayer, PolicyOverrides};
use qa_domain::{AssuranceLevel, EnforcementMode, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const CONFIG_DIR: &str = ".qualityagent";
pub const CONFIG_FILE: &str = "config.yaml";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EnforcementConfig {
    pub mode: Option<EnforcementMode>,
    pub policy: Option<NewIssuePolicy>,
    pub max_repair_loops: Option<u32>,
    pub allow_unverified_override: Option<bool>,
    pub blocking_severity: Option<Severity>,
    pub no_progress_threshold: Option<u32>,
    /// PASS için sonuç üretmesi zorunlu provider'lar (ör. `sonarqube-ide`, `secrets`).
    /// Boşsa profilin listesi, o da yoksa kayıtlı bütün provider'lar kullanılır.
    pub required_providers: Option<Vec<String>>,
    /// Bulgu istisnalarına izin (`.qualityagent-waivers.yaml`).
    pub allow_waivers: Option<bool>,
    /// Waiver'ın en uzun geçerlilik süresi (gün).
    pub waiver_max_days: Option<u32>,
    /// Waiver'da `approvedBy` zorunlu.
    pub require_waiver_approver: Option<bool>,
    /// Waiver onaylayabilecek kişi ya da gruplar (glob).
    pub waiver_approvers: Option<Vec<String>>,
    /// Oturumun ilk prompt'unda agent'a gate bağlamı verilir (sık engelleyen kurallar, hotspot'lar,
    /// bağımlılık policy'si). Varsayılan açık.
    #[serde(default)]
    pub prompt_guidance: Option<bool>,
    /// Yalnızca raporlanan (engellemeyen) sağlayıcılar ya da kurallar: yeni bir kontrolü önce
    /// gözlemleyip sonra zorlamak için.
    #[serde(default)]
    pub report_only: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServerConfig {
    /// Çalıştırılacak komut, ör. `java` veya `docker`.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Ek ortam değişkenleri. Token'lar buraya yazılmaz; `tokenEnv` kullanılır.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// SONARQUBE_TOKEN değerinin okunacağı ortam değişkeninin adı.
    #[serde(default = "default_token_env")]
    pub token_env: String,
}

fn default_token_env() -> String {
    "SONARQUBE_TOKEN".into()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SonarConfig {
    /// `ide-bridge` (MVP) veya `none`.
    pub provider: Option<String>,
    pub minimum_assurance: Option<AssuranceLevel>,
    pub baseline_unavailable: Option<BaselineUnavailable>,
    /// `auto` veya 64120..=64130.
    pub ide_bridge_port: Option<String>,
    pub analysis_timeout_seconds: Option<u64>,
    pub mcp_server: Option<McpServerConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LlmGatewayConfig {
    pub enabled: Option<bool>,
    /// `127.0.0.1:0` = otomatik port.
    pub listen: Option<String>,
    /// Şirket LLM'inin OpenAI-compatible taban adresi, ör. `https://llm.sirket.local/v1`.
    pub upstream: Option<String>,
    /// Upstream API anahtarının okunacağı ortam değişkeni.
    pub upstream_key_env: Option<String>,
    /// `auto`, `no-tool-calls`, `attempt-completion`.
    pub final_signal_profile: Option<String>,
    pub gate_timeout_seconds: Option<u64>,
    /// Managed Runtime'ın kullanacağı model adı (upstream ile aynı LLM).
    pub runtime_model: Option<String>,
    /// Bir agent turunda QualityAgent geri bildiriminden sonraki (onarım) upstream çağrılarının
    /// toplam token bütçesi. Aşılırsa gateway yeni geri bildirim enjekte etmez; değişiklik
    /// doğrulanmadığı için promote edilmez.
    pub max_repair_tokens: Option<u64>,
}

/// Komut tabanlı doğrulayıcı protokolü (bkz. `qa-provider-command`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum ValidatorProtocol {
    /// Proje düzeyinde komut; sıfır dışı çıkış engelleyen bulgudur.
    #[serde(rename = "exit-code")]
    ExitCode,
    /// Harici doğrulayıcı sözleşmesi: stdin JSON istek, stdout JSON sonuç.
    #[serde(rename = "qualityagent-v1")]
    QualityAgentV1,
    /// Harici MCP sunucusu: `command` sunucuyu başlatır, `tool` aracı `qualityagent-v1` isteğiyle
    /// çağrılır ve sonucu aynı yanıt biçiminde döner.
    #[serde(rename = "mcp")]
    Mcp,
    /// SARIF 2.1.0 üreten araç (Fortify, CodeQL, Checkmarx, ZAP…): rapor stdout'a ya da `report`
    /// dosyasına yazılır.
    #[serde(rename = "sarif")]
    Sarif,
}

/// `validators` girdisi: build, test ya da harici doğrulayıcı.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ValidatorConfig {
    /// Provider kimliği (ör. `build`, `unit-tests`); `requiredProviders` içinde kullanılır.
    pub id: String,
    /// Program ve argümanları (kabuk yok), ör. `["npm", "run", "build"]`. `plugin` verilirse boş kalır.
    #[serde(default)]
    pub command: Vec<String>,
    /// Kurulu, imzalı bir plugin (bkz. `qualityagent plugin`); komut ve izinler manifest'inden gelir,
    /// protokol `qualityagent-v1`'dir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<String>,
    /// Çalışma zamanı: verilirse ortam temizlenir ve yalnızca bu değişkenler (ve PATH, HOME, LANG,
    /// TMPDIR) geçirilir. Plugin izinlerinden doldurulur; dosyada yazılmaz.
    #[serde(skip)]
    #[schemars(skip)]
    pub env_allow: Option<Vec<String>>,
    #[serde(default = "default_protocol")]
    pub protocol: ValidatorProtocol,
    /// Görünen ad.
    #[serde(default)]
    pub name: Option<String>,
    /// `exit-code` bulgusunun önem derecesi.
    #[serde(default = "default_severity")]
    pub severity: Severity,
    /// `exit-code` bulgusunun kategorisi (`bug`, `test`, `code-quality`…).
    #[serde(default = "default_category")]
    pub category: qa_domain::FindingCategory,
    /// Yalnızca bu uzantılardan biri değiştiyse çalışır (boş = her değişiklikte), ör. `["ts", "tsx"]`.
    #[serde(default)]
    pub when_changed: Vec<String>,
    /// Ek ortam değişkenleri.
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    /// `mcp`: çağrılacak araç.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// `mcp`: araca istekle birleştirilerek gönderilen sabit argümanlar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<serde_json::Value>,
    /// `sarif`: raporun yazıldığı dosya (köke göre). Verilmezse rapor stdout'tan okunur.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<String>,
}

fn default_protocol() -> ValidatorProtocol {
    ValidatorProtocol::ExitCode
}
fn default_severity() -> Severity {
    Severity::Blocker
}
fn default_category() -> qa_domain::FindingCategory {
    qa_domain::FindingCategory::Bug
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProjectConfig {
    #[serde(default)]
    pub version: Option<u32>,
    /// Hazır policy profili: `fast-feedback`, `standard`, `strict-enterprise`.
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub enforcement: EnforcementConfig,
    #[serde(default)]
    pub sonar: SonarConfig,
    #[serde(default)]
    pub llm_gateway: LlmGatewayConfig,
    #[serde(default)]
    pub exclusions: Vec<String>,
    /// Komut tabanlı doğrulayıcılar (build, test, harici araçlar).
    #[serde(default)]
    pub validators: Vec<ValidatorConfig>,
    /// Managed Runtime araç izinleri.
    #[serde(default)]
    pub runtime_permissions: Option<crate::policy::RuntimePermissions>,
    /// Değişen satırların test coverage'ı (provider `coverage`).
    #[serde(default)]
    pub coverage: Option<CoverageConfig>,
    /// Mimari bağımlılık kuralları (provider `architecture`).
    #[serde(default)]
    pub architecture: Option<ArchitectureConfig>,
    /// API sözleşmelerinde geriye uyumluluk (provider `api-compat`).
    #[serde(default)]
    pub api_compatibility: Option<ApiCompatConfig>,
    /// Güvenlik açısından hassas değişikliklerde threat model güncellemesi (provider `threat-model`).
    #[serde(default)]
    pub threat_model: Option<ThreatModelConfig>,
    /// Veritabanı migration güvenliği (provider `migrations`).
    #[serde(default)]
    pub migrations: Option<MigrationsConfig>,
    /// Performans bütçeleri ve regresyon eşikleri (provider `performance`).
    #[serde(default)]
    pub performance: Option<PerformanceConfig>,
    /// Operasyonel hazırlık: runbook ve SLO kapsamı (provider `operations`).
    #[serde(default)]
    pub operations: Option<OperationsConfig>,
    /// Değişen kaynak koda dokunan bir test zorunluluğu (provider `test-required`).
    #[serde(default)]
    pub test_requirement: Option<TestRequirementConfig>,
    /// Production olaylarının kaynağı olan dosyalar testsiz değiştirilemez (provider `hotspots`,
    /// liste `qualityagent telemetry import` ile üretilir).
    #[serde(default)]
    pub hotspots: Option<HotspotsConfig>,
    /// Agent'ın eklediği yeni bağımlılıkların kabul policy'si (provider `dependency-policy`):
    /// registry'de var mı, yeterince eski mi, popüler bir paketin taklidi mi, izinli mi.
    #[serde(default)]
    pub dependencies: Option<DependencyPolicyConfig>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DependencyPolicyConfig {
    /// Boş değilse yalnızca bunlarla eşleşen yeni bağımlılıklar eklenebilir. Biçim: `ad` ya da
    /// `ekosistem:ad` (`npm`, `pypi`, `crates`, `go`); `*` joker, ör. `npm:@acme/*`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Hiçbir zaman eklenemeyecek bağımlılıklar (aynı biçim).
    #[serde(default)]
    pub deny: Vec<String>,
    /// Registry'de var olma ve yaş kontrolü (varsayılan açık). Registry'ye ulaşılamazsa analiz
    /// tamamlanmaz; strict modda karar `UNKNOWN` olur.
    #[serde(default)]
    pub registry: Option<bool>,
    /// İlk yayımından bu yana en az kaç gün geçmiş olmalı (varsayılan 14, 0 = kontrol yok).
    #[serde(default)]
    pub min_age_days: Option<u32>,
    /// Popüler paketlerden bir karakter farklı adlar (typosquat) engellenir (varsayılan açık).
    #[serde(default)]
    pub typosquat: Option<bool>,
    /// Ekosistem başına registry adresi (kurum aynası için), ör. `npm: https://npm.acme.internal`.
    #[serde(default)]
    pub registries: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HotspotsConfig {
    /// Olay listesi (köke göre). Varsayılan `.qualityagent/hotspots.json`. Değişikliğin taban
    /// sürümünden okunur.
    #[serde(default)]
    pub file: Option<String>,
    /// Bir dosyanın hotspot sayılması için gereken olay sayısı (varsayılan 1).
    #[serde(default)]
    pub min_incidents: Option<u32>,
    /// Test dosyaları (glob). Boşsa yaygın düzenler.
    #[serde(default)]
    pub tests: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OperationsConfig {
    /// Runbook (köke göre). Yeni ortam değişkenleri burada geçmeli; yeni bir iş yükü eklenince
    /// aynı değişiklikte güncellenmeli.
    #[serde(default)]
    pub runbook: Option<String>,
    /// SLO tanımları (ör. OpenSLO YAML). Yeni bir HTTP endpoint'in yolu burada geçmeli.
    #[serde(default)]
    pub slo: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TestRequirementConfig {
    /// Test gerektiren kaynak dosyalar (glob), ör. `src/**/*.ts`.
    pub sources: Vec<String>,
    /// Test dosyaları (glob). Boşsa yaygın düzenler (`*.test.*`, `test_*.py`, `*_test.go`, `*Test.java`…).
    #[serde(default)]
    pub tests: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PerformanceConfig {
    /// Benchmark ya da yük testi komutu (argv, kabuk yok). Boşsa rapor önceden üretilmiş sayılır.
    #[serde(default)]
    pub command: Vec<String>,
    /// Komutun yazdığı JSON rapor (köke göre), ör. k6 `--summary-export` çıktısı.
    pub report: String,
    /// Depoda tutulan referans rapor (aynı biçim); taban sürümünden okunur. Regresyon yüzdeleri buna göre.
    #[serde(default)]
    pub baseline: Option<String>,
    pub metrics: Vec<PerformanceMetric>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PerformanceMetric {
    pub name: String,
    /// Rapordaki değerin noktalı yolu, ör. `metrics.http_req_duration.p(95)`; dizi elemanı için sayı.
    pub path: String,
    /// Mutlak üst sınır.
    #[serde(default)]
    pub max: Option<f64>,
    /// Mutlak alt sınır (ör. throughput).
    #[serde(default)]
    pub min: Option<f64>,
    /// Referansa göre izin verilen en fazla kötüleşme (yüzde).
    #[serde(default)]
    pub max_regression_percent: Option<f64>,
    /// Büyük değer daha iyiyse (throughput) `true`; varsayılan küçük değer daha iyi (süre, bellek).
    #[serde(default)]
    pub higher_is_better: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SqlDialect {
    #[default]
    Postgres,
    Mysql,
    Generic,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MigrationsConfig {
    /// Migration dosyaları (glob). Boşsa yaygın düzenler: `**/migrations/**/*.sql`,
    /// `**/db/migration/**/*.sql` (Flyway), `**/db/changelog/**/*.sql` (Liquibase).
    #[serde(default)]
    pub paths: Vec<String>,
    /// SQL lehçesi; kilit kuralları buna göre (varsayılan `postgres`).
    #[serde(default)]
    pub dialect: SqlDialect,
    /// Bu kurallar uygulanmaz, ör. `["migration:rename"]` (bilinçli bir istisna için waiver tercih edin).
    #[serde(default)]
    pub disable: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThreatModelConfig {
    /// Threat model belgesi (köke göre), ör. `docs/threat-model.md`.
    pub document: String,
    /// Bu dosyalardaki her değişiklik hassastır (glob), ör. `src/auth/**`.
    #[serde(default)]
    pub sensitive_paths: Vec<String>,
    /// Eklenen satırlarda bu kalıplardan biri geçerse değişiklik hassastır (regex). Boşsa yerleşik
    /// kalıplar kullanılır (kimlik doğrulama, yetkilendirme, kripto, yeni endpoint, dosya/komut
    /// erişimi, deserialization).
    #[serde(default)]
    pub sensitive_patterns: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApiCompatConfig {
    /// Sözleşme dosyaları (glob): OpenAPI/Swagger (`.yaml`, `.yml`, `.json`) ve Protobuf (`.proto`).
    pub specs: Vec<String>,
    /// OpenAPI `info.version`'ın major numarası artırıldıysa kırıcı değişikliğe izin verilir.
    #[serde(default = "default_true")]
    pub allow_major_version_bump: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureConfig {
    pub rules: Vec<ArchitectureRule>,
}

/// `from` dosyaları `forbid` hedeflerine bağımlı olamaz (`allow` istisnadır).
///
/// Hedefler: göreli import'lar depo yoluna çözülür ve yol glob'uyla eşlenir (`src/infra/**`);
/// `pkg:` önekli hedefler import'un yazıldığı biçimle eşlenir (`pkg:axios`, `pkg:java.sql.*`,
/// `pkg:crate::infra::*`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ArchitectureRule {
    pub name: String,
    pub from: Vec<String>,
    pub forbid: Vec<String>,
    #[serde(default)]
    pub allow: Vec<String>,
    /// Agent'a gösterilecek gerekçe.
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CoverageFormat {
    /// Uzantıdan ve içerikten anlaşılır.
    #[default]
    Auto,
    Lcov,
    Cobertura,
    Jacoco,
}

/// Coverage doğrulayıcısı: yalnızca değişikliğin eklediği ya da değiştirdiği satırlar ölçülür.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CoverageConfig {
    /// Raporu üreten komut (argv, kabuk yok), ör. `["npx", "vitest", "run", "--coverage"]`.
    /// Boşsa rapor analizden önce üretilmiş sayılır.
    #[serde(default)]
    pub command: Vec<String>,
    /// Rapor dosyası (köke göre), ör. `coverage/lcov.info`.
    pub report: String,
    #[serde(default)]
    pub format: CoverageFormat,
    /// Değişen satırlar için en düşük coverage yüzdesi.
    #[serde(default = "default_min_coverage")]
    pub minimum: f64,
    /// Bu glob'lara uyan değişen dosyalar raporda hiç yoksa "test edilmemiş dosya" bulgusu üretilir.
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
}

fn default_min_coverage() -> f64 {
    80.0
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("konfigürasyon okunamadı ({0}): {1}")]
    Io(PathBuf, std::io::Error),
    #[error("konfigürasyon ayrıştırılamadı ({0}): {1}")]
    Parse(PathBuf, String),
}

impl ProjectConfig {
    pub fn path_for(repo_root: &Path) -> PathBuf {
        repo_root.join(CONFIG_DIR).join(CONFIG_FILE)
    }

    /// Dosya yoksa varsayılan konfigürasyonu döner.
    pub fn load(repo_root: &Path) -> Result<Self, ConfigError> {
        let path = Self::path_for(repo_root);
        match std::fs::read_to_string(&path) {
            Ok(s) => Self::parse(&s).map_err(|e| ConfigError::Parse(path, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(ConfigError::Io(path, e)),
        }
    }

    pub fn parse(yaml: &str) -> Result<Self, String> {
        // Belge kök anahtarı `qualityagent:` altında olabilir (MVP §15 örneği).
        let v: serde_yaml::Value = serde_yaml::from_str(yaml).map_err(|e| e.to_string())?;
        let inner = v.get("qualityagent").cloned().unwrap_or(v);
        serde_yaml::from_value(inner).map_err(|e| e.to_string())
    }

    /// Repository policy katmanına dönüştürür.
    pub fn to_layer(&self) -> PolicyLayer {
        PolicyLayer {
            name: "repository".into(),
            overrides: PolicyOverrides {
                profile: self.profile.clone(),
                required_providers: self.enforcement.required_providers.clone(),
                allow_waivers: self.enforcement.allow_waivers,
                waiver_max_days: self.enforcement.waiver_max_days,
                require_waiver_approver: self.enforcement.require_waiver_approver,
                waiver_approvers: self.enforcement.waiver_approvers.clone(),
                new_issue_policy: self.enforcement.policy,
                max_repair_loops: self.enforcement.max_repair_loops,
                minimum_assurance: self.sonar.minimum_assurance,
                baseline_unavailable: self.sonar.baseline_unavailable,
                blocking_severity: self.enforcement.blocking_severity,
                requested_mode: self.enforcement.mode,
                allow_unverified_override: self.enforcement.allow_unverified_override,
                no_progress_threshold: self.enforcement.no_progress_threshold,
                exclusions: (!self.exclusions.is_empty()).then(|| self.exclusions.clone()),
                runtime_permissions: self.runtime_permissions.clone(),
                report_only: self.enforcement.report_only.clone(),
                ..Default::default()
            },
            locked: Default::default(),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::policy::resolve;

    const EXAMPLE: &str = r#"
qualityagent:
  version: 1
  enforcement:
    mode: strict
    policy: ZERO_NEW_ISSUES
    maxRepairLoops: 3
  sonar:
    provider: ide-bridge
    minimumAssurance: IDE_CONNECTED
    baselineUnavailable: BLOCK_UNTIL_BASELINE
    idePort: auto
"#;

    #[test]
    fn unknown_keys_are_rejected() {
        assert!(ProjectConfig::parse(EXAMPLE).is_err(), "idePort bilinmeyen anahtar");
    }

    #[test]
    fn parses_nested_document_and_builds_layer() {
        let c = ProjectConfig::parse(&EXAMPLE.replace("idePort", "ideBridgePort")).unwrap();
        assert_eq!(c.enforcement.max_repair_loops, Some(3));
        let p = resolve(&[c.to_layer()]).unwrap();
        assert_eq!(p.max_repair_loops, 3);
        assert_eq!(p.minimum_assurance, AssuranceLevel::IdeConnected);
    }

    #[test]
    fn missing_file_gives_defaults() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(ProjectConfig::load(dir.path()).unwrap(), ProjectConfig::default());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod example_tests {
    use super::*;

    #[test]
    fn shipped_example_config_parses() {
        let c = ProjectConfig::parse(include_str!("../../../../config/qualityagent.example.yaml")).expect("example config");
        assert_eq!(c.enforcement.max_repair_loops, Some(5));
        assert_eq!(c.sonar.mcp_server.as_ref().map(|m| m.token_env.as_str()), Some("SONARQUBE_TOKEN"));
        assert_eq!(c.llm_gateway.upstream_key_env.as_deref(), Some("COMPANY_LLM_API_KEY"));
        crate::resolve(&[c.to_layer()]).expect("resolves");
    }
}
