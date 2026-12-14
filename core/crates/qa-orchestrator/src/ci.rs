//! CI/PR gate (platform §8 "CI/CD Mode"): IDE'deki doğrulama hattının oturumsuz hâli.
//!
//! Pipeline'daki checkout (HEAD) ile hedef dalın birleşme tabanı (merge-base) arasındaki
//! değişiklikler, IDE'dekiyle aynı provider sözleşmesi, baseline karşılaştırması ve gate ile
//! değerlendirilir. Agent hook'ları kaldırılmış ya da hiç kurulmamış olsa bile değişiklik
//! birleştirilmeden önce burada yakalanır. IDE'deki bir PASS farklı bir commit için geçerli
//! sayılmaz: karar her zaman bu checkout'un snapshot'ına bağlıdır.
//!
//! Daemon, store ve oturum gerektirmez; baseline önbelleği tutulmaz.

use futures_util::future::join_all;
use qa_domain::*;
use qa_findings::{Classified, Comparison, FileBaseline, compare};
use qa_gate::{GateInput, ProviderOutcome, evaluate};
use qa_policy::{PolicyLayer, QualityPolicy};
use qa_provider::{AnalyzerProvider, ProviderRegistry};
use qa_workspace::{Git, changed_files, snapshot_of};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum CiError {
    #[error("git: {0}")]
    Git(#[from] qa_workspace::GitError),
    #[error("policy: {0}")]
    Policy(#[from] qa_policy::PolicyError),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("config: {0}")]
    Config(String),
}

/// Hedef dal ile HEAD'in birleşme tabanı (yoksa `base`'in kendisi).
pub fn merge_base(root: &Path, base: &str) -> Result<String, CiError> {
    let git = Git::new(root);
    Ok(git
        .run(&["merge-base", base, "HEAD"])
        .map(|s| s.trim().to_owned())
        .or_else(|_| git.run(&["rev-parse", base]).map(|s| s.trim().to_owned()))?)
}

/// CI'da depo konfigürasyonu birleşme tabanından okunur: PR'ın kendisi `.qualityagent/config.yaml`'ı
/// değiştirerek (zorunlu doğrulayıcıyı kaldırarak, profili gevşeterek) kendi gate'ini gevşetemez.
/// Konfigürasyon değişikliği ancak birleştikten sonra etkili olur.
pub fn repo_config(root: &Path, base: &str) -> Result<qa_policy::ProjectConfig, CiError> {
    let rev = merge_base(root, base)?;
    crate::config_at(root, &rev).map_err(|e| CiError::Config(e.to_string()))
}

/// Kurum katmanları + birleşme tabanındaki depo konfigürasyonu + (varsa) komut satırı katmanı.
pub fn policy(root: &Path, base: &str, org: &[PolicyLayer], cli: Option<PolicyLayer>) -> Result<QualityPolicy, CiError> {
    let mut layers = org.to_vec();
    layers.push(repo_config(root, base)?.to_layer());
    layers.extend(cli);
    Ok(qa_policy::resolve(&layers)?)
}

pub struct CiReport {
    /// Karşılaştırmanın yapıldığı commit (hedef dal ile HEAD'in birleşme tabanı).
    pub base_commit: String,
    pub changed_files: Vec<String>,
    pub decision: GateDecision,
    /// Değişen dosyalardaki bütün bulgular (engelleyenler `blocking: true`).
    pub findings: Vec<Classified>,
    pub providers: Vec<ProviderOutcome>,
}

impl CiReport {
    /// Pipeline çıkış kodu: PASS/WAIVED = 0, FAIL = 1, UNKNOWN = 2.
    pub fn exit_code(&self) -> i32 {
        match self.decision.outcome {
            GateOutcome::Pass | GateOutcome::Waived => 0,
            GateOutcome::Fail => 1,
            _ => 2,
        }
    }
}

/// `base` dalına/commit'ine göre `root` checkout'unu doğrular.
/// Policy zorunlu provider belirtmiyorsa kayıtlı bütün provider'lar zorunludur (IDE ile aynı kural).
pub async fn run(
    root: &Path,
    base: &str,
    registry: &ProviderRegistry,
    policy: &QualityPolicy,
    timeout: Duration,
) -> Result<CiReport, CiError> {
    // Deponun kendi doğrulayıcıları (build, test, harici araçlar) da çalışır; liste birleşme
    // tabanındaki konfigürasyondan gelir.
    let trust = crate::PluginTrust::from_policy(qa_plugin::default_dir(), policy);
    let reg = crate::with_validators(registry, &repo_config(root, base)?, timeout, &trust, Some(root));
    let registry = &reg;
    let mut effective = policy.clone();
    if effective.required_providers.is_empty() {
        effective.required_providers = registry.ids();
    }
    let policy = &effective;
    let git = Git::new(root);
    let base_commit = merge_base(root, base)?;

    let changes = changed_files(root, &base_commit)?;
    let excl = policy.exclusion_set()?;
    let required: Vec<String> = changes.analyzable().map(|c| c.path.clone()).filter(|p| !excl.is_match(p)).collect();
    let all_paths: Vec<String> = changes.files.iter().map(|c| c.path.clone()).collect();
    let before = snapshot_of(root, &all_paths)?;

    let providers: Vec<(String, Arc<dyn AnalyzerProvider>)> =
        policy.required_providers.iter().filter_map(|id| registry.get(id).map(|p| (id.clone(), p))).collect();
    let req = AnalysisRequest {
        session_id: None,
        snapshot_id: before.id.clone(),
        root: root.to_string_lossy().into(),
        files: required.clone(),
        base_ref: Some(base_commit.clone()),
    };

    let outcomes: Vec<ProviderOutcome> = if required.is_empty() {
        vec![]
    } else {
        join_all(providers.iter().map(|(id, p)| analyze(id.clone(), p.clone(), &req, timeout))).await
    };
    let after = snapshot_of(root, &all_paths)?;

    // Baseline: değişen dosyaların taban sürümleri tek bir geçici worktree'de analiz edilir.
    let mut content: BTreeMap<String, String> = BTreeMap::new();
    for p in &required {
        if let Ok(c) = std::fs::read_to_string(root.join(p)) {
            content.insert(p.clone(), c);
        }
    }
    let mut comparison = Comparison::default();
    let mut missing: BTreeSet<String> = BTreeSet::new();
    // Proje düzeyindeki kontroller (build, test) baseline'a göre değerlendirilmez.
    let project_check = |id: &str| registry.get(id).is_some_and(|p| p.descriptor().category == crate::PROJECT_CHECK);
    for r in outcomes.iter().filter(|o| project_check(&o.provider_id)).filter_map(|o| o.result.as_ref()) {
        comparison.classified.extend(compare(&r.findings, &content, &qa_findings::empty_baselines(&required), &changes, policy).classified);
    }
    let analyzed: Vec<(&ProviderOutcome, Arc<dyn AnalyzerProvider>)> = outcomes
        .iter()
        .filter(|o| o.result.is_some() && !project_check(&o.provider_id))
        .filter_map(|o| registry.get(&o.provider_id).map(|p| (o, p)))
        .collect();
    if !analyzed.is_empty() {
        let baselines = baselines(root, &git, &base_commit, &changes, &required, &analyzed, timeout).await;
        for (o, _) in &analyzed {
            let Some(r) = &o.result else { continue };
            let empty = BTreeMap::new();
            let b = baselines.get(&o.provider_id).unwrap_or(&empty);
            let c = compare(&r.findings, &content, b, &changes, policy);
            comparison.classified.extend(c.classified);
            missing.extend(c.baseline_missing);
        }
    }
    comparison.baseline_missing = missing.into_iter().collect();
    // Waiver'lar birleşme tabanından okunur: PR'ın eklediği waiver kendisini geçiremez.
    comparison.apply_report_only(&policy.report_only);
    comparison.apply_waivers(&crate::waivers_at(root, &base_commit, policy));

    let decision = evaluate(&GateInput {
        session_id: SessionId::from("ci"),
        policy,
        expected_snapshot: before.id.clone(),
        current_snapshot: after.id,
        providers: &outcomes,
        comparison: &comparison,
        required_files: &required,
        dirty_buffers: &[],
    });
    Ok(CiReport { base_commit, changed_files: required, decision, findings: comparison.classified, providers: outcomes })
}

async fn analyze(id: String, p: Arc<dyn AnalyzerProvider>, req: &AnalysisRequest, timeout: Duration) -> ProviderOutcome {
    let health = p.health().await;
    if !health.is_healthy() {
        return ProviderOutcome { provider_id: id, health, result: None, error: Some("unhealthy".into()) };
    }
    let (result, error) = match tokio::time::timeout(timeout, p.analyze(req)).await {
        Ok(Ok(r)) => (Some(r), None),
        Ok(Err(e)) => (None, Some(e.to_string())),
        Err(_) => (None, Some(format!("timeout after {}s", timeout.as_secs()))),
    };
    ProviderOutcome { provider_id: id, health, result, error }
}

/// Provider kimliği → (yeni yol → taban bilgisi). Tabanda olmayan dosyaların taban bulgusu boştur;
/// taban analizi başarısız olan dosyalar `findings: None` kalır (policy'ye göre UNKNOWN).
async fn baselines(
    root: &Path,
    git: &Git,
    base_commit: &str,
    changes: &ChangeSet,
    required: &[String],
    providers: &[(&ProviderOutcome, Arc<dyn AnalyzerProvider>)],
    timeout: Duration,
) -> BTreeMap<String, BTreeMap<String, FileBaseline>> {
    let mut template: BTreeMap<String, FileBaseline> = BTreeMap::new();
    let mut to_analyze: Vec<(String, String)> = vec![]; // (yeni yol, taban yolu)
    for c in changes.analyzable().filter(|c| required.contains(&c.path)) {
        match git.show_file(base_commit, c.base_path()) {
            Ok(None) => {
                template.insert(c.path.clone(), FileBaseline { findings: Some(vec![]), content: None });
            }
            Ok(Some(bytes)) => {
                template
                    .insert(c.path.clone(), FileBaseline { findings: None, content: Some(String::from_utf8_lossy(&bytes).into_owned()) });
                to_analyze.push((c.path.clone(), c.base_path().to_owned()));
            }
            Err(_) => {
                template.insert(c.path.clone(), FileBaseline::default());
            }
        }
    }
    let mut out: BTreeMap<String, BTreeMap<String, FileBaseline>> =
        providers.iter().map(|(o, _)| (o.provider_id.clone(), template.clone())).collect();
    if to_analyze.is_empty() {
        return out;
    }
    let dir = std::env::temp_dir().join(format!("qa-ci-baseline-{}", AnalysisId::generate().0));
    if let Err(e) = qa_workspace::materialize_ref(root, &dir, base_commit) {
        tracing::warn!(%e, "baseline worktree açılamadı");
        return out;
    }
    let req = AnalysisRequest {
        session_id: None,
        snapshot_id: SnapshotId(format!("baseline:{base_commit}")),
        root: dir.to_string_lossy().into(),
        files: to_analyze.iter().map(|(_, b)| b.clone()).collect(),
        base_ref: None,
    };
    let runs = join_all(providers.iter().map(|(o, p)| {
        let req = &req;
        async move { (o.provider_id.clone(), tokio::time::timeout(timeout, p.analyze(req)).await) }
    }))
    .await;
    for (pid, res) in runs {
        let Ok(Ok(r)) = res else { continue };
        if !r.completed {
            continue;
        }
        let covered: BTreeSet<&str> = r
            .analyzed_files
            .iter()
            .map(String::as_str)
            .chain(r.skipped_files.iter().filter(|s| s.not_applicable).map(|s| s.path.as_str()))
            .collect();
        let Some(map) = out.get_mut(&pid) else { continue };
        for (new_path, base_path) in &to_analyze {
            if !covered.contains(base_path.as_str()) {
                continue;
            }
            let fs: Vec<Finding> = r.findings.iter().filter(|f| &f.location.path == base_path).cloned().collect();
            if let Some(b) = map.get_mut(new_path) {
                b.findings = Some(fs);
            }
        }
    }
    let _ = qa_workspace::remove_worktree(root, &dir, None);
    out
}

// ---------------------------------------------------------------- SARIF 2.1.0

/// GitHub code scanning ve diğer SARIF tüketicileri için rapor. Engelleyen bulgular `error`,
/// diğerleri `note` seviyesindedir.
pub fn sarif(report: &CiReport) -> serde_json::Value {
    let mut rules: BTreeMap<String, serde_json::Value> = BTreeMap::new();
    let results: Vec<serde_json::Value> = report
        .findings
        .iter()
        .map(|c| {
            let f = &c.finding;
            rules.entry(f.source.rule_id.clone()).or_insert_with(|| {
                // GitHub code scanning `security` ve `external/cwe/cwe-N` etiketlerini tanır.
                let mut tags = vec![];
                if let Some(c) = qa_findings::compliance::cwe(f) {
                    tags.push("security".to_owned());
                    tags.push(format!("external/cwe/{}", c.to_ascii_lowercase()));
                    if let Some(o) = qa_findings::compliance::owasp(&c) {
                        tags.push(format!("external/owasp/{}", o.split(' ').next().unwrap_or(o).to_ascii_lowercase()));
                    }
                }
                serde_json::json!({
                    "id": f.source.rule_id,
                    "shortDescription": {"text": f.source.rule_id},
                    "properties": {"provider": f.source.provider, "tool": f.source.tool, "tags": tags},
                })
            });
            let mut region = serde_json::json!({});
            if let Some(l) = f.location.start_line {
                region["startLine"] = l.into();
                region["endLine"] = f.location.end_line.unwrap_or(l).into();
            }
            serde_json::json!({
                "ruleId": f.source.rule_id,
                "level": if c.blocking { "error" } else { "note" },
                "message": {"text": f.message},
                "locations": [{"physicalLocation": {"artifactLocation": {"uri": f.location.path}, "region": region}}],
                "partialFingerprints": {"qualityagent/v1": f.id},
                "properties": {
                    "provider": f.source.provider,
                    "severity": f.severity,
                    "blocking": c.blocking,
                    "isNew": f.is_new,
                },
            })
        })
        .collect();
    serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {"driver": {
                "name": "QualityAgent",
                "informationUri": "https://github.com/safak-tamses/qualityagent",
                "version": env!("CARGO_PKG_VERSION"),
                "rules": rules.into_values().collect::<Vec<_>>(),
            }},
            "results": results,
            "properties": {"outcome": report.decision.outcome, "baseCommit": report.base_commit},
        }],
    })
}
