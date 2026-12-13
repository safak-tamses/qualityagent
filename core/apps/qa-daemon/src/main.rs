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
mod ci;
mod client;
mod cp;
mod doctor;
mod evidence;
mod mcp;
mod metrics;
mod plugin_cmd;
mod policy_cmd;
mod schema;
mod serve;
mod server;
mod setup;
mod waiver;

use anyhow::Result;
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
    },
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
        Cmd::Doctor { path } => doctor::run(&home, &path, json),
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
        Cmd::Impact { path, base, tests_only } => impact(&path, &base, tests_only, json),
        Cmd::Evidence(EvidenceCmd::Export { days, repo, out }) => evidence::export(&home, repo.as_deref(), days, out.as_deref()),
        Cmd::Evidence(EvidenceCmd::Verify { file }) => evidence::verify(&file),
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

/// `qualityagent impact`: `base` ile çalışma ağacı arasındaki değişikliğin etkisi.
fn impact(path: &Path, base: &str, tests_only: bool, json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let git = qa_workspace::Git::new(&root);
    let mut changed: std::collections::BTreeSet<String> =
        git.run(&["diff", "--name-only", "--no-renames", base, "--"])?.lines().map(str::to_owned).collect();
    changed.extend(git.run(&["ls-files", "--others", "--exclude-standard"])?.lines().map(str::to_owned));
    let changed: Vec<String> = changed.into_iter().collect();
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
