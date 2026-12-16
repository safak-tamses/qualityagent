//! `qualityagent`: yerel Core daemon'u ve komut satırı.
//!
//! - `qualityagent serve` — daemon (API + opsiyonel LLM gateway)
//! - `qualityagent session start|list|show`, `validate`, `promote`, `cancel`, `cleanup`
//! - `qualityagent doctor` — kurulum kontrolü
//! - `qualityagent ci --base origin/main` — pipeline'da PR/merge gate'i (0 PASS, 1 FAIL, 2 UNKNOWN)
//! - `qualityagent setup` — SonarQube MCP Server jar'ını hash doğrulamalı kurar, SAST motorunu kontrol eder
//! - `qualityagent secret set|status <NAME>` — token'ı OS kimlik deposuna yazar (stdin'den)
//! - `qualityagent schema --out schemas/` — sözleşmelerin JSON Schema'ları

mod acp;
mod campaign;
mod ci;
mod client;
mod cp;
mod doctor;
mod evidence;
mod mcp;
mod metrics;
mod notes;
mod notify;
mod plugin_cmd;
mod policy_cmd;
mod provenance;
mod release;
mod schema;
mod serve;
mod server;
mod setup;
mod suggest;
mod telemetry;
mod waiver;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use client::Client;
use qa_domain::{IsolationStrategy, QualitySession};
use qa_ipc::*;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(name = "qualityagent", version, about = "QualityAgent — deterministic quality gate for AI coding agents")]
struct Cli {
    /// Durum dizini (varsayılan ~/.qualityagent).
    #[arg(long, global = true, env = "QUALITYAGENT_HOME")]
    home: Option<PathBuf>,
    /// Makine tarafından okunacak JSON çıktısı.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Core daemon'u başlatır.
    Serve(serve::ServeArgs),
    /// Daemon ve provider durumunu gösterir.
    Status,
    #[command(subcommand)]
    Session(SessionCmd),
    /// Oturumu elle doğrular (döngü ilerlemez).
    Validate {
        id: String,
    },
    /// PASS almış oturumu aktarır ya da (policy izin veriyorsa) bilinçli override yapar.
    Promote {
        id: String,
        #[arg(long = "override")]
        override_unverified: bool,
        #[arg(long)]
        justification: Option<String>,
    },
    Cancel {
        id: String,
    },
    /// Bitmiş bir oturumun candidate worktree'sini siler.
    Cleanup {
        id: String,
    },
    /// Kurulumu kontrol eder.
    Doctor {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Destek paketi yazar (kontroller, etkin policy, son kararlar, günlük sonu; kaynak kod ve
        /// secret içermez). Değer verilmezse çalışma dizinine `qualityagent-support-<zaman>.json`.
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        bundle: Option<PathBuf>,
    },
    /// CI/PR gate: checkout'u hedef dala göre doğrular. Çıkış: 0 PASS, 1 FAIL, 2 UNKNOWN, 3 hata.
    Ci {
        /// Hedef dal ya da commit (ör. origin/main); birleşme tabanına göre karşılaştırılır. `auto`:
        /// GitHub Actions, GitLab CI, Azure Pipelines, Jenkins ve Bitbucket ortamından bulunur.
        #[arg(long, default_value = "auto")]
        base: String,
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Doğrulayıcılar: auto | secrets | sast | sca | iac | pattern (virgülle birden fazla).
        #[arg(long, default_value = "auto")]
        provider: String,
        /// Zorunlu doğrulayıcıları policy'nin yerine bu liste ile belirler (ör. secrets,sast).
        #[arg(long)]
        require: Option<String>,
        /// Policy profili: fast-feedback | standard | strict-enterprise.
        #[arg(long)]
        profile: Option<String>,
        /// SARIF 2.1.0 raporunun yazılacağı dosya (GitHub code scanning).
        #[arg(long)]
        sarif: Option<PathBuf>,
        /// GitLab Code Quality raporu (`artifacts:reports:codequality`).
        #[arg(long)]
        gitlab_codequality: Option<PathBuf>,
        /// JUnit XML raporu (Jenkins, Azure DevOps, GitLab, Bitbucket test sonuçları).
        #[arg(long)]
        junit: Option<PathBuf>,
        /// Markdown özeti (PR yorumu, step summary). GitHub Actions'ta verilmezse
        /// `$GITHUB_STEP_SUMMARY`'ye eklenir.
        #[arg(long)]
        summary: Option<PathBuf>,
        /// Doğrulayıcı başına zaman aşımı (sn).
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        /// Kurum policy dosyası: yol, file:// ya da https:// URL.
        #[arg(long, env = "QUALITYAGENT_ORG_POLICY")]
        org_policy: Option<String>,
    },
    /// Agent'lar için MCP sunucusu (stdio): check_changes, gate_status, effective_policy, quality_metrics.
    Mcp {
        /// Doğrulayıcılar: auto | secrets | sast | sca | iac | pattern (virgülle birden fazla).
        #[arg(long, default_value = "auto")]
        provider: String,
        /// Doğrulayıcı başına zaman aşımı (sn).
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// ACP proxy'si: editör ile ACP agent'ı arasında; her turu gate'ten geçirir.
    /// Örn. `qualityagent acp -- gemini --experimental-acp`. Daemon çalışıyor olmalı.
    Acp {
        /// Agent komutu ve argümanları.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true, required = true)]
        agent: Vec<String>,
    },
    /// Etkin policy ve kurum policy'si.
    #[command(subcommand)]
    Policy(PolicyCmd),
    /// Çalışma zamanı bağımlılıklarını kurar (SonarQube MCP Server jar'ı, SHA-256 doğrulamalı).
    Setup {
        /// Sabitlenmiş sürüm yerine başka bir MCP Server sürümü (SonarSource'un .sha256'sı ile doğrulanır).
        #[arg(long)]
        sonar_mcp_version: Option<String>,
    },
    /// Sözleşmelerin JSON Schema'larını yazar.
    Schema {
        #[arg(long, default_value = "schemas")]
        out: PathBuf,
    },
    /// Managed Runtime: QualityAgent'ın kendi agent'ı ile görevi candidate worktree'de çalıştırır (Strict).
    Run {
        prompt: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        max_steps: Option<u32>,
    },
    /// Daemon'u durdurur.
    Stop,
    /// Gizli değerler (ör. SONARQUBE_TOKEN) için OS kimlik deposu.
    #[command(subcommand)]
    Secret(SecretCmd),
    /// Bulgu istisnaları (`.qualityagent-waivers.yaml`): ekle ve listele.
    #[command(subcommand)]
    Waiver(WaiverCmd),
    /// Ürün ölçütleri: yakalama ve otomatik düzeltme oranı, düzeltme turu, en sık kurallar, süreler.
    Metrics {
        /// Son N gün (varsayılan 30; 0 = bütün kayıtlar).
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
    /// Değişiklik etki grafiği: değişen dosyalara bağımlı dosyalar ve seçilen regresyon testleri.
    Impact {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Karşılaştırma tabanı (varsayılan HEAD; CI'da ör. `origin/main`).
        #[arg(long, default_value = "HEAD")]
        base: String,
        /// Yalnızca test dosyalarını satır satır yazar (test aracına argüman olarak vermek için).
        #[arg(long)]
        tests_only: bool,
        /// Bu deponun paketini kullanan başka bir deponun yerel kopyası (birden fazla verilebilir):
        /// değişen modülleri import eden dosyalar listelenir.
        #[arg(long)]
        consumer: Vec<PathBuf>,
    },
    /// Artifact kanıtı: SLSA provenance + kalite gate kararı (in-toto, DSSE, Ed25519).
    #[command(subcommand)]
    Provenance(ProvenanceCmd),
    /// Production telemetrisinden geri besleme: olayları dosyalara, commit'lere ve oturumlara bağlar.
    #[command(subcommand)]
    Telemetry(TelemetryCmd),
    /// AI kodunun izlenebilirliği: commit'lere atıf notu (git notes), satır düzeyinde blame, AI payı raporu.
    #[command(subcommand)]
    Notes(NotesCmd),
    /// Güvenlik borcu kampanyası: eski bulguları gruplar halinde agent'a düzeltme görevi olarak verir.
    #[command(subcommand)]
    Campaign(CampaignCmd),
    /// Sürüm hazırlığı: gate, waiver'lar, changelog, artifact kanıtları.
    #[command(subcommand)]
    Release(ReleaseCmd),
    /// İmzalı doğrulayıcı plugin'leri: anahtar, imza, paket, kurulum, registry, uyumluluk testi.
    #[command(subcommand)]
    Plugin(PluginCmd),
    /// Control plane: kanıt gönderme ve rollout'taki kurum policy'sini indirme.
    #[command(subcommand)]
    Cp(CpCmd),
    /// Compliance kanıt paketi: oturumlar, gate kararları, policy ve kontrol ifadeleri (SHA-256 / HMAC).
    #[command(subcommand)]
    Evidence(EvidenceCmd),
    /// Lockfile'lardan CycloneDX 1.5 SBOM üretir (dış araç gerekmez).
    Sbom {
        #[arg(default_value = ".")]
        path: PathBuf,
        /// Çıktı dosyası; verilmezse stdout.
        #[arg(long, short)]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum PolicyCmd {
    /// Etkin policy'yi, katmanları ve kurumun kilitlediği alanları gösterir.
    Show {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
    /// Kurum policy'sini indirir (`~/.qualityagent/org-policy.yaml`). Yönetilen sistem dosyası önce gelir.
    Pull {
        /// https:// URL
        url: String,
        /// Beklenen SHA-256 (önerilir).
        #[arg(long)]
        sha256: Option<String>,
    },
    /// Audit kayıtlarından policy önerileri: ölü ya da tekrar eden waiver'lar, zorlamaya hazır
    /// `reportOnly` kuralları, agent'ın düzeltemediği kurallar. Hiçbir şeyi değiştirmez.
    Suggest {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
}

#[derive(Subcommand)]
enum ProvenanceCmd {
    /// Artifact'lar için imzalı kanıt üretir (`.intoto.jsonl`).
    Attest {
        /// Build çıktıları.
        #[arg(required = true)]
        artifacts: Vec<PathBuf>,
        /// HEAD için `qualityagent ci --json` çıktısı.
        #[arg(long)]
        gate: PathBuf,
        /// Ed25519 özel anahtar dosyası (`qualityagent plugin keygen`); yoksa `QUALITYAGENT_ATTESTATION_KEY`.
        #[arg(long)]
        key: Option<PathBuf>,
        #[arg(short, long, default_value = "qualityagent.intoto.jsonl")]
        out: PathBuf,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Kanıtı doğrular: imza, artifact özeti, commit ve gate kararı.
    Verify {
        #[arg(required = true)]
        artifacts: Vec<PathBuf>,
        #[arg(long)]
        bundle: Vec<PathBuf>,
        /// Beklenen commit (ön ek olabilir).
        #[arg(long)]
        commit: Option<String>,
        /// Ek güvenilen anahtar (policy'deki `trustedAttestationKeys`'e ek).
        #[arg(long)]
        trust: Vec<String>,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum TelemetryCmd {
    /// Hata olaylarını (Sentry dışa aktarımı ya da genel JSON/JSON Lines) içe aktarır; `-` = stdin.
    Import {
        file: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
        /// Hotspot dosyası (varsayılan `<depo>/.qualityagent/hotspots.json`).
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Hotspot dosyaları ve gate'ten kaçan hataların agent başına özeti.
    Report {
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        file: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum CampaignCmd {
    /// Depodaki eski bulguları seçilen kurala göre bulur ve dosya gruplarına böler.
    Plan {
        /// Kampanya adı (harf, rakam, - ve _).
        name: String,
        /// Kural glob'u ya da provider kimliği (birden fazla verilebilir), ör. `javascript:S4790`, `osv:*`.
        #[arg(long, required = true)]
        rule: Vec<String>,
        /// Yalnızca bu yol glob'undaki dosyalar.
        #[arg(long)]
        only: Option<String>,
        /// Grup başına en fazla dosya.
        #[arg(long, default_value_t = 5)]
        batch_files: usize,
        #[arg(long, default_value = "auto")]
        provider: String,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// İlk açık grubun agent'a verilecek görev metni.
    Next {
        name: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Açık grupları yeniden analiz eder; bulgusu kalmayan grupları kapatır.
    Status {
        name: String,
        #[arg(long, default_value = "auto")]
        provider: String,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum NotesCmd {
    /// Commit'e AI atıf notu yazar (`refs/notes/qualityagent`): hangi dosyayı hangi agent, hangi
    /// gate'ten geçmiş oturumda yazdı.
    Add {
        #[arg(default_value = "HEAD")]
        rev: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        quiet: bool,
    },
    /// Commit'in atıf notu.
    Show {
        #[arg(default_value = "HEAD")]
        rev: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Dosyanın satırları: commit ve (varsa) satırı yazan agent ile oturum.
    Blame { file: PathBuf },
    /// Aralıktaki commit'lerde eklenen satırların AI payı, agent başına (ör. `v1.2.0..HEAD`).
    Report {
        #[arg(default_value = "HEAD")]
        range: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Her commit'ten sonra notu otomatik ekleyen git `post-commit` hook'unu kurar.
    InstallHook {
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// HEAD'in sürüme hazır olup olmadığını denetler. Çıkış: 0 hazır, 1 hazır değil, 2 kanıt eksik.
    Check {
        /// Önceki sürüm (etiket ya da commit).
        #[arg(long)]
        from: String,
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, default_value = "auto")]
        provider: String,
        #[arg(long)]
        require: Option<String>,
        #[arg(long)]
        profile: Option<String>,
        #[arg(long)]
        artifact: Vec<PathBuf>,
        /// Kanıt dosyaları (`qualityagent provenance attest`).
        #[arg(long)]
        bundle: Vec<PathBuf>,
        #[arg(long)]
        trust: Vec<String>,
        /// Bu kadar gün içinde dolacak waiver'lar uyarıdır.
        #[arg(long, default_value_t = 14)]
        warn_days: i64,
        #[arg(long, default_value_t = 600)]
        timeout: u64,
        #[arg(long, env = "QUALITYAGENT_ORG_POLICY")]
        org_policy: Option<String>,
    },
}

#[derive(Subcommand)]
enum PluginCmd {
    /// Ed25519 imza anahtarı üretir.
    Keygen {
        #[arg(long, default_value = "qualityagent-plugin.key")]
        out: PathBuf,
    },
    /// Plugin dizinindeki dosyaların özetlerini manifest'e yazar ve imzalar.
    Sign {
        dir: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// İmzayı ve dosyaları doğrular (policy'deki `trustedPluginKeys` ile).
    Verify {
        dir: PathBuf,
        /// Ek güvenilen anahtar.
        #[arg(long)]
        trust: Vec<String>,
    },
    /// Tek dosyalık paket üretir ve registry girdisini yazar.
    Pack {
        dir: PathBuf,
        #[arg(short, long)]
        out: PathBuf,
        #[arg(long)]
        trust: Vec<String>,
    },
    /// Dizinden, paketten (yol ya da https) ya da registry'den kurar.
    Install {
        /// Dizin, paket ya da (`--registry` ile) plugin adı.
        source: String,
        #[arg(long)]
        registry: Option<String>,
        #[arg(long)]
        version: Option<String>,
        #[arg(long)]
        trust: Vec<String>,
    },
    /// Kurulu plugin'ler ve izinleri.
    List,
    /// Uyumluluk test seti: plugin'i sandbox içinde `qualityagent-provider/v1` sözleşmesine karşı dener.
    Test { dir: PathBuf },
}

#[derive(Subcommand)]
enum CpCmd {
    /// Kanıt belgesini takım token'ıyla gönderir (`QUALITYAGENT_CP_TOKEN`).
    Push {
        #[arg(long, env = "QUALITYAGENT_CP_URL")]
        url: String,
        /// Yalnızca bu deponun oturumları.
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
    /// Rollout'un bu depo için seçtiği kurum policy'sini indirir ve kurar.
    PullPolicy {
        #[arg(long, env = "QUALITYAGENT_CP_URL")]
        url: String,
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum EvidenceCmd {
    /// Kanıt belgesini üretir (`QUALITYAGENT_EVIDENCE_KEY` varsa HMAC ile imzalar).
    Export {
        /// Son N gün (0 = bütün kayıtlar).
        #[arg(long, default_value_t = 90)]
        days: u32,
        /// Yalnızca bu deponun oturumları; etkin policy de bu depo için.
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Çıktı dosyası (varsayılan: stdout).
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Bir kanıt belgesinin özetini (ve anahtar varsa HMAC'ini) doğrular.
    Verify { file: PathBuf },
    /// Saklama süresi dolan, sonuçlanmış oturumları yerel audit kaydından siler.
    /// Varsayılan süre policy'deki `auditRetentionDays`'tir (daemon bunu günde bir uygular).
    Prune {
        #[arg(long)]
        days: Option<u32>,
    },
}

#[derive(Subcommand)]
enum WaiverCmd {
    /// Waiver ekler (çalışma ağacına). Hedef dala birleştikten sonra etkili olur.
    Add {
        /// Kural kimliği ya da glob, ör. `javascript:S4790` veya `qa.weak-hash.*`.
        #[arg(long)]
        rule: String,
        /// Yol glob'u (depo köküne göre).
        #[arg(long, default_value = "**")]
        file: String,
        #[arg(long)]
        reason: String,
        #[arg(long)]
        approved_by: Option<String>,
        /// Son geçerlilik günü (YYYY-MM-DD).
        #[arg(long)]
        expires: String,
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
    /// Waiver'ları durumlarıyla listeler.
    List {
        #[arg(default_value = ".")]
        path: PathBuf,
    },
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Değeri stdin'den okur ve OS kimlik deposuna yazar (macOS Keychain / Linux Secret Service).
    Set { name: String },
    /// Değerin bulunup bulunmadığını gösterir (değeri yazdırmaz).
    Status { name: String },
}

#[derive(Subcommand)]
enum SessionCmd {
    /// Yeni oturum. Worktree izolasyonunda agent'ı yazdırılan candidate dizininde başlatın.
    Start {
        #[arg(default_value = ".")]
        path: PathBuf,
        #[arg(long, default_value = "claude-code")]
        adapter: String,
        /// worktree | snapshot-revert
        #[arg(long, default_value = "worktree")]
        isolation: String,
        #[arg(long)]
        external_id: Option<String>,
    },
    List {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    Show {
        id: String,
    },
}

fn print<T: serde::Serialize>(json: bool, v: &T, human: impl FnOnce(&T)) {
    if json {
        println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
    } else {
        human(v);
    }
}

fn show_session(v: &SessionView) {
    let s = &v.session;
    println!("session     {}", s.id);
    println!("state       {:?}", s.state);
    println!("adapter     {}", s.agent.adapter);
    println!("isolation   {:?}", s.isolation);
    println!("mode        {:?} (requested {:?})", v.mode.effective, v.mode.requested);
    if !v.mode.missing_for_strict.is_empty() {
        println!("            strict needs: {}", v.mode.missing_for_strict.join(", "));
    }
    println!("repo        {}", s.repo_root);
    println!("candidate   {}", s.candidate_root);
    println!("repairs     {}/{}", s.repair_count, s.max_repair_loops);
    if let Some(d) = &v.latest_decision {
        println!("last gate   {:?} ({} blocking)", d.outcome, d.blocking_findings.len());
        for f in &d.blocking_findings {
            println!("  - {}:{} {} [{}]", f.location.path, f.location.start_line.unwrap_or(0), f.message, f.source.rule_id);
        }
    }
    if let Some(p) = &v.candidate_patch {
        println!("patch       {p}");
    }
}

fn show_event(r: &EventResponse) {
    if let Some(d) = &r.decision {
        println!("gate: {:?}", d.outcome);
    }
    match &r.directive {
        Directive::Allow { message: Some(m) } => println!("{m}"),
        Directive::Allow { message: None } => println!("ok"),
        Directive::Continue { reason } | Directive::Deny { reason } => println!("{reason}"),
    }
    if let Some(s) = r.state {
        println!("state: {s:?}");
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let home = cli.home.clone().unwrap_or_else(home_dir);
    let json = cli.json;
    match cli.cmd {
        Cmd::Serve(args) => {
            tracing_subscriber::fmt()
                .with_env_filter(tracing_subscriber::EnvFilter::try_from_env("QUALITYAGENT_LOG").unwrap_or_else(|_| "info".into()))
                .with_writer(std::io::stderr)
                .init();
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(serve::serve(home, args))
        }
        Cmd::Status => {
            let c = Client::connect(&home)?;
            let caps: CapabilitiesResponse = c.get("/capabilities")?;
            print(json, &caps, |caps| {
                println!("QualityAgent {} (pid {}, port {})", caps.version, c.info().pid, c.info().port);
                if let Some(g) = &c.info().gateway_url {
                    println!("LLM gateway: {g}");
                }
                if caps.providers.is_empty() {
                    println!("providers: none (gate is fail-closed: every validation is UNKNOWN)");
                }
                for p in &caps.providers {
                    println!("provider {} ({}): {:?}", p.id, p.display_name, p.health);
                }
            });
            Ok(())
        }
        Cmd::Session(SessionCmd::Start { path, adapter, isolation, external_id }) => {
            let c = Client::connect(&home)?;
            let iso = match isolation.as_str() {
                "worktree" => IsolationStrategy::Worktree,
                "snapshot-revert" | "snapshot" => IsolationStrategy::SnapshotRevert,
                o => anyhow::bail!("unknown isolation {o}"),
            };
            let path = std::fs::canonicalize(&path)?;
            let v: SessionView = c.post(
                "/sessions",
                &CreateSessionRequest {
                    path: path.to_string_lossy().into(),
                    adapter,
                    external_session_id: external_id,
                    isolation: Some(iso),
                    prompt_hash: None,
                },
            )?;
            print(json, &v, |v| {
                show_session(v);
                if v.session.isolation == IsolationStrategy::Worktree {
                    println!("\nStart your agent in the candidate workspace:\n  cd {}", v.session.candidate_root);
                }
            });
            Ok(())
        }
        Cmd::Session(SessionCmd::List { limit }) => {
            let c = Client::connect(&home)?;
            let l: Vec<QualitySession> = c.get(&format!("/sessions?limit={limit}"))?;
            print(json, &l, |l| {
                for s in l {
                    println!(
                        "{}  {:<13} {:<15} {:<9} {}",
                        s.id,
                        format!("{:?}", s.state),
                        s.agent.adapter,
                        format!("{:?}", s.enforcement),
                        s.repo_root
                    );
                }
            });
            Ok(())
        }
        Cmd::Session(SessionCmd::Show { id }) => {
            let v: SessionView = Client::connect(&home)?.get(&format!("/sessions/{id}"))?;
            print(json, &v, show_session);
            Ok(())
        }
        Cmd::Validate { id } => {
            let r: EventResponse = Client::connect(&home)?.post(&format!("/sessions/{id}/validate"), &serde_json::json!({}))?;
            print(json, &r, show_event);
            Ok(())
        }
        Cmd::Promote { id, override_unverified, justification } => {
            let r: PromoteResponse =
                Client::connect(&home)?.post(&format!("/sessions/{id}/promote"), &PromoteRequest { override_unverified, justification })?;
            print(json, &r, |r| {
                println!("{:?}: {} file(s){}", r.state, r.files.len(), if r.overridden { " (OVERRIDDEN, audited)" } else { "" })
            });
            Ok(())
        }
        Cmd::Cancel { id } => {
            let v: SessionView = Client::connect(&home)?.post(&format!("/sessions/{id}/cancel"), &serde_json::json!({}))?;
            print(json, &v, show_session);
            Ok(())
        }
        Cmd::Cleanup { id } => {
            let _: serde_json::Value = Client::connect(&home)?.post(&format!("/sessions/{id}/cleanup"), &serde_json::json!({}))?;
            println!("removed");
            Ok(())
        }
        Cmd::Doctor { path, bundle: Some(out) } => {
            let out = doctor::bundle(&home, &path, (!out.as_os_str().is_empty()).then_some(out.as_path()))?;
            println!("wrote {} (no source code or secrets; review it before sending)", out.display());
            Ok(())
        }
        Cmd::Doctor { path, bundle: None } => doctor::run(&home, &path, json),
        Cmd::Mcp { provider, timeout } => {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(mcp::serve(&home, &provider, std::time::Duration::from_secs(timeout)))
        }
        Cmd::Acp { agent } => {
            let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
            rt.block_on(acp::run(&home, &agent))
        }
        Cmd::Policy(PolicyCmd::Show { path }) => policy_cmd::show(&home, &path, json),
        Cmd::Policy(PolicyCmd::Pull { url, sha256 }) => policy_cmd::pull(&home, &url, sha256.as_deref()),
        Cmd::Policy(PolicyCmd::Suggest { path, days }) => suggest::run(&home, &path, days, json),
        Cmd::Ci { base, path, provider, require, profile, sarif, gitlab_codequality, junit, summary, timeout, org_policy } => {
            let code = match ci::run(
                &home,
                ci::CiArgs {
                    path: &path,
                    base: &base,
                    provider: &provider,
                    require: require.as_deref(),
                    profile: profile.as_deref(),
                    sarif: sarif.as_deref(),
                    gitlab_codequality: gitlab_codequality.as_deref(),
                    junit: junit.as_deref(),
                    summary: summary.as_deref(),
                    timeout_secs: timeout,
                    json,
                    org_policy: org_policy.as_deref(),
                },
            ) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("error: {e:#}");
                    3
                }
            };
            std::process::exit(code);
        }
        Cmd::Setup { sonar_mcp_version } => setup::run(&home, sonar_mcp_version.as_deref()),
        Cmd::Schema { out } => schema::write_all(&out),
        Cmd::Run { prompt, path, max_steps } => {
            let c = Client::connect(&home)?;
            let path = std::fs::canonicalize(&path)?;
            let v: SessionView = c.post("/runtime/runs", &serde_json::json!({"path": path, "prompt": prompt, "maxSteps": max_steps}))?;
            eprintln!("session {} ({:?}); candidate {}", v.session.id, v.mode.effective, v.session.candidate_root);
            loop {
                std::thread::sleep(std::time::Duration::from_millis(700));
                let r: serde_json::Value = c.get(&format!("/runtime/runs/{}", v.session.id))?;
                if r["running"] == true {
                    continue;
                }
                if json {
                    println!("{}", serde_json::to_string_pretty(&r)?);
                } else if let Some(e) = r["error"].as_str() {
                    anyhow::bail!("run failed: {e}");
                } else {
                    let rep = &r["report"];
                    println!("{}", rep["finalMessage"].as_str().unwrap_or(""));
                    println!("state: {}  llm calls: {}  gate rounds: {}", rep["state"], rep["llmCalls"], rep["gateRounds"]);
                    println!("transcript: {}", rep["transcript"].as_str().unwrap_or(""));
                }
                break;
            }
            Ok(())
        }
        Cmd::Waiver(WaiverCmd::Add { rule, file, reason, approved_by, expires, path }) => waiver::add(waiver::AddArgs {
            home: &home,
            path: &path,
            rule: &rule,
            file_glob: &file,
            reason: &reason,
            approved_by: approved_by.as_deref(),
            expires: &expires,
        }),
        Cmd::Waiver(WaiverCmd::List { path }) => waiver::list(&home, &path, json),
        Cmd::Metrics { days } => metrics::run(&home, days, json),
        Cmd::Campaign(CampaignCmd::Plan { name, rule, only, batch_files, provider, timeout, path }) => campaign::run_plan(
            &home,
            campaign::PlanArgs {
                path: &path,
                name: &name,
                rules: &rule,
                path_glob: only.as_deref(),
                files_per_batch: batch_files,
                provider: &provider,
                timeout: std::time::Duration::from_secs(timeout),
            },
        ),
        Cmd::Campaign(CampaignCmd::Next { name, path }) => campaign::run_next(&path, &name),
        Cmd::Campaign(CampaignCmd::Status { name, provider, timeout, path }) => {
            campaign::run_status(&home, &path, &name, &provider, std::time::Duration::from_secs(timeout), json)
        }
        Cmd::Notes(c) => {
            let root_of = |p: &Path| qa_workspace::Git::new(p).toplevel().context("not a git repository");
            match c {
                NotesCmd::Add { rev, path, quiet } => {
                    let root = root_of(&path)?;
                    match notes::add(&home, &root, &rev)? {
                        Some(n) if json => println!("{}", serde_json::to_string_pretty(&n)?),
                        Some(n) => {
                            for s in n["sessions"].as_array().into_iter().flatten() {
                                println!(
                                    "{} {} ({}): {}",
                                    s["agent"].as_str().unwrap_or("?"),
                                    s["sessionId"].as_str().unwrap_or("?"),
                                    s["outcome"].as_str().unwrap_or("?"),
                                    s["files"].as_array().map(|f| f.len()).unwrap_or(0).to_string() + " file(s)"
                                );
                            }
                        }
                        None if !quiet => println!("no gated AI session matches the files of {rev}; no note written"),
                        None => {}
                    }
                }
                NotesCmd::Show { rev, path } => {
                    let root = root_of(&path)?;
                    let n = notes::read_note(&root, &rev).ok_or_else(|| anyhow::anyhow!("{rev} has no QualityAgent note"))?;
                    println!("{}", serde_json::to_string_pretty(&n)?);
                }
                NotesCmd::Blame { file } => {
                    let abs = std::fs::canonicalize(&file).with_context(|| file.display().to_string())?;
                    let root = root_of(abs.parent().unwrap_or(Path::new(".")))?;
                    let root = std::fs::canonicalize(&root)?;
                    let rel = abs.strip_prefix(&root).context("file is outside the repository")?.to_string_lossy().replace('\\', "/");
                    let rows = notes::blame(&root, &rel)?;
                    if json {
                        let v: Vec<serde_json::Value> = rows
                            .iter()
                            .map(|(n, c, w, _)| serde_json::json!({"line": n, "commit": c, "agent": w.as_ref().map(|x| &x.0), "sessionId": w.as_ref().map(|x| &x.1)}))
                            .collect();
                        println!("{}", serde_json::to_string_pretty(&v)?);
                    } else {
                        for (n, c, w, code) in rows {
                            let who = w.map(|(a, _)| a).unwrap_or_else(|| "-".into());
                            println!("{n:>5} {c} {who:<16} {code}");
                        }
                    }
                }
                NotesCmd::Report { range, path } => {
                    let r = notes::report(&root_of(&path)?, &range)?;
                    if json {
                        println!("{}", serde_json::to_string_pretty(&r)?);
                    } else {
                        println!(
                            "{range}: {} commit(s), {} with a QualityAgent note; {} of {} added lines by gated AI sessions ({:.0}%)",
                            r["commits"],
                            r["annotatedCommits"],
                            r["aiAddedLines"],
                            r["addedLines"],
                            r["aiShare"].as_f64().unwrap_or(0.0) * 100.0
                        );
                        for (a, n) in r["byAgent"].as_object().into_iter().flatten() {
                            println!("  {a:<18} {n} line(s)");
                        }
                    }
                }
                NotesCmd::InstallHook { path } => {
                    let hook = notes::install_hook(&root_of(&path)?, &std::env::current_exe()?)?;
                    println!("installed {}; share notes with: git push origin refs/notes/{}", hook.display(), notes::NOTES_REF);
                }
            }
            Ok(())
        }
        Cmd::Telemetry(TelemetryCmd::Import { file, path, out }) => {
            let root = qa_workspace::Git::new(&path).toplevel().context("not a git repository")?;
            let text = if file == "-" {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                s
            } else {
                std::fs::read_to_string(&file).with_context(|| file.clone())?
            };
            let out = out.unwrap_or_else(|| root.join(qa_provider_hotspots::DEFAULT_FILE));
            let r = telemetry::import(&home, &root, &text, &out)?;
            println!(
                "{} incident(s): {} mapped to repository files ({} new), {} escaped after a QualityAgent gate → {}",
                r.total,
                r.resolved,
                r.added,
                r.escaped,
                out.display()
            );
            println!("enable the gate feedback in .qualityagent/config.yaml:  hotspots: {{}}");
            Ok(())
        }
        Cmd::Telemetry(TelemetryCmd::Report { path, file }) => {
            let root = qa_workspace::Git::new(&path).toplevel().context("not a git repository")?;
            let f = file.unwrap_or_else(|| root.join(qa_provider_hotspots::DEFAULT_FILE));
            let h: qa_provider_hotspots::HotspotFile =
                serde_json::from_str(&std::fs::read_to_string(&f).with_context(|| f.display().to_string())?)?;
            let r = telemetry::report(&h);
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("{} incident(s), {} escaped after a QualityAgent gate", r["incidents"], r["escapedAfterGate"]);
                for (agent, n) in r["byAgent"].as_object().into_iter().flatten() {
                    println!("  {agent}: {n}");
                }
                for x in r["files"].as_array().into_iter().flatten() {
                    println!(
                        "  {:<40} {} incident(s), {} after gate",
                        x["path"].as_str().unwrap_or(""),
                        x["incidents"],
                        x["escapedAfterGate"]
                    );
                }
            }
            Ok(())
        }
        Cmd::Provenance(ProvenanceCmd::Attest { artifacts, gate, key, out, path }) => {
            let private = match key {
                Some(k) => std::fs::read_to_string(&k).with_context(|| k.display().to_string())?,
                None => std::env::var("QUALITYAGENT_ATTESTATION_KEY").context("--key or QUALITYAGENT_ATTESTATION_KEY is required")?,
            };
            let gate: serde_json::Value = serde_json::from_slice(&std::fs::read(&gate).with_context(|| gate.display().to_string())?)?;
            let root = qa_workspace::Git::new(&path).toplevel().context("not a git repository")?;
            let env = |k: &str| std::env::var(k).ok();
            let started = qa_domain::Timestamp::now().0;
            let envs = provenance::attest(&provenance::AttestInput {
                root: &root,
                artifacts: &artifacts,
                gate: &gate,
                private_hex: private.trim(),
                env: &env,
                started,
            })?;
            provenance::write_bundle(&out, &envs)?;
            println!(
                "{} written: SLSA provenance + quality gate ({}) for {} artifact(s)",
                out.display(),
                gate["decision"]["outcome"].as_str().unwrap_or("?"),
                artifacts.len()
            );
            Ok(())
        }
        Cmd::Provenance(ProvenanceCmd::Verify { artifacts, bundle, commit, trust, path }) => {
            let root = qa_workspace::Git::new(&path).toplevel().unwrap_or(path);
            let keys = provenance::trusted_keys(&home, &root, &trust)?;
            let mut envs = vec![];
            for b in &bundle {
                envs.extend(provenance::read_bundle(b)?);
            }
            let v = provenance::verify(&envs, &artifacts, &keys, commit.as_deref())?;
            if json {
                println!("{}", serde_json::to_string_pretty(&v)?);
            } else {
                for x in v {
                    println!(
                        "OK {} sha256:{} commit {} gate {} builder {}",
                        x.artifact,
                        &x.sha256[..16],
                        &x.commit[..x.commit.len().min(12)],
                        x.outcome,
                        x.builder
                    );
                }
            }
            Ok(())
        }
        Cmd::Release(ReleaseCmd::Check {
            from,
            path,
            provider,
            require,
            profile,
            artifact,
            bundle,
            trust,
            warn_days,
            timeout,
            org_policy,
        }) => {
            let ci = ci::CiArgs {
                path: &path,
                base: &from,
                provider: &provider,
                require: require.as_deref(),
                profile: profile.as_deref(),
                sarif: None,
                gitlab_codequality: None,
                junit: None,
                summary: None,
                timeout_secs: timeout,
                json,
                org_policy: org_policy.as_deref(),
            };
            let code = match release::check(&home, &release::Args { ci, artifacts: &artifact, bundles: &bundle, trust: &trust, warn_days })
            {
                Ok(r) => {
                    if json {
                        println!("{}", serde_json::to_string_pretty(&r)?);
                    } else {
                        release::print(&r);
                    }
                    r.exit_code()
                }
                Err(e) => {
                    eprintln!("error: {e:#}");
                    3
                }
            };
            std::process::exit(code);
        }
        Cmd::Plugin(PluginCmd::Keygen { out }) => plugin_cmd::keygen(&out),
        Cmd::Plugin(PluginCmd::Sign { dir, key }) => plugin_cmd::sign(&dir, &key),
        Cmd::Plugin(PluginCmd::Verify { dir, trust }) => plugin_cmd::verify(&home, &dir, &trust),
        Cmd::Plugin(PluginCmd::Pack { dir, out, trust }) => plugin_cmd::pack(&home, &dir, &out, &trust),
        Cmd::Plugin(PluginCmd::Install { source, registry, version, trust }) => {
            plugin_cmd::install(&home, &source, registry.as_deref(), version.as_deref(), &trust)
        }
        Cmd::Plugin(PluginCmd::List) => plugin_cmd::list(&home, json),
        Cmd::Plugin(PluginCmd::Test { dir }) => plugin_cmd::test(&dir, json),
        Cmd::Cp(CpCmd::Push { url, repo, days }) => cp::push(&home, &url, repo.as_deref(), days),
        Cmd::Cp(CpCmd::PullPolicy { url, path }) => cp::pull_policy(&home, &url, &path),
        Cmd::Impact { path, base, tests_only, consumer } if !consumer.is_empty() && !tests_only => {
            cross_repo_impact(&path, &base, &consumer, json)
        }
        Cmd::Impact { path, base, tests_only, .. } => impact(&path, &base, tests_only, json),
        Cmd::Evidence(EvidenceCmd::Export { days, repo, out }) => evidence::export(&home, repo.as_deref(), days, out.as_deref()),
        Cmd::Evidence(EvidenceCmd::Verify { file }) => evidence::verify(&file),
        Cmd::Evidence(EvidenceCmd::Prune { days }) => {
            let days = match days {
                Some(d) => d,
                None => qa_policy::resolve(&policy_cmd::base_layers(&home)?.1)?.audit_retention_days,
            };
            if days == 0 {
                anyhow::bail!("no retention period: pass --days N or set auditRetentionDays in the policy");
            }
            let (s, d, e) = qa_audit::Store::open(&home.join("qualityagent.db"))?.prune(&metrics::since_days(days))?;
            println!("removed {s} session(s), {d} decision(s), {e} event(s) older than {days} days");
            Ok(())
        }
        Cmd::Sbom { path, out } => {
            let root = qa_provider_sca::sbom::root_of(&path);
            let bom = qa_provider_sca::sbom::cyclonedx(&root, env!("CARGO_PKG_VERSION"));
            let text = serde_json::to_string_pretty(&bom)? + "\n";
            match out {
                Some(o) => {
                    std::fs::write(&o, text)?;
                    let n = bom["components"].as_array().map_or(0, Vec::len);
                    eprintln!("{n} component(s) written to {}", o.display());
                }
                // Kapanan bir boru (ör. `| head`) hata değildir.
                None => {
                    let _ = std::io::Write::write_all(&mut std::io::stdout(), text.as_bytes());
                }
            }
            Ok(())
        }
        Cmd::Secret(SecretCmd::Set { name }) => {
            let mut line = String::new();
            std::io::stdin().read_line(&mut line)?;
            qa_ipc::store_secret(&name, line.trim_end_matches(['\n', '\r'])).map_err(anyhow::Error::msg)?;
            println!("{name} stored in the OS credential store");
            Ok(())
        }
        Cmd::Secret(SecretCmd::Status { name }) => {
            let set = qa_ipc::secret(&name).is_some();
            if json {
                println!("{}", serde_json::json!({ "name": name, "set": set }));
            } else {
                println!("{name}: {}", if set { "set" } else { "not set" });
            }
            Ok(())
        }
        Cmd::Stop => {
            let _: serde_json::Value = Client::connect(&home)?.post("/shutdown", &serde_json::json!({}))?;
            println!("stopping");
            Ok(())
        }
    }
}

fn changed_since(root: &Path, base: &str) -> Result<Vec<String>> {
    let git = qa_workspace::Git::new(root);
    let mut changed: std::collections::BTreeSet<String> =
        git.run(&["diff", "--name-only", "--no-renames", base, "--"])?.lines().map(str::to_owned).collect();
    changed.extend(git.run(&["ls-files", "--others", "--exclude-standard"])?.lines().map(str::to_owned));
    Ok(changed.into_iter().collect())
}

/// `qualityagent impact --consumer`: değişikliğin bu paketi kullanan diğer depolardaki etkisi.
fn cross_repo_impact(path: &Path, base: &str, consumers: &[PathBuf], json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let changed = changed_since(&root, base)?;
    let pkgs = qa_impact::consumers::packages(&root, &changed);
    anyhow::ensure!(!pkgs.is_empty(), "no package manifest (package.json, pyproject.toml, go.mod, Cargo.toml) at {}", root.display());
    let mut out = vec![];
    for c in consumers {
        let croot = qa_workspace::Git::new(c).toplevel().with_context(|| format!("{} is not a git repository", c.display()))?;
        out.push(qa_impact::consumers::consumer_impact(&pkgs, &croot));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({"packages": pkgs, "consumers": out}))?);
        return Ok(());
    }
    for p in &pkgs {
        println!("{} {}: {} changed module(s)", p.ecosystem, p.import_name, p.changed_modules.len());
    }
    for c in &out {
        let direct = c.uses.iter().filter(|u| u.direct).count();
        println!("{}: {} file(s) import a changed module, {} import the package", c.repo, direct, c.uses.len() - direct);
        for u in &c.uses {
            println!("  {} {}:{}  {}", if u.direct { "direct " } else { "package" }, u.file, u.line, u.import);
        }
    }
    Ok(())
}

/// `qualityagent impact`: `base` ile çalışma ağacı arasındaki değişikliğin etkisi.
fn impact(path: &Path, base: &str, tests_only: bool, json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let changed = changed_since(&root, base)?;
    let i = qa_impact::graph_of(&root).impact(&changed, &qa_impact::test_set(&[]));
    if json {
        println!("{}", serde_json::to_string_pretty(&i)?);
    } else if tests_only {
        for t in &i.tests {
            println!("{t}");
        }
    } else {
        println!("changed ({}):", i.changed.len());
        for c in &i.changed {
            println!("  {c}");
        }
        println!("affected ({}):", i.affected.len());
        for (f, d) in &i.affected {
            println!("  {f}  (distance {d})");
        }
        println!("regression tests ({}):", i.tests.len());
        for t in &i.tests {
            println!("  {t}");
        }
    }
    Ok(())
}
