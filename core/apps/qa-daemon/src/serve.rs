//! Daemon başlangıcı: tek instance, store, provider'lar, recovery, API ve gateway dinleyicileri.

use crate::server::{AppState, OrchestratorGate, router};
use anyhow::{Context, Result, bail};
use qa_audit::Store;
use qa_ipc::{RuntimeInfo, generate_token, read_runtime, runtime_path, write_runtime};
use qa_llm_gateway::{FinalSignal, Gateway, GatewayConfig};
use qa_orchestrator::Orchestrator;
use qa_policy::ProjectConfig;
use qa_provider::{ProviderRegistry, pattern::PatternProvider};
use qa_provider_iac::{IacConfig, IacProvider};
use qa_provider_sast::{SastConfig, SastProvider};
use qa_provider_sca::{ScaConfig, ScaProvider};
use qa_provider_secrets::SecretsProvider;
use qa_provider_sonar::{SonarIdeProvider, SonarProviderConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug, clap::Args)]
pub struct ServeArgs {
    /// API portu (0 = otomatik). Her zaman 127.0.0.1'e bağlanır.
    #[arg(long, default_value_t = 0)]
    pub port: u16,
    /// Analyzer provider'ları: auto | sonar | secrets | sast | sca | iac | pattern | none (virgülle birden fazla).
    /// `auto` = Sonar (config `sonar.provider: none` değilse) + yerleşik secret taraması
    /// + SAST (OpenGrep/Semgrep kuruluysa).
    #[arg(long, default_value = "auto")]
    pub provider: String,
    /// Sonar MCP Server portu (64120-64130); verilmezse otomatik keşif.
    #[arg(long)]
    pub sonar_ide_port: Option<u16>,
    /// LLM Gateway upstream'i (OpenAI-compatible, `/v1` dahil). Verilirse gateway açılır.
    #[arg(long, env = "QUALITYAGENT_GATEWAY_UPSTREAM")]
    pub gateway_upstream: Option<String>,
    #[arg(long, default_value = "127.0.0.1:8787")]
    pub gateway_listen: String,
    /// İstemci `x-qualityagent-cwd` göndermezse gateway'in kullanacağı workspace.
    #[arg(long)]
    pub gateway_workspace: Option<PathBuf>,
    #[arg(long)]
    pub gateway_key_env: Option<String>,
    /// auto | no-tool-calls | attempt-completion
    #[arg(long)]
    pub final_signal: Option<String>,
    /// Managed Runtime LLM'i (OpenAI-compatible, `/v1` dahil); verilmezse gateway upstream'i.
    #[arg(long, env = "QUALITYAGENT_RUNTIME_LLM")]
    pub runtime_llm: Option<String>,
    #[arg(long)]
    pub runtime_model: Option<String>,
    /// Analiz zaman aşımı (sn).
    #[arg(long)]
    pub analysis_timeout: Option<u64>,
}

/// Kullanıcı düzeyi konfigürasyon: `~/.qualityagent/config.yaml` (proje config'i ile aynı şema).
pub fn user_config(home: &Path) -> Result<ProjectConfig> {
    let p = home.join("config.yaml");
    match std::fs::read_to_string(&p) {
        Ok(s) => ProjectConfig::parse(&s).map_err(|e| anyhow::anyhow!("{}: {e}", p.display())),
        Err(_) => Ok(ProjectConfig::default()),
    }
}

/// `~/.qualityagent/bin` altındaki en yeni resmi SonarQube MCP Server jar'ı (Docker gerektirmez).
fn bundled_mcp_jar(home: &Path) -> Option<PathBuf> {
    let mut jars: Vec<PathBuf> = std::fs::read_dir(home.join("bin"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("sonarqube-mcp-server") && n.ends_with(".jar")))
        .collect();
    jars.sort();
    jars.pop()
}

pub fn sonar_config(cfg: &ProjectConfig, args: &ServeArgs) -> SonarProviderConfig {
    let mut s = SonarProviderConfig::default();
    if let Some(m) = &cfg.sonar.mcp_server {
        s.command = m.command.clone();
        s.args = m.args.clone();
        s.env = m.env.clone();
        s.token_env = m.token_env.clone();
    } else if let Some(jar) = bundled_mcp_jar(&qa_ipc::home_dir()) {
        s.command = "java".into();
        s.args = vec!["-jar".into(), jar.to_string_lossy().into_owned()];
        // Yalnızca yerel IDE köprüsü kullanılır; sunucu organizasyonu gerekmez ama MCP Server ister.
        s.env.insert("SONARQUBE_ORG".into(), "qualityagent-ide-only".into());
    }
    s.ide_port = args.sonar_ide_port.or_else(|| cfg.sonar.ide_bridge_port.as_deref().and_then(|p| p.parse().ok()));
    if let Some(a) = cfg.sonar.minimum_assurance.filter(|a| *a == qa_domain::AssuranceLevel::IdeConnected) {
        s.assurance = a;
    }
    if let Some(t) = args.analysis_timeout.or(cfg.sonar.analysis_timeout_seconds) {
        s.timeout_seconds = t;
    }
    s
}

fn sast_config(args: &ServeArgs) -> SastConfig {
    SastConfig {
        home: Some(qa_ipc::home_dir()),
        // Süre sınırını orchestrator uygular; zaman aşımında future düşer ve süreç öldürülür (kill_on_drop).
        timeout: args.analysis_timeout.map(Duration::from_secs),
        ..Default::default()
    }
}

fn sca_config(args: &ServeArgs) -> ScaConfig {
    ScaConfig { home: Some(qa_ipc::home_dir()), timeout: args.analysis_timeout.map(Duration::from_secs), ..Default::default() }.from_env()
}

fn iac_config(args: &ServeArgs) -> IacConfig {
    IacConfig { home: Some(qa_ipc::home_dir()), timeout: args.analysis_timeout.map(Duration::from_secs), ..Default::default() }.from_env()
}

fn providers(spec: &str, cfg: &ProjectConfig, args: &ServeArgs) -> ProviderRegistry {
    let mut reg = ProviderRegistry::new();
    for p in spec.split(',').map(str::trim) {
        match p {
            "pattern" => reg.register(Arc::new(PatternProvider::demo())),
            "sonar" => reg.register(Arc::new(SonarIdeProvider::new(sonar_config(cfg, args)))),
            "secrets" => reg.register(Arc::new(SecretsProvider::new())),
            "sast" => reg.register(Arc::new(SastProvider::new(sast_config(args)))),
            "sca" => reg.register(Arc::new(ScaProvider::new(sca_config(args)))),
            "iac" => reg.register(Arc::new(IacProvider::new(iac_config(args)))),
            "auto" => {
                // Secret taraması harici araç gerektirmez; her zaman açıktır (platform Tier 0).
                reg.register(Arc::new(SecretsProvider::new()));
                // SAST motoru kurulu değilse kaydedilmez: aksi hâlde her karar UNKNOWN olurdu.
                // Motoru zorunlu tutmak isteyen policy `requiredProviders: [sast]` kullanır.
                let sast = SastProvider::new(sast_config(args));
                if sast.engine_available() {
                    reg.register(Arc::new(sast));
                } else {
                    tracing::info!("SAST motoru (OpenGrep/Semgrep) bulunamadı; sast provider'ı kaydedilmedi");
                }
                let sca = ScaProvider::new(sca_config(args));
                if sca.engine_available() {
                    reg.register(Arc::new(sca));
                } else {
                    tracing::info!("osv-scanner bulunamadı; sca provider'ı kaydedilmedi");
                }
                let iac = IacProvider::new(iac_config(args));
                if iac.engine_available() {
                    reg.register(Arc::new(iac));
                } else {
                    tracing::info!("trivy bulunamadı; iac provider'ı kaydedilmedi");
                }
                // Analiz IDE'deki SonarQube for IDE'de yapılır: token yalnızca connected mode için gerekir,
                // yoksa provider yerel köprü modunda çalışır (bkz. qa-provider-sonar).
                if cfg.sonar.provider.as_deref() != Some("none") {
                    reg.register(Arc::new(SonarIdeProvider::new(sonar_config(cfg, args))));
                }
            }
            "none" | "" => {}
            other => tracing::warn!("bilinmeyen provider: {other}"),
        }
    }
    reg
}

fn already_running(home: &Path) -> Option<RuntimeInfo> {
    let info = read_runtime(home).ok()?;
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(2))).build().into();
    agent.get(&format!("{}/v1/health", info.base_url())).call().ok().map(|_| info)
}

pub async fn serve(home: PathBuf, args: ServeArgs) -> Result<()> {
    std::fs::create_dir_all(&home)?;
    if let Some(i) = tokio::task::spawn_blocking({
        let h = home.clone();
        move || already_running(&h)
    })
    .await?
    {
        bail!("QualityAgent daemon already running (pid {}, port {})", i.pid, i.port);
    }
    let cfg = user_config(&home)?;
    let store = Arc::new(Store::open(&home.join("qualityagent.db")).context("audit store")?);
    // Kurum policy'si (MDM ile dağıtılan sistem dosyası ya da indirilen kopya) en üst katmandır;
    // geçersizse daemon başlamaz (fail-closed).
    let (org, layers) = crate::policy_cmd::base_layers(&home).context("organization policy")?;
    if let Some(o) = &org {
        tracing::info!(policy = %crate::policy_cmd::describe(o), "kurum policy'si uygulanıyor");
    }
    // Saklama süresi (kurum ya da kullanıcı policy'si): açılışta ve günde bir kez uygulanır.
    let retention = qa_policy::resolve(&layers).map(|p| p.audit_retention_days).unwrap_or(0);
    if retention > 0 {
        let st = store.clone();
        tokio::spawn(async move {
            loop {
                let before = crate::metrics::since_days(retention);
                let st = st.clone();
                match tokio::task::spawn_blocking(move || st.prune(&before)).await {
                    Ok(Ok((s, d, e))) if s + d + e > 0 => {
                        tracing::info!(
                            sessions = s,
                            decisions = d,
                            events = e,
                            days = retention,
                            "saklama süresi dolan audit kayıtları silindi"
                        )
                    }
                    Ok(Err(e)) => tracing::warn!(error = %e, "audit saklama süresi uygulanamadı"),
                    _ => {}
                }
                tokio::time::sleep(Duration::from_secs(24 * 3600)).await;
            }
        });
    }
    let notifications = qa_policy::resolve(&layers).map(|p| p.notifications).unwrap_or_default();
    let mut orch = Orchestrator::new(store, providers(&args.provider, &cfg, &args), home.clone()).with_org_layers(layers);
    if !notifications.is_empty() {
        tracing::info!(targets = notifications.len(), "olay bildirimleri etkin");
        orch = orch.with_event_sink(Arc::new(crate::notify::Notifier::new(notifications)));
    }
    if let Some(t) = args.analysis_timeout.or(cfg.sonar.analysis_timeout_seconds) {
        orch = orch.with_analysis_timeout(Duration::from_secs(t));
    }
    let orch = Arc::new(orch);
    let recovered = orch.recover()?;
    if !recovered.is_empty() {
        tracing::warn!(count = recovered.len(), "yarım kalan oturumlar INTERRUPTED olarak işaretlendi");
    }

    let shutdown = Arc::new(tokio::sync::Notify::new());
    let token = generate_token();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", args.port)).await?;
    let port = listener.local_addr()?.port();

    // LLM Gateway (opsiyonel).
    let gw_upstream = args.gateway_upstream.clone().or(cfg.llm_gateway.upstream.clone()).filter(|_| cfg.llm_gateway.enabled != Some(false));
    let mut gateway_url = None;
    if let Some(up) = gw_upstream {
        let mut g = GatewayConfig::new(up);
        g.upstream_key_env = args.gateway_key_env.clone().or(cfg.llm_gateway.upstream_key_env.clone());
        if let Some(fs) = args.final_signal.clone().or(cfg.llm_gateway.final_signal_profile.clone()) {
            g.final_signal = fs.parse::<FinalSignal>().map_err(anyhow::Error::msg)?;
        }
        g.default_cwd = args.gateway_workspace.as_ref().map(|p| p.to_string_lossy().into_owned());
        g.max_repair_tokens = cfg.llm_gateway.max_repair_tokens;
        let listen =
            cfg.llm_gateway.listen.clone().filter(|_| args.gateway_listen == "127.0.0.1:8787").unwrap_or(args.gateway_listen.clone());
        let gl = tokio::net::TcpListener::bind(&listen).await.with_context(|| format!("gateway listen {listen}"))?;
        let addr = gl.local_addr()?;
        if !addr.ip().is_loopback() {
            tracing::warn!(%addr, "gateway loopback dışında dinliyor");
        }
        gateway_url = Some(format!("http://{addr}/v1"));
        let gw = Arc::new(Gateway::new(g, Arc::new(OrchestratorGate(orch.clone()))));
        let sd = shutdown.clone();
        tokio::spawn(async move {
            let _ = axum::serve(gl, qa_llm_gateway::router(gw)).with_graceful_shutdown(async move { sd.notified().await }).await;
        });
        tracing::info!(url = gateway_url.as_deref().unwrap_or(""), "LLM gateway hazır");
    }

    let info = RuntimeInfo { port, token: token.clone(), pid: std::process::id(), version: env!("CARGO_PKG_VERSION").into(), gateway_url };
    write_runtime(&home, &info)?;
    tracing::info!(port, home = %home.display(), "QualityAgent daemon hazır");
    println!(
        "QualityAgent daemon listening on 127.0.0.1:{port}{}",
        info.gateway_url.as_deref().map(|g| format!(" (LLM gateway {g})")).unwrap_or_default()
    );

    let runtime_llm: Option<Arc<dyn qa_agent_runtime::LlmClient>> =
        args.runtime_llm.clone().or(args.gateway_upstream.clone()).or(cfg.llm_gateway.upstream.clone()).map(|base| {
            Arc::new(qa_agent_runtime::OpenAiClient {
                base_url: base,
                model: args.runtime_model.clone().or(cfg.llm_gateway.runtime_model.clone()).unwrap_or_else(|| "default".into()),
                api_key_env: args.gateway_key_env.clone().or(cfg.llm_gateway.upstream_key_env.clone()),
                timeout: Duration::from_secs(600),
            }) as Arc<dyn qa_agent_runtime::LlmClient>
        });
    let st = AppState { orch: orch.clone(), runtime_llm, runs: Default::default(), token: Arc::new(token), shutdown: shutdown.clone() };
    let sd = shutdown.clone();
    let server = axum::serve(listener, router(st)).with_graceful_shutdown(async move {
        tokio::select! {
            _ = sd.notified() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
    });
    server.await?;
    shutdown.notify_waiters();
    for p in orch.providers().all() {
        p.shutdown().await;
    }
    // Yalnızca kendi runtime dosyamızı sil.
    if read_runtime(&home).map(|i| i.pid == std::process::id()).unwrap_or(false) {
        let _ = std::fs::remove_file(runtime_path(&home));
    }
    Ok(())
}
