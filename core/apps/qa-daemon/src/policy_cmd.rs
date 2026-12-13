//! Kurum policy'si ve etkin policy: `qualityagent policy show|pull` ve ortak katman yardımcıları.

use anyhow::{Context, Result, bail};
use qa_policy::org::{self, OrgPolicy};
use qa_policy::{PolicyLayer, ProjectConfig};
use sha2::{Digest, Sha256};
use std::path::Path;

/// Kurum katmanı (varsa) ve kullanıcının `~/.qualityagent/config.yaml` katmanı, bu sırayla.
/// Kurum policy dosyası bulunur ama geçersizse hata döner: sessizce yok sayılmaz.
pub fn base_layers(home: &Path) -> Result<(Option<OrgPolicy>, Vec<PolicyLayer>)> {
    let org = org::load(home)?;
    let mut layers: Vec<PolicyLayer> = org.iter().map(OrgPolicy::layer).collect();
    let mut user = crate::serve::user_config(home)?.to_layer();
    user.name = "user".into();
    layers.push(user);
    Ok((org, layers))
}

pub fn describe(o: &OrgPolicy) -> String {
    format!("{} {} ({}, sha256 {})", o.file.name, o.file.version.as_deref().unwrap_or(""), o.source.display(), &o.sha256[..12])
}

/// `policy show`: etkin policy, katmanlar ve kilitler.
pub fn show(home: &Path, path: &Path, json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel().unwrap_or_else(|_| path.to_owned());
    let (org, mut layers) = base_layers(home)?;
    layers.push(ProjectConfig::load(&root)?.to_layer());
    let policy = qa_policy::resolve(&layers);
    if json {
        let v = serde_json::json!({
            "orgPolicy": org.as_ref().map(|o| serde_json::json!({"name": o.file.name, "version": o.file.version, "source": o.source, "sha256": o.sha256, "locked": o.file.locked})),
            "layers": layers,
            "effective": policy.as_ref().ok(),
            "error": policy.as_ref().err().map(ToString::to_string),
        });
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    match &org {
        Some(o) => {
            println!("organization policy: {}", describe(o));
            if !o.file.locked.is_empty() {
                println!("  locked: {}", o.file.locked.iter().cloned().collect::<Vec<_>>().join(", "));
            }
        }
        None => println!(
            "organization policy: none (looked in {})",
            org::candidates(home).iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", ")
        ),
    }
    let p = policy?;
    let req = if p.required_providers.is_empty() { "all registered".to_owned() } else { p.required_providers.join(", ") };
    println!("effective policy for {}", root.display());
    println!("  profile                 {}", p.profile);
    println!("  required validators     {req}");
    println!("  new issue policy        {:?}", p.new_issue_policy);
    println!("  blocking severity       {}", p.blocking_severity.map_or("all".to_owned(), |s| format!("{s:?} and above")));
    println!("  max repair loops        {}", p.max_repair_loops);
    println!("  minimum assurance       {:?}", p.minimum_assurance);
    println!(
        "  waivers                 {}",
        if p.allow_waivers {
            format!("allowed, max {} days{}", p.waiver_max_days, if p.require_waiver_approver { ", approver required" } else { "" })
        } else {
            "disabled".to_owned()
        }
    );
    println!("  unverified override     {}", if p.allow_unverified_override { "allowed" } else { "not allowed" });
    Ok(())
}

/// `policy pull`: kurum policy'sini HTTPS'ten indirip `~/.qualityagent/org-policy.yaml`'a yazar.
/// `sha256` verilirse içerik bununla doğrulanır. Sistem yolundaki (MDM) policy her zaman önce gelir.
pub fn pull(home: &Path, url: &str, sha256: Option<&str>) -> Result<()> {
    if !url.starts_with("https://") && !url.starts_with("file://") {
        bail!("organization policy must be fetched over https://");
    }
    let text = fetch(url)?;
    install(home, &text, sha256)
}

/// Doğrulanmış policy metnini `~/.qualityagent/org-policy.yaml`'a atomik yazar.
pub fn install(home: &Path, text: &str, sha256: Option<&str>) -> Result<()> {
    let digest = hex::encode(Sha256::digest(text.as_bytes()));
    if let Some(want) = sha256
        && !want.eq_ignore_ascii_case(&digest)
    {
        bail!("sha256 mismatch: expected {want}, got {digest}");
    }
    let target = home.join(org::PULLED_FILE);
    let parsed = org::parse(text, &target)?;
    std::fs::create_dir_all(home)?;
    let tmp = target.with_extension("yaml.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &target)?;
    println!("organization policy {} written to {}", describe(&parsed), target.display());
    if org::managed_path().exists() {
        println!("note: {} exists and takes precedence", org::managed_path().display());
    }
    println!("restart the daemon (`qualityagent stop`) to apply it");
    Ok(())
}

pub fn fetch(src: &str) -> Result<String> {
    if let Some(p) = src.strip_prefix("file://") {
        return std::fs::read_to_string(p).with_context(|| format!("read {p}"));
    }
    if src.starts_with("https://") {
        let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(30))).build().into();
        return agent.get(src).call().with_context(|| format!("GET {src}"))?.body_mut().read_to_string().map_err(Into::into);
    }
    std::fs::read_to_string(src).with_context(|| format!("read {src}"))
}
