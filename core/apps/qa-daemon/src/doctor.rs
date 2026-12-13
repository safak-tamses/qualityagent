//! `qualityagent doctor`: kurulumun Phase 0 gereksinimlerine göre kontrolü.

use anyhow::Result;
use qa_policy::ProjectConfig;
use serde::Serialize;
use std::path::Path;
use std::process::Command;

#[derive(Serialize)]
struct Check {
    name: &'static str,
    status: &'static str,
    detail: String,
}

fn ok(name: &'static str, detail: impl Into<String>) -> Check {
    Check { name, status: "ok", detail: detail.into() }
}
fn warn(name: &'static str, detail: impl Into<String>) -> Check {
    Check { name, status: "warn", detail: detail.into() }
}
fn fail(name: &'static str, detail: impl Into<String>) -> Check {
    Check { name, status: "fail", detail: detail.into() }
}

fn cmd_ok(cmd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new(cmd).args(args).output().ok()?;
    o.status.success().then(|| {
        let s = if o.stdout.is_empty() { o.stderr } else { o.stdout };
        String::from_utf8_lossy(&s).lines().next().unwrap_or("").trim().to_owned()
    })
}

/// `java -version` çıktısının ilk satırı (stderr'e yazılır).
pub fn java_version() -> Option<String> {
    cmd_ok("java", &["-version"])
}

fn contains(path: &Path, needle: &str) -> bool {
    std::fs::read_to_string(path).map(|s| s.contains(needle)).unwrap_or(false)
}

pub fn run(home: &Path, path: &Path, json: bool) -> Result<()> {
    let mut c = vec![];
    match cmd_ok("git", &["--version"]) {
        Some(v) => c.push(ok("git", v)),
        None => c.push(fail("git", "git not found")),
    }
    let repo = cmd_ok("git", &["-C", &path.to_string_lossy(), "rev-parse", "--show-toplevel"]);
    match &repo {
        Some(r) => c.push(ok("repository", r.clone())),
        None => c.push(fail("repository", format!("{} is not a git repository", path.display()))),
    }
    let root = repo.as_deref().map(Path::new).unwrap_or(path);
    match ProjectConfig::load(root) {
        Ok(cfg) => {
            c.push(ok("project config", ProjectConfig::path_for(root).display().to_string()));
            let token_env = cfg.sonar.mcp_server.as_ref().map(|m| m.token_env.clone()).unwrap_or_else(|| "SONARQUBE_TOKEN".into());
            if qa_ipc::secret(&token_env).is_some() {
                c.push(ok("sonar token", format!("{token_env} is set")));
            } else {
                c.push(ok("sonar token", format!("{token_env} is not set: local SonarQube for IDE analysis only (set it for connected mode with `qualityagent secret set {token_env}`)")));
            }
            let cmd = cfg.sonar.mcp_server.as_ref().map(|m| m.command.clone()).unwrap_or_else(|| "docker".into());
            match cmd_ok(&cmd, &["--version"]) {
                Some(v) => c.push(ok("sonar mcp runtime", format!("{cmd}: {v}"))),
                None => c.push(warn("sonar mcp runtime", format!("`{cmd}` not found (needs Docker or Java 21 for sonarqube-mcp-server)"))),
            }
        }
        Err(e) => c.push(fail("project config", e.to_string())),
    }
    // Etkin policy: profil ve zorunlu doğrulayıcılar. Bilinmeyen profil ya da kilit ihlali burada görünür.
    let base = crate::policy_cmd::base_layers(home);
    match &base {
        Ok((Some(o), _)) => c.push(ok("organization policy", crate::policy_cmd::describe(o))),
        Ok((None, _)) => c.push(ok("organization policy", "none")),
        Err(e) => c.push(fail("organization policy", format!("{e:#}: the daemon will not start until it is fixed"))),
    }
    let layers: Vec<_> =
        base.map(|(_, l)| l).unwrap_or_default().into_iter().chain(ProjectConfig::load(root).ok().map(|p| p.to_layer())).collect();
    let required = match qa_policy::resolve(&layers) {
        Ok(p) => {
            let req = if p.required_providers.is_empty() { "all registered".to_owned() } else { p.required_providers.join(", ") };
            c.push(ok("policy", format!("profile {} · required validators: {req}", p.profile)));
            p.required_providers
        }
        Err(e) => {
            c.push(fail("policy", e.to_string()));
            vec![]
        }
    };
    c.push(ok("secret detection", "built in"));
    // Deponun kendi doğrulayıcıları (build, test, harici araçlar).
    if let Ok(cfg) = ProjectConfig::load(root) {
        for v in cfg.validators {
            let cmd = v.command.join(" ");
            let prog = v.command.first().cloned().unwrap_or_default();
            let found = Path::new(&prog).components().count() > 1 && root.join(&prog).is_file()
                || std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(&prog).is_file()));
            if found {
                c.push(ok("validator", format!("{}: {cmd}", v.id)));
            } else {
                c.push(fail("validator", format!("{}: `{prog}` not found; every decision will be UNKNOWN", v.id)));
            }
        }
    }
    let sast = qa_provider_sast::SastConfig { home: Some(home.to_owned()), ..Default::default() };
    match qa_provider_sast::find_engine(&sast) {
        Some((bin, tool)) => c.push(ok("sast engine", format!("{tool}: {}", bin.display()))),
        None if required.iter().any(|r| r == "sast") => c.push(fail(
            "sast engine",
            "policy requires `sast` but neither OpenGrep nor Semgrep is installed: every decision will be UNKNOWN \
             (install one, e.g. `pipx install semgrep`, or put the binary in ~/.qualityagent/bin)",
        )),
        None => c.push(warn(
            "sast engine",
            "OpenGrep/Semgrep not found: injection rules (SQL, command) are not checked \
             (install one, e.g. `pipx install semgrep`, or put the binary in ~/.qualityagent/bin)",
        )),
    }
    let sca = qa_provider_sca::ScaConfig { home: Some(home.to_owned()), ..Default::default() }.from_env();
    match qa_provider_sca::find_engine(&sca) {
        Some(bin) => c.push(ok("sca engine", format!("osv-scanner: {}", bin.display()))),
        None if required.iter().any(|r| r == "sca") => c.push(fail(
            "sca engine",
            "policy requires `sca` but osv-scanner is not installed: every decision will be UNKNOWN \
             (install it from github.com/google/osv-scanner, or put the binary in ~/.qualityagent/bin)",
        )),
        None => c.push(warn("sca engine", "osv-scanner not found: dependency vulnerabilities are not checked")),
    }
    let iac = qa_provider_iac::IacConfig { home: Some(home.to_owned()), ..Default::default() }.from_env();
    match qa_provider_iac::find_engine(&iac) {
        Some(bin) => c.push(ok("iac engine", format!("trivy: {}", bin.display()))),
        None if required.iter().any(|r| r == "iac") => c.push(fail(
            "iac engine",
            "policy requires `iac` but trivy is not installed: every decision will be UNKNOWN \
             (install it from trivy.dev, or put the binary in ~/.qualityagent/bin)",
        )),
        None => c.push(warn("iac engine", "trivy not found: container and IaC misconfigurations are not checked")),
    }
    if let Some(path) = std::env::var("QUALITYAGENT_VAULT_PATH").ok().filter(|p| !p.is_empty()) {
        match qa_ipc::vault::VaultEnv::from_env() {
            None => c.push(fail("vault", "QUALITYAGENT_VAULT_PATH is set but VAULT_ADDR / VAULT_TOKEN (or ~/.vault-token) are not")),
            Some(env) => match qa_ipc::vault::read_path(&env, &path) {
                Ok(d) => c.push(ok("vault", format!("{path}: {} field(s) readable at {}", d.as_object().map_or(0, |o| o.len()), env.addr))),
                Err(e) => c.push(fail("vault", e)),
            },
        }
    }
    match crate::serve::user_config(home) {
        Ok(_) => c.push(ok("user config", home.join("config.yaml").display().to_string())),
        Err(e) => c.push(fail("user config", e.to_string())),
    }
    match crate::client::Client::connect(home).and_then(|cl| cl.get::<qa_ipc::CapabilitiesResponse>("/capabilities").map(|caps| (cl, caps)))
    {
        Ok((cl, caps)) => {
            c.push(ok("daemon", format!("running on port {} (pid {})", cl.info().port, cl.info().pid)));
            if caps.providers.is_empty() {
                c.push(warn("providers", "no analyzer registered (fail-closed)"));
            }
            for p in caps.providers {
                match p.health {
                    qa_domain::ProviderHealth::Healthy => c.push(ok("provider", p.id)),
                    h => c.push(warn("provider", format!("{}: {:?}", p.id, h))),
                }
            }
        }
        Err(e) => c.push(warn("daemon", e.to_string())),
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let ides = rt.block_on(qa_provider_sonar::discovery::discover());
    if ides.is_empty() {
        c.push(warn("sonarqube for ide", "no IDE bridge in ports 64120-64130 (open VS Code with SonarQube for IDE)"));
    } else {
        for i in ides {
            c.push(ok(
                "sonarqube for ide",
                format!("port {} {} {}", i.port, i.ide_name.unwrap_or_default(), i.description.unwrap_or_default()),
            ));
        }
    }
    match cmd_ok("qa-hook", &["--version"]) {
        Some(v) => c.push(ok("qa-hook", v)),
        None => c.push(warn("qa-hook", "qa-hook not on PATH")),
    }
    if contains(&root.join(".claude/settings.json"), "qa-hook") {
        c.push(ok("claude code hooks", ".claude/settings.json"));
    } else {
        c.push(warn("claude code hooks", "not installed (run `qa-hook install claude-code`)"));
    }
    let gh = root.join(".github/hooks/qualityagent.json");
    if contains(&gh, "qa-hook") {
        c.push(ok("copilot hooks", gh.display().to_string()));
    } else {
        c.push(warn("copilot hooks", "not installed (run `qa-hook install copilot`)"));
    }

    if json {
        println!("{}", serde_json::to_string_pretty(&c)?);
    } else {
        for x in &c {
            let mark = match x.status {
                "ok" => "✔",
                "warn" => "!",
                _ => "✘",
            };
            println!("{mark} {:<18} {}", x.name, x.detail);
        }
    }
    if c.iter().any(|x| x.status == "fail") {
        std::process::exit(1);
    }
    Ok(())
}
