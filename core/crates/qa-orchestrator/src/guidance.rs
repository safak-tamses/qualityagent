//! Prompt öncesi rehberlik (platform §6.1 "Policy & Standards Agent", §11 shift-left).
//!
//! Oturumun ilk prompt'unda agent'a kısa, deterministik bir bağlam verilir: gate'in nasıl
//! çalıştığı, bu depoda son 30 günde en sık engelleyen kurallar, production olaylarının kaynağı
//! olan dosyalar ve etkin bağımlılık policy'si. İçerik yalnızca audit kayıtlarından ve depodaki
//! yapılandırmadan gelir; kaynak kod ya da bulgu mesajı içermez.

use crate::Orchestrator;
use qa_domain::*;
use qa_policy::{ProjectConfig, QualityPolicy};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const TOP_RULES: usize = 5;
const TOP_HOTSPOTS: usize = 5;
const WINDOW_DAYS: i64 = 30;

/// Depo için en sık engelleyen kurallar: (sağlayıcı, kural, sayı), azalan.
pub fn top_rules(sessions: &[QualitySession], decisions: &[GateDecision], repo_root: &str) -> Vec<(String, String, u64)> {
    let ids: BTreeSet<&str> = sessions.iter().filter(|s| s.repo_root == repo_root).map(|s| s.id.as_str()).collect();
    let mut counts: BTreeMap<(String, String), u64> = BTreeMap::new();
    for d in decisions.iter().filter(|d| d.outcome == GateOutcome::Fail && ids.contains(d.session_id.as_str())) {
        for f in &d.blocking_findings {
            *counts.entry((f.source.provider.clone(), f.source.rule_id.clone())).or_default() += 1;
        }
    }
    let mut v: Vec<(String, String, u64)> = counts.into_iter().map(|((p, r), n)| (p, r, n)).collect();
    v.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    v.truncate(TOP_RULES);
    v
}

pub fn render(
    policy: &QualityPolicy,
    mode: EnforcementMode,
    cfg: &ProjectConfig,
    rules: &[(String, String, u64)],
    hotspots: &[(String, usize)],
) -> String {
    let mode = match mode {
        EnforcementMode::Strict => "strict: changes reach the main workspace only after the gate passes",
        EnforcementMode::Assisted => "assisted: failing checks come back to you as a follow-up task",
        EnforcementMode::Advisory => "advisory: results are reported, nothing is blocked",
    };
    let mut out = format!(
        "QualityAgent verifies this repository at the end of every turn (profile {}, {mode}). Blocking findings are returned to you as the next task; fix them rather than disabling checks.",
        policy.profile
    );
    if !rules.is_empty() {
        out.push_str("\nRules that most often blocked changes here in the last 30 days:");
        for (p, r, n) in rules {
            out.push_str(&format!("\n- {r} ({p}), {n}×"));
        }
    }
    if !hotspots.is_empty() {
        out.push_str("\nFiles linked to production incidents: change them only together with a test that exercises the change:");
        for (path, n) in hotspots {
            out.push_str(&format!("\n- {path} ({n} incident(s))"));
        }
    }
    if let Some(d) = &cfg.dependencies {
        out.push_str("\nNew dependencies must already exist on the registry");
        let age = d.min_age_days.unwrap_or(14);
        if d.registry.unwrap_or(true) && age > 0 {
            out.push_str(&format!(", be at least {age} days old"));
        }
        if !d.allow.is_empty() {
            out.push_str(&format!(", and be on the approved list ({})", d.allow.join(", ")));
        }
        out.push_str(". Prefer the standard library or packages the project already uses.");
    }
    if !policy.allowed_model_endpoints.is_empty() {
        out.push_str(&format!("\nLLM calls may only go to: {}.", policy.allowed_model_endpoints.join(", ")));
    }
    out.push_str("\nDo not modify agent hooks, permissions, MCP configuration or QualityAgent configuration; a person changes those.");
    out
}

fn hotspots(root: &Path, cfg: &ProjectConfig) -> Vec<(String, usize)> {
    let Some(h) = &cfg.hotspots else { return vec![] };
    let file = h.file.as_deref().unwrap_or(qa_provider_hotspots::DEFAULT_FILE);
    let Ok(text) = std::fs::read_to_string(root.join(file)) else { return vec![] };
    let Ok(f) = serde_json::from_str::<qa_provider_hotspots::HotspotFile>(&text) else { return vec![] };
    let min = h.min_incidents.unwrap_or(1) as usize;
    let mut v: Vec<(String, usize)> =
        f.by_path().into_iter().filter(|(_, i)| i.len() >= min).map(|(p, i)| (p.to_owned(), i.len())).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v.truncate(TOP_HOTSPOTS);
    v
}

impl Orchestrator {
    /// Oturumun ilk prompt'unda agent'a verilecek bağlam (`enforcement.promptGuidance: false` ile kapanır).
    pub fn prompt_guidance(&self, s: &QualitySession) -> Option<String> {
        let cfg = self.session_config(s).ok()?;
        if cfg.enforcement.prompt_guidance == Some(false) {
            return None;
        }
        let policy = self.policy_with(&cfg).ok()?;
        let since = Timestamp::from_datetime(::time::OffsetDateTime::now_utc() - ::time::Duration::days(WINDOW_DAYS));
        let sessions = self.store().list_sessions(1000).unwrap_or_default();
        let decisions = self.store().decisions_since(Some(&since.0)).unwrap_or_default();
        let rules = top_rules(&sessions, &decisions, &s.repo_root);
        Some(render(&policy, s.enforcement, &cfg, &rules, &hotspots(Path::new(&s.repo_root), &cfg)))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn guidance_lists_repository_rules_hotspots_and_dependency_policy() {
        let cfg: ProjectConfig = ProjectConfig::parse("dependencies:\n  allow: [\"npm:@acme/*\"]\n").unwrap();
        let rules =
            vec![("sonarqube-ide".to_string(), "javascript:S4790".to_string(), 12), ("pattern".into(), "qa:sql-injection".into(), 3)];
        let text = render(&QualityPolicy::default(), EnforcementMode::Strict, &cfg, &rules, &[("src/pay.js".into(), 2)]);
        assert!(text.contains("- javascript:S4790 (sonarqube-ide), 12×"), "{text}");
        assert!(text.contains("- src/pay.js (2 incident(s))"));
        assert!(text.contains("approved list (npm:@acme/*)"));
        assert!(text.contains("strict: changes reach the main workspace only after the gate passes"));
        assert!(!text.contains("LLM calls"));
    }
}
