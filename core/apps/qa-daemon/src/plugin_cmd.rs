//! `qualityagent plugin`: imzalı doğrulayıcı plugin'leri (bkz. `qa_plugin`).

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Bu dizindeki etkin policy'nin güvendiği anahtarlar (`--trust` ile eklenebilir).
fn trusted(home: &Path, extra: &[String]) -> Result<Vec<String>> {
    let root = qa_workspace::Git::new(".").toplevel().unwrap_or_else(|_| PathBuf::from("."));
    let (_, mut layers) = crate::policy_cmd::base_layers(home)?;
    layers.push(qa_policy::ProjectConfig::load(&root)?.to_layer());
    let mut keys = qa_policy::resolve(&layers)?.trusted_plugin_keys;
    keys.extend(extra.iter().cloned());
    Ok(keys)
}

fn plugins_dir(home: &Path) -> PathBuf {
    home.join("plugins")
}

pub fn keygen(out: &Path) -> Result<()> {
    if out.exists() {
        bail!("{} already exists", out.display());
    }
    let (private, public) = qa_plugin::keygen()?;
    std::fs::write(out, private + "\n")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o600))?;
    }
    println!("private key written to {} (keep it secret)\npublic key: {public}", out.display());
    println!("trust it in the organization policy: policy.trustedPluginKeys: [\"{public}\"]");
    Ok(())
}

pub fn sign(dir: &Path, key: &Path) -> Result<()> {
    let k = std::fs::read_to_string(key).with_context(|| key.display().to_string())?;
    let m = qa_plugin::sign(dir, &k)?;
    println!("signed {} {} ({} file(s))", m.name, m.version, m.files.len());
    Ok(())
}

pub fn verify(home: &Path, dir: &Path, trust: &[String]) -> Result<()> {
    let m = qa_plugin::verify(dir, &trusted(home, trust)?)?;
    println!("OK: {} {} is signed by a trusted key and its files match", m.name, m.version);
    Ok(())
}

pub fn pack(home: &Path, dir: &Path, out: &Path, trust: &[String]) -> Result<()> {
    let b = qa_plugin::pack(dir, &trusted(home, trust)?)?;
    let bytes = serde_json::to_vec(&b)?;
    std::fs::write(out, &bytes)?;
    println!("{} written; registry entry:", out.display());
    println!(
        "{}",
        serde_json::to_string_pretty(&qa_plugin::RegistryEntry {
            name: b.manifest.name.clone(),
            version: b.manifest.version.clone(),
            url: out.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            sha256: qa_plugin::sha256_hex(&bytes),
            description: b.manifest.description.clone(),
        })?
    );
    Ok(())
}

pub fn install(home: &Path, source: &str, registry: Option<&str>, version: Option<&str>, trust: &[String]) -> Result<()> {
    let keys = trusted(home, trust)?;
    let dir = plugins_dir(home);
    let m = match registry {
        Some(r) => qa_plugin::install_from_registry(r, source, version, &dir, &keys)?,
        None if Path::new(source).is_dir() => qa_plugin::install_dir(Path::new(source), &dir, &keys)?,
        None => {
            let b: qa_plugin::Bundle = serde_json::from_slice(&qa_plugin::fetch(source)?).context("not a plugin bundle")?;
            qa_plugin::install_bundle(&b, &dir, &keys)?
        }
    };
    println!("installed {} {} into {}", m.name, m.version, dir.join(&m.name).display());
    println!("use it in .qualityagent/config.yaml:\n  validators:\n    - id: {}\n      plugin: {}", m.name, m.name);
    Ok(())
}

pub fn list(home: &Path, json: bool) -> Result<()> {
    let ms = qa_plugin::list(&plugins_dir(home));
    if json {
        println!("{}", serde_json::to_string_pretty(&ms)?);
        return Ok(());
    }
    if ms.is_empty() {
        println!("no plugins installed in {}", plugins_dir(home).display());
    }
    for m in ms {
        let p = &m.permissions;
        println!(
            "{} {}  network={} write={:?} env={:?}{}",
            m.name,
            m.version,
            p.network,
            p.write_paths,
            p.env,
            m.description.map(|d| format!("  — {d}")).unwrap_or_default()
        );
    }
    Ok(())
}

pub fn test(dir: &Path, json: bool) -> Result<()> {
    let r = qa_plugin::conformance::test_dir(dir)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&r)?);
    } else {
        println!("{} {} conformance", r.plugin, r.version);
        for c in &r.checks {
            println!("  {} {:<40} {}", if c.passed { "✓" } else { "✗" }, c.name, c.detail);
        }
    }
    if !r.passed() {
        bail!("plugin does not conform to {}", qa_plugin::PROTOCOL);
    }
    Ok(())
}
