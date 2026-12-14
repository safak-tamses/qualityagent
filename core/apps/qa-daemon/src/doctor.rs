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
    let c = checks(home, path);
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

fn checks(home: &Path, path: &Path) -> Vec<Check> {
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
    let ides = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map(|rt| rt.block_on(qa_provider_sonar::discovery::discover()))
        .unwrap_or_default();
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
    c
}

/// Destek paketi: kurulum kontrolleri, etkin policy, son kararların özeti ve daemon günlüğünün sonu.
/// Kaynak kod, prompt, bulgu mesajı ve secret içermez; token biçimleri, webhook adresleri ve ev
/// dizini maskelenir. Kullanıcı göndermeden önce dosyayı okuyabilir (düz JSON).
pub fn bundle(home: &Path, path: &Path, out: Option<&Path>) -> Result<std::path::PathBuf> {
    let checks = checks(home, path);
    let root = qa_workspace::Git::new(path).toplevel().unwrap_or_else(|_| path.to_owned());
    let policy = crate::policy_cmd::base_layers(home)
        .ok()
        .map(|(_, mut l)| {
            if let Ok(p) = ProjectConfig::load(&root) {
                l.push(p.to_layer());
            }
            l
        })
        .and_then(|l| qa_policy::resolve(&l).ok())
        .map(|p| serde_json::to_value(p).unwrap_or_default());
    let decisions = qa_audit::Store::open(&home.join("qualityagent.db"))
        .and_then(|s| s.decisions_since(Some(&crate::metrics::since_days(7))))
        .map(|ds| {
            ds.iter()
                .rev()
                .take(50)
                .map(|d| {
                    serde_json::json!({
                        "session": d.session_id.as_str(),
                        "outcome": d.outcome,
                        "at": d.evaluated_at.0,
                        "rules": d.blocking_findings.iter().map(|f| f.source.rule_id.as_str()).collect::<Vec<_>>(),
                        "reasons": qa_orchestrator::reasons_text(d),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let log = std::fs::read_to_string(home.join("daemon.log")).unwrap_or_default();
    let tail: Vec<&str> = log.lines().rev().take(300).collect::<Vec<_>>().into_iter().rev().collect();
    let doc = serde_json::json!({
        "format": "qualityagent-support/v1",
        "generatedAt": qa_domain::Timestamp::now().0,
        "version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "checks": checks,
        "effectivePolicy": policy,
        "recentDecisions": decisions,
        "daemonLogTail": tail,
    });
    let text = redact(&serde_json::to_string_pretty(&doc)?, home);
    let out = out.map(Path::to_owned).unwrap_or_else(|| {
        std::path::PathBuf::from(format!("qualityagent-support-{}.json", qa_domain::Timestamp::now().0.replace([':', '.'], "-")))
    });
    std::fs::write(&out, text)?;
    Ok(out)
}

/// Token biçimleri, URL'lerdeki yol/sorgu ve kullanıcı ev dizini maskelenir.
pub fn redact(text: &str, home: &Path) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"qacp_[0-9a-f]{16,}",
            r"\bsq[apu]_[0-9a-zA-Z]{20,}",
            r"\bgh[pousr]_[0-9A-Za-z]{20,}",
            r"\bxox[abpr]-[0-9A-Za-z-]{10,}",
            r"\bsk-[A-Za-z0-9_-]{20,}",
            r"\bAKIA[0-9A-Z]{16}\b",
            r#"(?i)(bearer)(\s+)[^\s"',]+"#,
            r#"(?i)(token|secret|password|authorization)(["']?\s*[:=]\s*["']?)[^\s"',]+"#,
        ]
        .iter()
        .filter_map(|p| Regex::new(p).ok())
        .collect()
    });
    static URL: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"(https?://[^/\s"']+)(/[^\s"']*)?"#).ok());
    let mut s = text.to_owned();
    for (i, p) in PATTERNS.iter().enumerate() {
        // Son iki desen anahtarı korur, yalnızca değeri maskeler.
        let keep_key = i + 2 >= PATTERNS.len();
        s = if keep_key { p.replace_all(&s, "$1$2[redacted]").into_owned() } else { p.replace_all(&s, "[redacted]").into_owned() };
    }
    if let Some(u) = URL.as_ref() {
        s = u.replace_all(&s, |c: &regex::Captures| if c.get(2).is_some() { format!("{}/…", &c[1]) } else { c[0].to_owned() }).into_owned();
    }
    if let Some(user_home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let h = user_home.to_string_lossy();
        if h.len() > 1 {
            s = s.replace(h.as_ref(), "~");
        }
    }
    let _ = home;
    s
}

#[cfg(test)]
mod tests {
    #[test]
    fn redaction_hides_tokens_urls_and_home() {
        let s = super::redact(
            r#"token: qacp_0123456789abcdef0123 url=https://hooks.slack.com/services/T0/B0/xyz auth Bearer abc.def SONAR sqp_0123456789abcdefghijklmn password=hunter2"#,
            std::path::Path::new("/x"),
        );
        for leaked in ["0123456789abcdef0123", "T0/B0", "abc.def", "sqp_0123", "hunter2"] {
            assert!(!s.contains(leaked), "{leaked} leaked: {s}");
        }
        assert!(s.contains("https://hooks.slack.com/…"));
    }
}
