//! `qualityagent cp`: control plane istemcisi (bkz. `qualityagent-control-plane`).
//!
//! - `push`: bu makinedeki kanıt belgesini (`evidence export`) takım token'ıyla gönderir.
//! - `pull-policy`: rollout'un bu takım ve depo için seçtiği kurum policy'sini indirir, özetini
//!   doğrular ve `~/.qualityagent/org-policy.yaml`'a yazar.
//!
//! URL `--url` ya da `QUALITYAGENT_CP_URL`; token `QUALITYAGENT_CP_TOKEN` secret'ı (ortam, anahtar
//! zinciri ya da Vault).

use anyhow::{Context, Result, bail};
use std::path::Path;
use std::time::Duration;

pub const TOKEN: &str = "QUALITYAGENT_CP_TOKEN";

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(Duration::from_secs(60))).build().into()
}

fn base(url: &str) -> Result<String> {
    let u = url.trim_end_matches('/');
    let local = u.starts_with("http://127.0.0.1") || u.starts_with("http://localhost") || u.starts_with("http://[::1]");
    if !u.starts_with("https://") && !local {
        bail!("control plane URL must be https:// (http:// only for localhost)");
    }
    Ok(u.to_owned())
}

fn token() -> Result<String> {
    qa_ipc::secret(TOKEN).with_context(|| format!("{TOKEN} is not set (environment, keychain or Vault)"))
}

pub fn push(home: &Path, url: &str, repo: Option<&Path>, days: u32) -> Result<()> {
    let db = home.join("qualityagent.db");
    anyhow::ensure!(db.exists(), "no audit data yet ({} does not exist)", db.display());
    let doc = crate::evidence::build(&qa_audit::Store::open(&db)?, home, repo, days)?;
    let mut r = agent()
        .post(format!("{}/v1/evidence", base(url)?))
        .header("Authorization", format!("Bearer {}", token()?))
        .send_json(&doc)
        .context("POST /v1/evidence")?;
    let body = r.body_mut().read_to_string()?;
    if !r.status().is_success() {
        bail!("control plane answered {}: {body}", r.status());
    }
    println!("pushed: {body}");
    Ok(())
}

pub fn pull_policy(home: &Path, url: &str, repo: &Path) -> Result<()> {
    let root = qa_workspace::Git::new(repo).toplevel().unwrap_or_else(|_| repo.to_owned());
    let name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut r = agent()
        .get(format!("{}/v1/policy", base(url)?))
        .query("repo", &name)
        .header("Authorization", format!("Bearer {}", token()?))
        .call()
        .context("GET /v1/policy")?;
    let version = r.headers().get("x-policy-version").and_then(|v| v.to_str().ok()).unwrap_or("?").to_owned();
    let sha = r.headers().get("x-policy-sha256").and_then(|v| v.to_str().ok()).map(str::to_owned);
    let body = r.body_mut().read_to_string()?;
    if !r.status().is_success() {
        bail!("control plane answered {}: {body}", r.status());
    }
    println!("control plane policy version {version} for repository {name}");
    crate::policy_cmd::install(home, &body, sha.as_deref())
}
