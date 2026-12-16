//! `qualityagent campaign`: güvenlik borcu kampanyası (platform §13).
//!
//! Gate yalnızca yeni sorunları engeller; depodaki eski bulgular kalır. Kampanya bu borcu
//! parçalara böler ve agent'a sırayla düzeltme görevi olarak verir:
//!
//! 1. `plan`: doğrulayıcılar depodaki izlenen dosyaların hepsinde çalışır, seçilen kurala (`--rule`,
//!    kural glob'u ya da provider kimliği) uyan bulgular dosya gruplarına (batch) bölünür ve
//!    `.qualityagent/campaigns/<ad>.json`'a yazılır.
//! 2. `next`: ilk açık grubun görev metni. Agent bunu normal bir oturumda yapar; değişiklik her
//!    zamanki gibi gate'ten geçer (yeni sorun eklenemez).
//! 3. `status`: grupların dosyaları yeniden analiz edilir; bulguları kalmayan grup kapanır. Bir
//!    doğrulayıcı çalışmazsa hiçbir grup kapanmaz (kanıt olmadan "düzeldi" denmez).

use anyhow::{Context, Result, bail};
use qa_domain::{AnalysisRequest, Finding, SnapshotId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const DIR: &str = ".qualityagent/campaigns";
pub const FORMAT: &str = "qualityagent-campaign/v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub rule: String,
    pub path: String,
    pub line: Option<u32>,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    pub id: u32,
    pub files: Vec<String>,
    pub items: Vec<Item>,
    /// `open` ya da `done`.
    pub status: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Campaign {
    pub format: String,
    pub name: String,
    pub rules: Vec<String>,
    pub created_at: String,
    pub base_commit: Option<String>,
    pub batches: Vec<Batch>,
}

fn key(f: &Item) -> (String, String) {
    (f.rule.clone(), f.path.clone())
}

/// Bulguları dosyaya göre gruplar; her grupta en fazla `files_per_batch` dosya.
pub fn plan(name: &str, rules: &[String], findings: &[Finding], files_per_batch: usize) -> Campaign {
    let mut by_file: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for f in findings.iter().filter(|f| qa_findings::report_only(rules, f)) {
        by_file.entry(f.location.path.clone()).or_default().push(Item {
            rule: f.source.rule_id.clone(),
            path: f.location.path.clone(),
            line: f.location.start_line,
            message: f.message.clone(),
        });
    }
    let files: Vec<(String, Vec<Item>)> = by_file.into_iter().collect();
    let batches = files
        .chunks(files_per_batch.max(1))
        .enumerate()
        .map(|(i, c)| Batch {
            id: i as u32 + 1,
            files: c.iter().map(|(p, _)| p.clone()).collect(),
            items: c.iter().flat_map(|(_, v)| v.iter().cloned()).collect(),
            status: "open".into(),
        })
        .collect();
    Campaign {
        format: FORMAT.into(),
        name: name.into(),
        rules: rules.to_vec(),
        created_at: qa_domain::Timestamp::now().0,
        base_commit: None,
        batches,
    }
}

/// Yeniden analiz sonucu: grubun bulgularından hâlâ var olanlar kalır; hiçbiri kalmayan grup kapanır.
/// Dönüş: bu çağrıda kapanan grup sayısı.
pub fn reconcile(c: &mut Campaign, current: &[Finding]) -> usize {
    let still: BTreeSet<(String, String)> = current
        .iter()
        .filter(|f| qa_findings::report_only(&c.rules, f))
        .map(|f| (f.source.rule_id.clone(), f.location.path.clone()))
        .collect();
    let mut closed = 0;
    for b in c.batches.iter_mut().filter(|b| b.status == "open") {
        b.items.retain(|i| still.contains(&key(i)));
        if b.items.is_empty() {
            b.status = "done".into();
            closed += 1;
        }
    }
    closed
}

/// Agent'a verilecek görev metni.
pub fn task(c: &Campaign, b: &Batch) -> String {
    let mut s = format!(
        "Security-debt campaign `{}`, batch {} of {}: fix these existing findings. Change only what the fix needs; \
         do not suppress, ignore or reword the rules. QualityAgent verifies the result and blocks new problems.\n",
        c.name,
        b.id,
        c.batches.len()
    );
    for i in &b.items {
        s.push_str(&format!("- {}:{} [{}] {}\n", i.path, i.line.map(|l| l.to_string()).unwrap_or_else(|| "-".into()), i.rule, i.message));
    }
    s
}

fn file_for(root: &Path, name: &str) -> Result<PathBuf> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("campaign names use letters, digits, - and _");
    }
    Ok(root.join(DIR).join(format!("{name}.json")))
}

fn load(root: &Path, name: &str) -> Result<Campaign> {
    let p = file_for(root, name)?;
    Ok(serde_json::from_str(
        &std::fs::read_to_string(&p).with_context(|| format!("{}: run `qualityagent campaign plan` first", p.display()))?,
    )?)
}

fn save(root: &Path, c: &Campaign) -> Result<PathBuf> {
    let p = file_for(root, &c.name)?;
    std::fs::create_dir_all(p.parent().context("campaign dir")?)?;
    std::fs::write(&p, serde_json::to_string_pretty(c)? + "\n")?;
    Ok(p)
}

/// Doğrulayıcıları verilen dosyalarda çalıştırır. Biri çalışmazsa hata (fail-closed).
async fn scan(home: &Path, root: &Path, provider: &str, files: Vec<String>, timeout: Duration) -> Result<Vec<Finding>> {
    let reg = crate::ci::registry(provider, home);
    if reg.ids().is_empty() {
        bail!("no validator is available (provider `{provider}`)");
    }
    let req = AnalysisRequest {
        session_id: None,
        snapshot_id: SnapshotId("campaign".into()),
        root: root.to_string_lossy().into(),
        files,
        base_ref: None,
    };
    let mut out = vec![];
    for id in reg.ids() {
        let Some(p) = reg.get(&id) else { continue };
        if !p.health().await.is_healthy() {
            bail!("{id} is not available; nothing can be verified");
        }
        let r = tokio::time::timeout(timeout, p.analyze(&req)).await.map_err(|_| anyhow::anyhow!("{id}: timeout"))??;
        out.extend(r.findings);
    }
    Ok(out)
}

fn tracked(root: &Path, path_glob: Option<&str>, home: &Path) -> Result<Vec<String>> {
    let out = std::process::Command::new("git").arg("-C").arg(root).args(["ls-files", "-z"]).output()?;
    let (_, mut layers) = crate::policy_cmd::base_layers(home)?;
    layers.push(qa_policy::ProjectConfig::load(root)?.to_layer());
    let excl = qa_policy::resolve(&layers)?.exclusion_set()?;
    let only = path_glob.map(|g| globset::Glob::new(g).map(|g| g.compile_matcher())).transpose()?;
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| !p.is_empty() && !excl.is_match(p) && only.as_ref().is_none_or(|m| m.is_match(p)))
        .map(str::to_owned)
        .collect())
}

pub struct PlanArgs<'a> {
    pub path: &'a Path,
    pub name: &'a str,
    pub rules: &'a [String],
    pub path_glob: Option<&'a str>,
    pub files_per_batch: usize,
    pub provider: &'a str,
    pub timeout: Duration,
}

pub fn run_plan(home: &Path, a: PlanArgs<'_>) -> Result<()> {
    let root = qa_workspace::Git::new(a.path).toplevel()?;
    let files = tracked(&root, a.path_glob, home)?;
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let findings = rt.block_on(scan(home, &root, a.provider, files.clone(), a.timeout))?;
    let mut c = plan(a.name, a.rules, &findings, a.files_per_batch);
    c.base_commit = qa_workspace::Git::new(&root).head().ok();
    let n: usize = c.batches.iter().map(|b| b.items.len()).sum();
    let p = save(&root, &c)?;
    println!("{n} finding(s) in {} file(s), {} batch(es) → {}", files.len(), c.batches.len(), p.display());
    println!("next: qualityagent campaign next {}", c.name);
    Ok(())
}

pub fn run_next(path: &Path, name: &str) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let c = load(&root, name)?;
    match c.batches.iter().find(|b| b.status == "open") {
        Some(b) => print!("{}", task(&c, b)),
        None => println!("campaign {name} is complete"),
    }
    Ok(())
}

pub fn run_status(home: &Path, path: &Path, name: &str, provider: &str, timeout: Duration, json: bool) -> Result<()> {
    let root = qa_workspace::Git::new(path).toplevel()?;
    let mut c = load(&root, name)?;
    let files: Vec<String> =
        c.batches.iter().filter(|b| b.status == "open").flat_map(|b| b.files.iter().cloned()).filter(|f| root.join(f).exists()).collect();
    let closed = if files.is_empty() && c.batches.iter().all(|b| b.status == "done") {
        0
    } else {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
        let current = rt.block_on(scan(home, &root, provider, files, timeout))?;
        reconcile(&mut c, &current)
    };
    save(&root, &c)?;
    let done = c.batches.iter().filter(|b| b.status == "done").count();
    let left: usize = c.batches.iter().map(|b| b.items.len()).sum();
    if json {
        println!(
            "{}",
            serde_json::json!({"name": c.name, "batches": c.batches.len(), "done": done, "closedNow": closed, "openFindings": left})
        );
    } else {
        println!("campaign {}: {done}/{} batch(es) done ({closed} closed now), {left} finding(s) left", c.name, c.batches.len());
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn f(rule: &str, path: &str) -> Finding {
        serde_json::from_value(serde_json::json!({
            "id": "f", "source": {"provider": "sast", "tool": "t", "ruleId": rule}, "category": "vulnerability", "severity": "critical",
            "confidence": "high", "status": "open", "isNew": false, "baselineMatch": "none", "location": {"path": path, "startLine": 3},
            "message": "weak hash", "remediation": {"allowed": true, "scope": "s"}
        }))
        .unwrap()
    }

    #[test]
    fn findings_are_batched_by_file_and_batches_close_when_fixed() {
        let all = vec![f("js:S4790", "a.js"), f("js:S4790", "a.js"), f("js:S4790", "b.js"), f("js:S4790", "c.js"), f("js:S1186", "d.js")];
        let mut c = plan("weak-hash", &["js:S4790".into()], &all, 2);
        assert_eq!(c.batches.len(), 2);
        assert_eq!(c.batches[0].files, ["a.js", "b.js"]);
        assert_eq!(c.batches[0].items.len(), 3);
        assert_eq!(c.batches[1].files, ["c.js"]);
        let t = task(&c, &c.batches[0]);
        assert!(t.starts_with("Security-debt campaign `weak-hash`, batch 1 of 2"));
        assert!(t.contains("- a.js:3 [js:S4790] weak hash"));

        // a.js düzeldi, b.js düzelmedi: grup açık kalır, yalnızca kalan bulgu listelenir.
        assert_eq!(reconcile(&mut c, &[f("js:S4790", "b.js"), f("js:S4790", "c.js")]), 0);
        assert_eq!(c.batches[0].items.len(), 1);
        assert_eq!(reconcile(&mut c, &[f("js:S4790", "c.js")]), 1);
        assert_eq!(c.batches[0].status, "done");
        assert_eq!(c.batches[1].status, "open");
        // Provider kimliğiyle de seçilebilir.
        assert_eq!(plan("all-sast", &["sast".into()], &all, 10).batches[0].items.len(), 5);
        assert!(file_for(Path::new("/r"), "../x").is_err());
    }
}
