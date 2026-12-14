//! Production telemetrisinden geri besleme (platform Faz 9).
//!
//! `qualityagent telemetry import` production olaylarını (hata yığınları) depodaki dosya ve
//! satırlara, `git blame` ile de onları getiren commit'e bağlar. Sonuç `.qualityagent/hotspots.json`
//! dosyasıdır. Bu provider, olay kaynağı bir dosyayı değiştiren her değişikliğin, o dosyayı
//! doğrudan ya da dolaylı import eden bir testi de değiştirmesini ya da eklemesini ister.
//! Böylece production'da kırılan kod, yeniden testsiz değiştirilemez.
//!
//! Hotspot listesi değişikliğin taban sürümünden okunur: agent dosyayı silerek ya da düzenleyerek
//! kuralı atlatamaz.

use async_trait::async_trait;
use qa_domain::*;
use qa_policy::HotspotsConfig;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const PROVIDER_ID: &str = "hotspots";
const TOOL: &str = "qualityagent-hotspots";
pub const DEFAULT_FILE: &str = ".qualityagent/hotspots.json";

/// Hatayı getiren değişikliğin geçtiği QualityAgent oturumu (sezgisel eşleşme).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attribution {
    pub session_id: String,
    pub agent: String,
    pub gated_at: String,
    pub outcome: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Incident {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub severity: Option<String>,
    /// `sentry`, `generic`…
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub occurred_at: Option<String>,
    /// Depo köküne göre yol.
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    /// Satırı son değiştiren commit.
    #[serde(default)]
    pub commit: Option<String>,
    #[serde(default)]
    pub committed_at: Option<String>,
    #[serde(default)]
    pub attribution: Option<Attribution>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotspotFile {
    #[serde(default)]
    pub incidents: Vec<Incident>,
}

impl HotspotFile {
    /// Aynı kimlikli olay bir kez tutulur (yenisi eskisinin yerine geçer).
    pub fn merge(&mut self, new: Vec<Incident>) -> usize {
        let mut added = 0;
        for i in new {
            match self.incidents.iter_mut().find(|x| x.id == i.id) {
                Some(x) => *x = i,
                None => {
                    self.incidents.push(i);
                    added += 1;
                }
            }
        }
        self.incidents.sort_by(|a, b| a.path.cmp(&b.path).then(a.id.cmp(&b.id)));
        added
    }

    /// Yol → olaylar.
    pub fn by_path(&self) -> BTreeMap<&str, Vec<&Incident>> {
        let mut m: BTreeMap<&str, Vec<&Incident>> = BTreeMap::new();
        for i in &self.incidents {
            m.entry(i.path.as_str()).or_default().push(i);
        }
        m
    }
}

pub struct HotspotsProvider {
    cfg: HotspotsConfig,
}

impl HotspotsProvider {
    pub fn new(cfg: HotspotsConfig) -> Self {
        Self { cfg }
    }

    fn file(&self) -> &str {
        self.cfg.file.as_deref().unwrap_or(DEFAULT_FILE)
    }

    /// Kural: eşiği aşan hotspot dosyası değiştiyse, onu import eden testlerden biri de
    /// değişmiş olmalı.
    pub fn violations<'a>(
        &self,
        hotspots: &'a HotspotFile,
        graph: &qa_impact::Graph,
        changed: &[String],
        exists: impl Fn(&str) -> bool,
    ) -> Vec<(String, Vec<&'a Incident>)> {
        let tests = qa_impact::test_set(&self.cfg.tests);
        let min = self.cfg.min_incidents.unwrap_or(1).max(1) as usize;
        let by_path = hotspots.by_path();
        changed
            .iter()
            .filter(|f| exists(f) && !tests.is_match(f.as_str()))
            .filter_map(|f| by_path.get(f.as_str()).filter(|v| v.len() >= min).map(|v| (f, v)))
            .filter(|(f, _)| {
                let covering = graph.impact(std::slice::from_ref(*f), &tests).tests;
                !covering.iter().any(|t| changed.contains(t))
            })
            .map(|(f, v)| (f.clone(), v.clone()))
            .collect()
    }
}

async fn read_hotspots(root: &Path, base: Option<&str>, file: &str) -> Result<HotspotFile, ProviderError> {
    let text = match base {
        Some(b) => {
            let o = tokio::process::Command::new("git").arg("-C").arg(root).args(["show", &format!("{b}:{file}")]).output().await?;
            if !o.status.success() {
                return Ok(HotspotFile::default());
            }
            String::from_utf8_lossy(&o.stdout).into_owned()
        }
        None => match tokio::fs::read_to_string(root.join(file)).await {
            Ok(t) => t,
            Err(_) => return Ok(HotspotFile::default()),
        },
    };
    serde_json::from_str(&text).map_err(|e| ProviderError::Config(format!("{file}: {e}")))
}

#[async_trait]
impl AnalyzerProvider for HotspotsProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Production hotspots".into(),
            tool: TOOL.into(),
            category: "project-check".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec![],
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root).to_owned();
        let hotspots = read_hotspots(&root, req.base_ref.as_deref(), self.file()).await?;
        let changed = req.files.clone();
        let violations: Vec<(String, Vec<Incident>)> = if hotspots.incidents.is_empty() {
            vec![]
        } else {
            let cfg = self.cfg.clone();
            tokio::task::spawn_blocking(move || {
                let p = HotspotsProvider { cfg };
                p.violations(&hotspots, &qa_impact::graph_of(&root), &changed, |f| root.join(f).is_file())
                    .into_iter()
                    .map(|(f, v)| (f, v.into_iter().cloned().collect()))
                    .collect()
            })
            .await
            .map_err(|e| ProviderError::Protocol(e.to_string()))?
        };
        let findings = violations
            .into_iter()
            .map(|(f, incidents)| {
                let lines: Vec<String> = incidents
                    .iter()
                    .take(3)
                    .map(|i| format!("{}{} ({})", i.title, i.line.map(|l| format!(" at line {l}")).unwrap_or_default(), i.id))
                    .collect();
                Finding {
                    id: String::new(),
                    source: FindingSource {
                        provider: PROVIDER_ID.into(),
                        tool: TOOL.into(),
                        engine_version: None,
                        rule_id: "hotspot:untested-change".into(),
                    },
                    category: FindingCategory::Test,
                    severity: Severity::Critical,
                    confidence: Confidence::High,
                    status: FindingStatus::Open,
                    is_new: true,
                    baseline_match: BaselineMatch::Unknown,
                    location: Location { path: f.clone(), start_line: None, end_line: None },
                    message: format!(
                        "{f} caused {} production incident(s): {}. Changes to it must come with a test that exercises it.",
                        incidents.len(),
                        lines.join("; ")
                    ),
                    snapshot_id: Some(req.snapshot_id.clone()),
                    provider_issue_id: None,
                    remediation: RemediationHint {
                        allowed: true,
                        scope: "tests".into(),
                        guidance: Some(
                            "Add or update a test that imports this module and reproduces the failure from the incident, then make it pass.".into(),
                        ),
                    },
                    raw: None,
                }
            })
            .collect();
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: req.files.clone(),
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

    fn incident(id: &str, path: &str) -> Incident {
        Incident {
            id: id.into(),
            title: "TypeError: x is undefined".into(),
            severity: None,
            source: "generic".into(),
            occurred_at: None,
            path: path.into(),
            line: Some(3),
            commit: None,
            committed_at: None,
            attribution: None,
        }
    }

    #[test]
    fn hotspot_changes_need_a_changed_test() {
        let files: BTreeMap<&str, &str> = [
            ("src/pay.ts", "export const pay = 1;\n"),
            ("src/pay.test.ts", "import { pay } from './pay';\n"),
            ("src/cart.ts", "export const c = 1;\n"),
        ]
        .into();
        let names: Vec<String> = files.keys().map(|s| s.to_string()).collect();
        let g = qa_impact::Graph::build(&names, |f| files.get(f).map(|s| s.to_string()));
        let mut h = HotspotFile::default();
        assert_eq!(h.merge(vec![incident("e1", "src/pay.ts"), incident("e2", "src/pay.ts")]), 2);
        assert_eq!(h.merge(vec![incident("e1", "src/pay.ts")]), 0, "same incident is not counted twice");
        let p = HotspotsProvider::new(HotspotsConfig::default());
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();

        // Hotspot değişti, testi değişmedi: ihlal. Hotspot olmayan dosya serbest.
        let v = p.violations(&h, &g, &s(&["src/pay.ts", "src/cart.ts"]), |_| true);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].0, "src/pay.ts");
        assert_eq!(v[0].1.len(), 2);
        // Testiyle birlikte değişti: geçer.
        assert!(p.violations(&h, &g, &s(&["src/pay.ts", "src/pay.test.ts"]), |_| true).is_empty());
        // Eşik: 3 olay gerekiyorsa 2 olay yetmez.
        let p3 = HotspotsProvider::new(HotspotsConfig { min_incidents: Some(3), ..Default::default() });
        assert!(p3.violations(&h, &g, &s(&["src/pay.ts"]), |_| true).is_empty());
    }

    #[tokio::test]
    async fn hotspots_are_read_from_the_base_revision() {
        let d = tempfile::tempdir().unwrap();
        let git = |args: &[&str]| {
            let o = std::process::Command::new("git").arg("-C").arg(d.path()).args(args).output().unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(d.path().join(".qualityagent")).unwrap();
        let h = HotspotFile { incidents: vec![incident("e1", "pay.js")] };
        std::fs::write(d.path().join(DEFAULT_FILE), serde_json::to_string(&h).unwrap()).unwrap();
        std::fs::write(d.path().join("pay.js"), "export const p = 1;\n").unwrap();
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "base"]);
        // Agent hotspot dosyasını siler ve kodu değiştirir.
        std::fs::remove_file(d.path().join(DEFAULT_FILE)).unwrap();
        std::fs::write(d.path().join("pay.js"), "export const p = 2;\n").unwrap();
        let req = AnalysisRequest {
            session_id: None,
            root: d.path().to_string_lossy().into_owned(),
            files: vec!["pay.js".into()],
            snapshot_id: SnapshotId("sha256:x".into()),
            base_ref: Some("HEAD".into()),
        };
        let r = HotspotsProvider::new(HotspotsConfig::default()).analyze(&req).await.unwrap();
        assert_eq!(r.findings.len(), 1, "the deleted list still applies");
        assert_eq!(r.findings[0].source.rule_id, "hotspot:untested-change");
        assert!(r.findings[0].message.contains("1 production incident"));
    }
}
