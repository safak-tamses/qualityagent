//! Performans gate'i (platform Faz 6 "performans agent'ı").
//!
//! Benchmark ya da yük testi komutunu çalıştırır, JSON raporundan metrikleri okur ve iki şeyi
//! denetler:
//! - mutlak bütçe (`max`, `min`);
//! - depoda tutulan referans rapora göre kötüleşme (`maxRegressionPercent`). Referans taban
//!   sürümünden okunur: agent referansı aynı değişiklikte gevşetemez.
//!
//! Rapor herhangi bir JSON olabilir; metrik noktalı yolla seçilir (ör. k6 `--summary-export`
//! çıktısında `metrics.http_req_duration.p(95)`).

use async_trait::async_trait;
use qa_domain::*;
use qa_policy::{PerformanceConfig, PerformanceMetric};
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PROVIDER_ID: &str = "performance";
const TOOL: &str = "qualityagent-performance";

/// Noktalı yolla değer (dizi elemanı için sayısal parça).
pub fn lookup(v: &Value, path: &str) -> Option<f64> {
    let mut cur = v;
    for part in path.split('.') {
        cur = match cur {
            Value::Object(m) => m.get(part)?,
            Value::Array(a) => a.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    cur.as_f64()
}

/// Bir metriğin ihlali: (kural, mesaj).
pub fn evaluate(m: &PerformanceMetric, current: f64, baseline: Option<f64>) -> Vec<(&'static str, String)> {
    let mut out = vec![];
    if let Some(max) = m.max
        && current > max
    {
        out.push(("performance:budget-exceeded", format!("{}: {current} exceeds the budget of {max}", m.name)));
    }
    if let Some(min) = m.min
        && current < min
    {
        out.push(("performance:budget-exceeded", format!("{}: {current} is below the minimum of {min}", m.name)));
    }
    if let (Some(limit), Some(base)) = (m.max_regression_percent, baseline)
        && base != 0.0
    {
        let worse = if m.higher_is_better { (base - current) / base.abs() } else { (current - base) / base.abs() } * 100.0;
        if worse > limit {
            out.push(("performance:regression", format!("{}: {current} vs baseline {base} is {worse:.1}% worse (limit {limit}%)", m.name)));
        }
    }
    out
}

pub struct PerformanceProvider {
    cfg: PerformanceConfig,
    timeout: Option<Duration>,
}

impl PerformanceProvider {
    pub fn new(cfg: PerformanceConfig) -> Self {
        Self { cfg, timeout: None }
    }

    pub fn with_timeout(mut self, t: Duration) -> Self {
        self.timeout = Some(t);
        self
    }

    /// Komutu çalıştırır; başarısızsa mesaj döner.
    async fn run_command(&self, root: &Path) -> Result<Option<String>, ProviderError> {
        let Some((prog, args)) = self.cfg.command.split_first() else { return Ok(None) };
        let prog =
            if Path::new(prog).components().count() > 1 && Path::new(prog).is_relative() { root.join(prog) } else { PathBuf::from(prog) };
        let fut = tokio::process::Command::new(&prog)
            .args(args)
            .current_dir(root)
            .envs(&self.cfg.env)
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output();
        let out = match self.timeout {
            Some(t) => tokio::time::timeout(t, fut).await.map_err(|_| ProviderError::Timeout(t.as_secs()))?,
            None => fut.await,
        }
        .map_err(|e| ProviderError::Unavailable(format!("{}: {e}", prog.display())))?;
        if out.status.success() {
            return Ok(None);
        }
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        let tail: Vec<&str> = text.lines().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
        Ok(Some(format!(
            "`{}` failed (exit {}). Performance could not be measured.\n{}",
            self.cfg.command.join(" "),
            out.status.code().map_or("signal".into(), |c| c.to_string()),
            tail.join("\n")
        )))
    }

    async fn baseline(&self, root: &Path, base: Option<&str>) -> Result<Option<Value>, ProviderError> {
        let (Some(file), Some(base)) = (&self.cfg.baseline, base) else { return Ok(None) };
        let o = tokio::process::Command::new("git").arg("-C").arg(root).args(["show", &format!("{base}:{file}")]).output().await?;
        if !o.status.success() {
            return Ok(None); // referans henüz yok: yalnızca mutlak bütçeler
        }
        serde_json::from_slice(&o.stdout).map(Some).map_err(|e| ProviderError::Protocol(format!("baseline {file}: {e}")))
    }

    fn finding(req: &AnalysisRequest, rule: &str, message: String) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: PROVIDER_ID.into(), tool: TOOL.into(), engine_version: None, rule_id: rule.into() },
            category: FindingCategory::Reliability,
            severity: Severity::Major,
            confidence: Confidence::Medium,
            status: FindingStatus::Open,
            is_new: true,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path: PROJECT_SCOPE.into(), start_line: None, end_line: None },
            message,
            snapshot_id: Some(req.snapshot_id.clone()),
            provider_issue_id: None,
            remediation: RemediationHint {
                allowed: true,
                scope: "performance".into(),
                guidance: Some("Find what in this change made the metric worse (extra queries, allocations, blocking calls, missing cache) and fix it. Do not change the budget or the baseline file.".into()),
            },
            raw: None,
        }
    }
}

#[async_trait]
impl AnalyzerProvider for PerformanceProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Performance".into(),
            tool: TOOL.into(),
            category: "project-check".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: false,
            project_analysis: true,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["*".into()],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let report = root.join(&self.cfg.report);
        let mut findings = vec![];
        if !self.cfg.command.is_empty() {
            // Eski bir rapor ölçüm sanılmasın.
            let _ = std::fs::remove_file(&report);
        }
        if let Some(msg) = self.run_command(root).await? {
            findings.push(Self::finding(req, "performance:command-failed", msg));
        } else {
            let text =
                std::fs::read(&report).map_err(|e| ProviderError::Unavailable(format!("performance report {}: {e}", self.cfg.report)))?;
            let current: Value = serde_json::from_slice(&text)
                .map_err(|e| ProviderError::Protocol(format!("performance report {}: {e}", self.cfg.report)))?;
            let baseline = self.baseline(root, req.base_ref.as_deref()).await?;
            for m in &self.cfg.metrics {
                let Some(v) = lookup(&current, &m.path) else {
                    return Err(ProviderError::Protocol(format!(
                        "performance metric {}: no number at `{}` in {}",
                        m.name, m.path, self.cfg.report
                    )));
                };
                let b = baseline.as_ref().and_then(|b| lookup(b, &m.path));
                for (rule, msg) in evaluate(m, v, b) {
                    findings.push(Self::finding(req, rule, msg));
                }
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: vec![],
            skipped_files: vec![],
            findings,
            completed: true,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn metric(path: &str) -> PerformanceMetric {
        PerformanceMetric {
            name: "p95".into(),
            path: path.into(),
            max: Some(300.0),
            min: None,
            max_regression_percent: Some(10.0),
            higher_is_better: false,
        }
    }

    #[test]
    fn lookup_and_evaluate() {
        let k6: Value =
            serde_json::json!({"metrics": {"http_req_duration": {"p(95)": 250.5}, "iterations": {"rate": 40}}, "runs": [{"ms": 7}]});
        assert_eq!(lookup(&k6, "metrics.http_req_duration.p(95)"), Some(250.5));
        assert_eq!(lookup(&k6, "runs.0.ms"), Some(7.0));
        assert_eq!(lookup(&k6, "metrics.missing"), None);
        let m = metric("x");
        assert!(evaluate(&m, 250.0, Some(240.0)).is_empty());
        assert_eq!(evaluate(&m, 280.0, Some(240.0))[0].0, "performance:regression");
        assert_eq!(evaluate(&m, 320.0, None)[0].0, "performance:budget-exceeded");
        let tput = PerformanceMetric {
            name: "rps".into(),
            path: "x".into(),
            max: None,
            min: Some(30.0),
            max_regression_percent: Some(5.0),
            higher_is_better: true,
        };
        assert!(evaluate(&tput, 39.0, Some(40.0)).is_empty());
        let r = evaluate(&tput, 25.0, Some(40.0));
        assert_eq!(r.iter().map(|x| x.0).collect::<Vec<_>>(), ["performance:budget-exceeded", "performance:regression"]);
    }

    /// Benchmark komutu bir shell betiği olduğundan yalnızca Unix'te.
    #[cfg(unix)]
    #[tokio::test]
    async fn regression_against_the_base_revision_baseline() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        let git = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(r)
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(a)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(r.join("perf-baseline.json"), r#"{"p95": 100}"#).unwrap();
        std::fs::write(r.join("bench.sh"), "#!/bin/sh\necho \"{\\\"p95\\\": $(cat latency)}\" > bench.json\n").unwrap();
        std::fs::write(r.join("latency"), "104").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(r.join("bench.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "init"]);
        let cfg = PerformanceConfig {
            command: vec!["./bench.sh".into()],
            report: "bench.json".into(),
            baseline: Some("perf-baseline.json".into()),
            metrics: vec![PerformanceMetric { max: None, ..metric("p95") }],
            env: Default::default(),
        };
        let p = PerformanceProvider::new(cfg);
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: r.to_string_lossy().into(),
            files: vec![],
            base_ref: Some("HEAD".into()),
        };
        assert!(p.analyze(&req).await.unwrap().findings.is_empty());
        std::fs::write(r.join("latency"), "130").unwrap();
        // Agent referansı da gevşetse taban sürümdeki referans kullanılır.
        std::fs::write(r.join("perf-baseline.json"), r#"{"p95": 130}"#).unwrap();
        let f = p.analyze(&req).await.unwrap().findings;
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("30.0% worse"), "{}", f[0].message);
    }
}
