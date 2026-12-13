//! `qualityagent waiver add|list`: depo kökündeki waiver dosyasını yönetir.
//!
//! `add` yalnızca çalışma ağacındaki dosyayı değiştirir: waiver, code review'dan geçip hedef dala
//! birleştikten sonra etkili olur (bkz. `qa_policy::waivers`).

use anyhow::{Context, Result, bail};
use qa_policy::waivers::{self, Waiver, WaiverFile, WaiverStatus};
use qa_policy::{ProjectConfig, QualityPolicy};
use std::path::{Path, PathBuf};

fn repo(path: &Path) -> Result<PathBuf> {
    qa_workspace::Git::new(path).toplevel().context("not a git repository")
}

fn policy(home: &Path, root: &Path) -> Result<QualityPolicy> {
    let (_, mut layers) = crate::policy_cmd::base_layers(home)?;
    layers.push(ProjectConfig::load(root)?.to_layer());
    Ok(qa_policy::resolve(&layers)?)
}

fn load(root: &Path) -> Result<WaiverFile> {
    let p = root.join(waivers::WAIVERS_FILE);
    match std::fs::read_to_string(&p) {
        Ok(s) => waivers::parse(&s).map_err(|e| anyhow::anyhow!("{}: {e}", p.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(WaiverFile::default()),
        Err(e) => Err(e.into()),
    }
}

pub struct AddArgs<'a> {
    pub home: &'a Path,
    pub path: &'a Path,
    pub rule: &'a str,
    pub file_glob: &'a str,
    pub reason: &'a str,
    pub approved_by: Option<&'a str>,
    pub expires: &'a str,
}

pub fn add(a: AddArgs<'_>) -> Result<()> {
    let root = repo(a.path)?;
    let pol = policy(a.home, &root)?;
    let mut f = load(&root)?;
    let year = waivers::today().year();
    let n = f.waivers.iter().filter(|w| w.id.starts_with(&format!("W-{year}-"))).count() + 1;
    let w = Waiver {
        id: format!("W-{year}-{n:03}"),
        rule: a.rule.into(),
        path: a.file_glob.into(),
        reason: a.reason.into(),
        approved_by: a.approved_by.map(str::to_owned),
        expires: a.expires.into(),
    };
    match w.status(&pol.waiver_rules(), waivers::today()) {
        WaiverStatus::Active => {}
        WaiverStatus::Expired => bail!("expires {} is in the past", w.expires),
        WaiverStatus::Invalid(why) => bail!("waiver rejected by policy: {why}"),
    }
    let id = w.id.clone();
    f.waivers.push(w);
    std::fs::write(root.join(waivers::WAIVERS_FILE), waivers::to_yaml(&f).map_err(anyhow::Error::msg)?)?;
    println!("added {id} to {}", waivers::WAIVERS_FILE);
    println!("It takes effect after the change is reviewed and merged into the target branch.");
    Ok(())
}

pub fn list(home: &Path, path: &Path, json: bool) -> Result<()> {
    let root = repo(path)?;
    let pol = policy(home, &root)?;
    let f = load(&root)?;
    let today = waivers::today();
    let rows: Vec<(String, &Waiver)> = f
        .waivers
        .iter()
        .map(|w| {
            let st = match w.status(&pol.waiver_rules(), today) {
                WaiverStatus::Active => "active".to_owned(),
                WaiverStatus::Expired => "expired".to_owned(),
                WaiverStatus::Invalid(why) => format!("invalid: {why}"),
            };
            (st, w)
        })
        .collect();
    if json {
        let v: Vec<_> = rows.iter().map(|(st, w)| serde_json::json!({"status": st, "waiver": w})).collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    if rows.is_empty() {
        println!("no waivers in {}", waivers::WAIVERS_FILE);
    }
    for (st, w) in rows {
        println!(
            "{:<12} {:<10} {} in {} until {} — {}{}",
            w.id,
            st,
            w.rule,
            w.path,
            w.expires,
            w.reason,
            w.approved_by.as_deref().map(|a| format!(" (approved by {a})")).unwrap_or_default()
        );
    }
    if !pol.allow_waivers {
        println!("! waivers are disabled by policy (allowWaivers: false)");
    }
    Ok(())
}
