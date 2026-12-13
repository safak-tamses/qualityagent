//! Sözleşmelerin dil bağımsız JSON Schema'ları (platform §17 SDK, §19.3 `schemas/`).

use anyhow::Result;
use schemars::schema_for;
use std::path::Path;

pub fn write_all(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let schemas = [
        ("events/event-envelope", schema_for!(qa_domain::EventEnvelope)),
        ("findings/finding", schema_for!(qa_domain::Finding)),
        ("findings/analysis-request", schema_for!(qa_domain::AnalysisRequest)),
        ("findings/analysis-result", schema_for!(qa_domain::AnalysisResult)),
        ("findings/gate-decision", schema_for!(qa_domain::GateDecision)),
        ("findings/remediation-task", schema_for!(qa_domain::RemediationTask)),
        ("api/quality-session", schema_for!(qa_domain::QualitySession)),
        ("manifests/adapter-descriptor", schema_for!(qa_domain::AdapterDescriptor)),
        ("manifests/agent-manifest", schema_for!(qa_domain::AgentManifest)),
        ("policies/quality-policy", schema_for!(qa_policy::QualityPolicy)),
        ("policies/project-config", schema_for!(qa_policy::ProjectConfig)),
        ("events/adapter-event-request", schema_for!(qa_ipc::AdapterEventRequest)),
        ("events/event-response", schema_for!(qa_ipc::EventResponse)),
        ("api/create-session-request", schema_for!(qa_ipc::CreateSessionRequest)),
        ("api/session-view", schema_for!(qa_ipc::SessionView)),
        ("api/promote-request", schema_for!(qa_ipc::PromoteRequest)),
        ("api/capabilities-response", schema_for!(qa_ipc::CapabilitiesResponse)),
        ("api/metrics", schema_for!(qa_domain::Metrics)),
        ("providers/validator-request", schema_for!(qa_provider_command::Request)),
        ("providers/validator-response", schema_for!(qa_provider_command::Response)),
        ("policies/waivers", schema_for!(qa_policy::waivers::WaiverFile)),
        ("policies/org-policy", schema_for!(qa_policy::org::OrgPolicyFile)),
    ];
    for (name, s) in schemas {
        let p = out.join(format!("{name}.schema.json"));
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&p, serde_json::to_string_pretty(&s)? + "\n")?;
        println!("{}", p.display());
    }
    Ok(())
}
