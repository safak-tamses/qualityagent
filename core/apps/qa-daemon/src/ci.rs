//! `qualityagent ci`: pipeline'da çalışan PR/merge gate'i (bkz. `qa_orchestrator::ci`).
//!
//! Çıkış kodları: 0 = PASS, 1 = FAIL (engelleyen bulgu), 2 = UNKNOWN (kanıt eksik), 3 = hata.

use anyhow::{Context, Result};
use qa_domain::GateOutcome;
use qa_policy::{PolicyLayer, PolicyOverrides};
use qa_provider::ProviderRegistry;
use qa_provider::pattern::PatternProvider;
use qa_provider_iac::{IacConfig, IacProvider};
use qa_provider_sast::{SastConfig, SastProvider};
use qa_provider_sca::{ScaConfig, ScaProvider};
use qa_provider_secrets::SecretsProvider;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy)]
pub struct CiArgs<'a> {
    pub path: &'a Path,
    pub base: &'a str,
    pub provider: &'a str,
    pub require: Option<&'a str>,
    pub profile: Option<&'a str>,
    pub sarif: Option<&'a Path>,
    pub gitlab_codequality: Option<&'a Path>,
    pub junit: Option<&'a Path>,
    pub summary: Option<&'a Path>,
    pub timeout_secs: u64,
    pub json: bool,
    /// Kurum policy dosyası (yol, file:// ya da https:// URL). Verilmezse makinedeki aranır.
    pub org_policy: Option<&'a str>,
}

/// CI provider'ları. `auto`: secret taraması + SAST ve SCA (motorlar varsa). SonarQube for IDE bir IDE
/// gerektirdiğinden CI'da çalışmaz; policy onu zorunlu tutuyorsa karar UNKNOWN olur.
pub fn registry(spec: &str, home: &Path) -> ProviderRegistry {
    let mut reg = ProviderRegistry::new();
    let sast = || SastProvider::new(SastConfig { home: Some(home.to_owned()), ..Default::default() });
    let sca = || ScaProvider::new(ScaConfig { home: Some(home.to_owned()), ..Default::default() }.from_env());
    let iac = || IacProvider::new(IacConfig { home: Some(home.to_owned()), ..Default::default() }.from_env());
    for p in spec.split(',').map(str::trim) {
        match p {
            "secrets" => reg.register(Arc::new(SecretsProvider::new())),
            "sast" => reg.register(Arc::new(sast())),
            "sca" => reg.register(Arc::new(sca())),
            "iac" => reg.register(Arc::new(iac())),
            "pattern" => reg.register(Arc::new(PatternProvider::demo())),
            "auto" => {
                reg.register(Arc::new(SecretsProvider::new()));
                let s = sast();
                if s.engine_available() {
                    reg.register(Arc::new(s));
                } else {
                    eprintln!("! SAST engine (OpenGrep/Semgrep) not found: injection rules are not checked");
                }
                let d = sca();
                if d.engine_available() {
                    reg.register(Arc::new(d));
                } else {
                    eprintln!("! osv-scanner not found: dependency vulnerabilities are not checked");
                }
                let i = iac();
                if i.engine_available() {
                    reg.register(Arc::new(i));
                } else {
                    eprintln!("! trivy not found: container and IaC misconfigurations are not checked");
                }
            }
            "" | "none" => {}
            other => eprintln!("! unknown provider `{other}` ignored (ci supports auto, secrets, sast, sca, iac, pattern)"),
        }
    }
    reg
}

/// Gate'in sonucu ve değerlendirildiği bağlam.
pub struct Gated {
    pub root: std::path::PathBuf,
    pub base: String,
    pub report: qa_orchestrator::ci::CiReport,
    pub policy: qa_policy::QualityPolicy,
    pub providers: Vec<String>,
}

pub fn run(home: &Path, a: CiArgs<'_>) -> Result<i32> {
    let g = gate(home, &a)?;
    let (report, policy) = (&g.report, &g.policy);
    if let Some(path) = a.sarif {
        std::fs::write(path, serde_json::to_vec_pretty(&qa_orchestrator::ci::sarif(report))?)
            .with_context(|| format!("write {}", path.display()))?;
    }
    let write = |path: &Path, bytes: &[u8]| std::fs::write(path, bytes).with_context(|| format!("write {}", path.display()));
    if let Some(path) = a.gitlab_codequality {
        write(path, &serde_json::to_vec_pretty(&qa_orchestrator::ci_formats::gitlab_code_quality(report))?)?;
    }
    if let Some(path) = a.junit {
        write(path, qa_orchestrator::ci_formats::junit(report).as_bytes())?;
    }
    let md = qa_orchestrator::ci_formats::markdown(report);
    if let Some(path) = a.summary {
        write(path, md.as_bytes())?;
    } else if let Some(p) = std::env::var_os("GITHUB_STEP_SUMMARY").filter(|p| !p.is_empty()) {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).open(&p) {
            let _ = writeln!(f, "{md}");
        }
    }
    if a.json {
        println!("{}", serde_json::to_string_pretty(&json_report(&g))?);
    } else {
        print_summary(report, &policy.profile, &g.providers);
    }
    Ok(report.exit_code())
}

/// `qualityagent ci --json` çıktısı (provenance kanıtının girdisi).
pub fn json_report(g: &Gated) -> serde_json::Value {
    let r = &g.report;
    let findings: Vec<_> =
        r.findings.iter().map(|c| serde_json::json!({"finding": c.finding, "blocking": c.blocking, "reason": c.reason})).collect();
    serde_json::json!({
        "headCommit": qa_workspace::Git::new(&g.root).head().ok(),
        "baseCommit": r.base_commit,
        "profile": g.policy.profile,
        "changedFiles": r.changed_files,
        "decision": r.decision,
        "findings": findings,
        "providers": r.providers.iter().map(|o| serde_json::json!({"id": o.provider_id, "health": o.health, "error": o.error})).collect::<Vec<_>>(),
    })
}

/// Gate'i değerlendirir; rapor yazmaz.
pub fn gate(home: &Path, a: &CiArgs<'_>) -> Result<Gated> {
    let root = qa_workspace::Git::new(a.path).toplevel().context("not a git repository")?;
    let detected;
    let a = if a.base == "auto" {
        let Some((system, base)) = qa_orchestrator::ci_formats::detect_base(|k| std::env::var(k).ok()) else {
            anyhow::bail!("--base auto: no pull/merge request target found in the CI environment; pass --base <branch>");
        };
        eprintln!("{system}: comparing with {base}");
        detected = base;
        CiArgs { base: &detected, ..*a }
    } else {
        CiArgs { ..*a }
    };
    let org = match a.org_policy {
        Some(src) => {
            let text = crate::policy_cmd::fetch(src)?;
            Some(qa_policy::org::parse(&text, Path::new(src))?)
        }
        None => qa_policy::org::load(home)?,
    };
    if let Some(o) = &org {
        eprintln!("organization policy: {}", crate::policy_cmd::describe(o));
    }
    let org_layers: Vec<PolicyLayer> = org.iter().map(qa_policy::org::OrgPolicy::layer).collect();
    // Komut satırı en son katmandır; kurumun kilitlediği alanları değiştiremez.
    let cli = PolicyOverrides {
        profile: a.profile.map(str::to_owned),
        required_providers: a.require.map(|r| r.split(',').map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()),
        ..Default::default()
    };
    let cli = (cli.profile.is_some() || cli.required_providers.is_some()).then(|| PolicyLayer {
        name: "ci".into(),
        overrides: cli,
        locked: Default::default(),
    });
    // Depo konfigürasyonu birleşme tabanından okunur: PR kendi gate'ini gevşetemez.
    let policy = qa_orchestrator::ci::policy(&root, a.base, &org_layers, cli)?;
    let reg = registry(a.provider, home);

    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let report = rt.block_on(qa_orchestrator::ci::run(&root, a.base, &reg, &policy, Duration::from_secs(a.timeout_secs)))?;

    let providers = if policy.required_providers.is_empty() { reg.ids() } else { policy.required_providers.clone() };
    Ok(Gated { root, base: a.base.to_owned(), report, policy, providers })
}

fn print_summary(r: &qa_orchestrator::ci::CiReport, profile: &str, required: &[String]) {
    let d = &r.decision;
    let mark = match d.outcome {
        GateOutcome::Pass | GateOutcome::Waived => "✔",
        GateOutcome::Fail => "✘",
        _ => "?",
    };
    println!("{mark} QualityAgent gate: {:?}", d.outcome);
    println!("  base {} · {} changed file(s) · profile {profile}", &r.base_commit[..r.base_commit.len().min(12)], r.changed_files.len());
    println!("  required validators: {}", if required.is_empty() { "none".to_owned() } else { required.join(", ") });
    for o in &r.providers {
        let state = match (&o.result, &o.error) {
            (Some(x), _) => format!("{} file(s), {} finding(s)", x.analyzed_files.len(), x.findings.len()),
            (None, Some(e)) => format!("not run: {e}"),
            (None, None) => "not run".into(),
        };
        println!("  - {}: {state}", o.provider_id);
    }
    let mut blocking: Vec<_> = r.findings.iter().filter(|c| c.blocking).collect();
    blocking.sort_by_key(|c| (c.finding.location.path.clone(), c.finding.location.start_line));
    if !blocking.is_empty() {
        println!("\nBlocking findings:");
        for c in blocking {
            let f = &c.finding;
            let line = f.location.start_line.map(|l| format!(":{l}")).unwrap_or_default();
            println!("  [{:?}] {}{line} {} ({})", f.severity, f.location.path, f.message, f.source.rule_id);
        }
    }
    let reported: Vec<_> = r.findings.iter().filter(|c| c.reason.as_deref() == Some("report-only")).collect();
    if !reported.is_empty() {
        println!("\nReport-only (would block once enforced):");
        for c in reported {
            let f = &c.finding;
            let line = f.location.start_line.map(|l| format!(":{l}")).unwrap_or_default();
            println!("  [{:?}] {}{line} {} ({})", f.severity, f.location.path, f.message, f.source.rule_id);
        }
    }
    let gaps: Vec<_> = d.reasons.iter().filter(|x| x.is_evidence_gap()).collect();
    if !gaps.is_empty() {
        println!("\nMissing evidence (decision cannot be PASS):");
        for g in gaps {
            println!("  - {g:?}");
        }
    }
}
