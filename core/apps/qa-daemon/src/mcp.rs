//! `qualityagent mcp`: coding agent'lar için MCP sunucusu (stdio).
//!
//! Hook desteği olmayan agent'lar (Cursor, Windsurf, Codex, Zed…) ve hook'u olanlar için ek araç:
//! agent işini bitirmeden önce `check_changes` çağırır, bulguları düzeltir ve tekrar çağırır.
//!
//! Bu bir **danışma** entegrasyonudur: agent aracı çağırmayabilir ya da sonucu yok sayabilir.
//! Zorlama hook'larla (Strict/Assisted) ve CI gate'iyle yapılır; MCP aracı aynı doğrulayıcıları
//! ve aynı policy'yi kullanır, böylece agent CI'da engellenecek sorunu önceden görür.

use crate::policy_cmd;
use qa_domain::GateOutcome;
use rmcp::handler::server::{router::tool::ToolRouter, wrapper::Parameters};
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct CheckArgs {
    /// Repository path (default: the server's working directory).
    #[serde(default)]
    pub path: Option<String>,
    /// Commit or branch to compare against (default: HEAD, i.e. the uncommitted changes).
    /// Use the target branch (e.g. origin/main) to check a whole feature branch.
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct PathArgs {
    /// Repository path (default: the server's working directory).
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct MetricsArgs {
    /// Last N days (default 30; 0 = all time).
    #[serde(default)]
    pub days: Option<u32>,
}

#[derive(Clone)]
pub struct QualityAgentMcp {
    home: PathBuf,
    cwd: PathBuf,
    provider: String,
    timeout: Duration,
    tool_router: ToolRouter<Self>,
}

fn err(e: impl std::fmt::Display) -> String {
    json!({ "error": e.to_string() }).to_string()
}

#[tool_router(router = tool_router)]
impl QualityAgentMcp {
    pub fn new(home: PathBuf, cwd: PathBuf, provider: String, timeout: Duration) -> Self {
        Self { home, cwd, provider, timeout, tool_router: Self::tool_router() }
    }

    fn root(&self, p: Option<&str>) -> Result<PathBuf, String> {
        let p = p.map_or_else(|| self.cwd.clone(), PathBuf::from);
        qa_workspace::Git::new(&p).toplevel().map_err(|_| format!("{} is not inside a git repository", p.display()))
    }

    /// Değişiklikleri doğrulayıcılardan geçirir (CI gate'iyle aynı hat).
    pub async fn check(&self, args: CheckArgs) -> Result<serde_json::Value, String> {
        let root = self.root(args.path.as_deref())?;
        let base = args.base.unwrap_or_else(|| "HEAD".into());
        let (_, org) = policy_cmd::base_layers(&self.home).map_err(|e| format!("{e:#}"))?;
        let policy = qa_orchestrator::ci::policy(&root, &base, &org, None).map_err(|e| e.to_string())?;
        let reg = crate::ci::registry(&self.provider, &self.home);
        let r = qa_orchestrator::ci::run(&root, &base, &reg, &policy, self.timeout).await.map_err(|e| e.to_string())?;
        let blocking: Vec<_> = r
            .findings
            .iter()
            .filter(|c| c.blocking)
            .map(|c| {
                let f = &c.finding;
                json!({
                    "validator": f.source.provider,
                    "rule": f.source.rule_id,
                    "severity": f.severity,
                    "path": f.location.path,
                    "line": f.location.start_line,
                    "message": f.message,
                    "fix": f.remediation.guidance,
                })
            })
            .collect();
        let next = match r.decision.outcome {
            GateOutcome::Pass | GateOutcome::Waived => "Done: no new issues. You may finish.",
            GateOutcome::Fail => {
                "Fix every blocking finding at its location, then call check_changes again. Do not suppress, disable or delete checks, \
                 and do not add exclusions or waivers."
            }
            GateOutcome::Unknown => {
                "The checks could not run completely (see reasons). Report this to the user; do not treat it as a pass."
            }
        };
        Ok(json!({
            "outcome": r.decision.outcome,
            "base": r.base_commit,
            "changedFiles": r.changed_files,
            "blockingFindings": blocking,
            "reasons": qa_orchestrator::reasons_text(&r.decision),
            "validators": r.providers.iter().map(|o| json!({"id": o.provider_id, "health": o.health, "error": o.error})).collect::<Vec<_>>(),
            "next": next,
        }))
    }

    #[tool(
        name = "check_changes",
        description = "Run QualityAgent's quality gate (secret detection, SAST, dependency scan and the repository's build/test \
                       validators, with the organization and repository policy) on your changes. Returns PASS, FAIL or UNKNOWN \
                       and the blocking findings with fix hints. Call it before you finish; if it fails, fix the findings and call \
                       it again. Only issues your change introduced are reported.",
        annotations(read_only_hint = true)
    )]
    async fn check_changes(&self, Parameters(args): Parameters<CheckArgs>) -> String {
        match self.check(args).await {
            Ok(v) => serde_json::to_string_pretty(&v).unwrap_or_default(),
            Err(e) => err(e),
        }
    }

    #[tool(
        name = "gate_status",
        description = "Latest quality gate decision of the QualityAgent session for this repository (when the IDE gate is on): \
                       state, outcome and blocking findings.",
        annotations(read_only_hint = true)
    )]
    async fn gate_status(&self, Parameters(args): Parameters<PathArgs>) -> String {
        let root = match self.root(args.path.as_deref()) {
            Ok(r) => r,
            Err(e) => return err(e),
        };
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || -> Result<serde_json::Value, String> {
            let c = crate::client::Client::connect(&home)
                .map_err(|_| "QualityAgent daemon is not running (the IDE gate is off)".to_string())?;
            let sessions: Vec<qa_domain::QualitySession> = c.get("/sessions?limit=50").map_err(|e| e.to_string())?;
            let canon = std::fs::canonicalize(&root).unwrap_or(root.clone());
            let Some(s) = sessions.into_iter().find(|s| std::fs::canonicalize(&s.repo_root).ok().as_deref() == Some(canon.as_path()))
            else {
                return Ok(json!({ "session": null, "note": "no QualityAgent session for this repository yet" }));
            };
            let v: qa_ipc::SessionView = c.get(&format!("/sessions/{}", s.id)).map_err(|e| e.to_string())?;
            Ok(json!({
                "session": s.id, "agent": s.agent.adapter, "state": s.state, "repairs": s.repair_count, "maxRepairs": s.max_repair_loops,
                "outcome": v.latest_decision.as_ref().map(|d| d.outcome),
                "reasons": v.latest_decision.as_ref().map(qa_orchestrator::reasons_text),
                "blockingFindings": v.latest_decision.as_ref().map(|d| d.blocking_findings.iter().map(|f| json!({
                    "validator": f.source.provider, "rule": f.source.rule_id, "severity": f.severity,
                    "path": f.location.path, "line": f.location.start_line, "message": f.message,
                })).collect::<Vec<_>>()),
            }))
        })
        .await
        .map_err(|e| e.to_string())
        .and_then(|r| r)
        .map_or_else(err, |v| serde_json::to_string_pretty(&v).unwrap_or_default())
    }

    #[tool(
        name = "effective_policy",
        description = "The quality policy that applies to this repository: required validators, profile, waiver rules and the \
                       fields the organization has locked.",
        annotations(read_only_hint = true)
    )]
    async fn effective_policy(&self, Parameters(args): Parameters<PathArgs>) -> String {
        let root = match self.root(args.path.as_deref()) {
            Ok(r) => r,
            Err(e) => return err(e),
        };
        let res = (|| -> anyhow::Result<serde_json::Value> {
            let (org, mut layers) = policy_cmd::base_layers(&self.home)?;
            layers.push(qa_policy::ProjectConfig::load(&root)?.to_layer());
            let p = qa_policy::resolve(&layers)?;
            Ok(json!({
                "organizationPolicy": org.map(|o| json!({"name": o.file.name, "version": o.file.version, "locked": o.file.locked})),
                "policy": p,
            }))
        })();
        res.map_or_else(|e| err(format!("{e:#}")), |v| serde_json::to_string_pretty(&v).unwrap_or_default())
    }

    #[tool(
        name = "quality_metrics",
        description = "QualityAgent metrics: how often the gate blocked AI changes, how often the assistant fixed them, \
                       average repair rounds and the most frequent blocking rules.",
        annotations(read_only_hint = true)
    )]
    async fn quality_metrics(&self, Parameters(args): Parameters<MetricsArgs>) -> String {
        let days = args.days.unwrap_or(30);
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || crate::metrics::load(&home, days))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r.map_err(|e| format!("{e:#}")))
            .map_or_else(err, |m| serde_json::to_string_pretty(&m).unwrap_or_default())
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "qualityagent",
    instructions = "QualityAgent checks AI-written code with deterministic validators. Before you finish a coding task, call \
                    check_changes. If the outcome is FAIL, fix each blocking finding at its location and call check_changes \
                    again until it passes. Never suppress findings, disable rules, add exclusions or write waivers to get a pass."
)]
impl ServerHandler for QualityAgentMcp {}

pub async fn serve(home: &Path, provider: &str, timeout: Duration) -> anyhow::Result<()> {
    let cwd = std::env::current_dir()?;
    let server = QualityAgentMcp::new(home.to_owned(), cwd, provider.to_owned(), timeout);
    let running = server.serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@l"])
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap();
        assert!(ok.success());
    }

    #[tokio::test]
    async fn check_changes_fails_on_a_new_secret_and_passes_after_the_fix() {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let p = repo.path();
        git(p, &["init", "-q", "-b", "main"]);
        std::fs::write(p.join("a.js"), "export const a = 1;\n").unwrap();
        git(p, &["add", "-A"]);
        git(p, &["commit", "-q", "-m", "base"]);
        let mcp = QualityAgentMcp::new(home.path().into(), p.into(), "secrets".into(), Duration::from_secs(30));

        std::fs::write(p.join("pay.js"), "export const STRIPE = \"sk_live_9f8a7b6c5d4e3f2a1b\";\n").unwrap();
        let r = mcp.check(CheckArgs::default()).await.unwrap();
        assert_eq!(r["outcome"], "FAIL", "{r:#}");
        assert_eq!(r["blockingFindings"][0]["rule"], "secrets:stripe-key");
        assert_eq!(r["blockingFindings"][0]["path"], "pay.js");
        assert!(r["next"].as_str().unwrap().contains("do not add exclusions"));

        std::fs::write(p.join("pay.js"), "export const STRIPE = process.env.STRIPE_KEY;\n").unwrap();
        let r = mcp.check(CheckArgs::default()).await.unwrap();
        assert_eq!(r["outcome"], "PASS", "{r:#}");

        let outside = tempfile::tempdir().unwrap();
        let e = mcp.check(CheckArgs { path: Some(outside.path().to_string_lossy().into()), base: None }).await.unwrap_err();
        assert!(e.contains("not inside a git repository"));
    }
}
