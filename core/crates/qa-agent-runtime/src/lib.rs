//! QualityAgent Managed Runtime (MVP §9.3.2, platform `qa-agent-runtime`).
//!
//! Harici bir istemci kullanmadan: prompt alınır, şirket LLM'i (OpenAI-compatible)
//! çağrılır, dosya araçları yalnızca candidate worktree'ye yazar. Agent turu
//! bittiğinde (tool çağrısı yok) Core gate'i çalıştırır; feedback aynı konuşmaya
//! eklenir. Lifecycle ve loop tamamen Core'dadır → izolasyon `WORKTREE`, mod Strict.

pub mod tools;

use async_trait::async_trait;
use qa_domain::{EventEnvelope, EventSource, EventType, QualitySession, SessionId, SessionState};
use qa_ipc::{AdapterEventRequest, CreateSessionRequest, Directive};
use qa_orchestrator::{Orchestrator, adapters::MANAGED_RUNTIME};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SYSTEM_PROMPT: &str = "You are a careful software engineer working inside a git repository. \
Use the provided tools to inspect and change files; paths are relative to the repository root. \
When the task is complete, reply with a short summary and no tool calls. \
If a quality gate reports issues, fix all of them in the same files without suppressing rules.";

/// OpenAI-compatible chat istemcisi (test için sahte uygulanabilir).
#[async_trait]
pub trait LlmClient: Send + Sync {
    /// Asistan mesajını (`role`, `content`, `tool_calls`) döndürür.
    async fn chat(&self, messages: &[Value], tools: &Value) -> Result<Value, String>;
}

#[derive(Clone, Debug)]
pub struct OpenAiClient {
    pub base_url: String,
    pub model: String,
    pub api_key_env: Option<String>,
    pub timeout: Duration,
}

#[async_trait]
impl LlmClient for OpenAiClient {
    async fn chat(&self, messages: &[Value], tools: &Value) -> Result<Value, String> {
        let url = format!("{}/chat/completions", self.base_url.trim_end_matches('/'));
        let body = json!({"model": self.model, "messages": messages, "tools": tools, "stream": false});
        let key = self.api_key_env.as_deref().and_then(qa_ipc::secret);
        let timeout = self.timeout;
        tokio::task::spawn_blocking(move || {
            let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into();
            let mut r = agent.post(&url).header("content-type", "application/json");
            if let Some(k) = &key {
                r = r.header("authorization", &format!("Bearer {k}"));
            }
            let mut resp = r.send_json(&body).map_err(|e| e.to_string())?;
            let status = resp.status().as_u16();
            let text = resp.body_mut().read_to_string().map_err(|e| e.to_string())?;
            if status >= 300 {
                return Err(format!("LLM HTTP {status}: {text}"));
            }
            let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            Ok(v["choices"][0]["message"].clone())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRequest {
    /// Depo içindeki herhangi bir yol.
    pub path: String,
    pub prompt: String,
    /// Toplam LLM çağrısı üst sınırı (varsayılan 60).
    #[serde(default)]
    pub max_steps: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunReport {
    pub session_id: SessionId,
    pub state: SessionState,
    pub llm_calls: u32,
    pub gate_rounds: u32,
    pub final_message: String,
    pub transcript: String,
}

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    #[error("core: {0}")]
    Core(String),
    #[error("llm: {0}")]
    Llm(String),
    #[error("step limit reached ({0})")]
    StepLimit(u32),
}

fn event(t: EventType, s: &QualitySession, payload: Value) -> AdapterEventRequest {
    let mut e = EventEnvelope::new(
        t,
        EventSource { kind: "managed-runtime".into(), id: MANAGED_RUNTIME.into(), version: Some(env!("CARGO_PKG_VERSION").into()) },
        payload,
    );
    e.session_id = Some(s.id.clone());
    AdapterEventRequest {
        adapter: MANAGED_RUNTIME.into(),
        external_session_id: s.agent.external_session_id.as_ref().map(|x| x.0.clone()),
        cwd: s.candidate_root.clone(),
        event: e,
        stop_hook_active: false,
    }
}

/// Oturumu açar (Worktree izolasyonu); döngüyü `drive` yürütür.
pub fn start(orch: &Orchestrator, req: &RunRequest) -> Result<QualitySession, RuntimeError> {
    let v = orch
        .create_session(&CreateSessionRequest {
            path: req.path.clone(),
            adapter: MANAGED_RUNTIME.into(),
            external_session_id: Some(format!("mr_{}", SessionId::generate().as_str())),
            isolation: Some(qa_domain::IsolationStrategy::Worktree),
            prompt_hash: None,
        })
        .map_err(|e| RuntimeError::Core(e.to_string()))?;
    Ok(v.session)
}

pub async fn drive(orch: &Orchestrator, llm: &dyn LlmClient, session: QualitySession, req: &RunRequest) -> Result<RunReport, RuntimeError> {
    let core = |e: qa_orchestrator::OrchestratorError| RuntimeError::Core(e.to_string());
    // Araç izinleri oturumun policy'sinden (kurum katmanı kilitleyebilir).
    let perms = orch.session_policy(&session).map_err(core)?.runtime_permissions;
    let sandbox = tools::Sandbox::with_permissions(Path::new(&session.candidate_root), perms.clone())
        .map_err(|e| RuntimeError::Core(e.to_string()))?;
    let defs = tools::definitions_for(&perms);
    let mut messages = vec![json!({"role": "system", "content": SYSTEM_PROMPT}), json!({"role": "user", "content": req.prompt})];
    orch.handle_event(event(EventType::PromptSubmitted, &session, json!({}))).await.map_err(core)?;

    let max = req.max_steps.unwrap_or(60);
    let (mut calls, mut rounds) = (0u32, 0u32);
    let transcript = Orchestrator::session_dir(&session).join("transcript.json");
    let save = |m: &Vec<Value>| {
        let _ = std::fs::write(&transcript, serde_json::to_vec_pretty(m).unwrap_or_default());
    };
    loop {
        if calls >= max {
            save(&messages);
            let _ = orch.cancel(&session.id);
            return Err(RuntimeError::StepLimit(max));
        }
        calls += 1;
        let msg = match llm.chat(&messages, &defs).await {
            Ok(m) => m,
            Err(e) => {
                save(&messages);
                let _ = orch.cancel(&session.id);
                return Err(RuntimeError::Llm(e));
            }
        };
        let tool_calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
        let mut assistant = json!({"role": "assistant", "content": msg["content"].clone()});
        if !tool_calls.is_empty() {
            assistant["tool_calls"] = Value::Array(tool_calls.clone());
        }
        messages.push(assistant);

        if tool_calls.is_empty() {
            // Tur bitti → gate.
            rounds += 1;
            let r = orch.handle_event(event(EventType::TurnCompleted, &session, json!({}))).await.map_err(core)?;
            match r.directive {
                Directive::Continue { reason } => {
                    messages.push(json!({"role": "user", "content": reason}));
                    save(&messages);
                    continue;
                }
                Directive::Allow { message } => {
                    save(&messages);
                    return Ok(report(orch, &session, calls, rounds, msg["content"].as_str().unwrap_or(""), message, &transcript));
                }
                Directive::Deny { reason } => {
                    save(&messages);
                    return Ok(report(orch, &session, calls, rounds, msg["content"].as_str().unwrap_or(""), Some(reason), &transcript));
                }
            }
        }

        let mut wrote = vec![];
        for c in &tool_calls {
            let name = c["function"]["name"].as_str().unwrap_or("");
            let args: Value = c["function"]["arguments"]
                .as_str()
                .and_then(|a| serde_json::from_str(a).ok())
                .unwrap_or_else(|| c["function"]["arguments"].clone());
            let out = if name == "run_command" { sandbox.run_command(&args).await } else { sandbox.call(name, &args) };
            if out.denied {
                let payload = json!({"tool": name, "arguments": args, "reason": out.output});
                let _ = orch.handle_event(event(EventType::Other("managed-runtime.tool-denied".into()), &session, payload)).await;
            }
            if let Some(w) = out.wrote {
                wrote.push(w);
            }
            messages.push(json!({"role": "tool", "tool_call_id": c["id"].clone(), "content": out.output}));
        }
        if !wrote.is_empty() {
            let abs: Vec<String> =
                wrote.iter().map(|w| PathBuf::from(&session.candidate_root).join(w).to_string_lossy().into_owned()).collect();
            let _ = orch.handle_event(event(EventType::ToolPost, &session, json!({"files": abs}))).await;
        }
    }
}

fn report(
    orch: &Orchestrator,
    s: &QualitySession,
    calls: u32,
    rounds: u32,
    content: &str,
    note: Option<String>,
    transcript: &Path,
) -> RunReport {
    let state = orch.view(&s.id).map(|v| v.session.state).unwrap_or(SessionState::Failed);
    let final_message = match note {
        Some(n) if !n.is_empty() => format!("{content}\n\n[QualityAgent] {n}"),
        _ => content.to_owned(),
    };
    RunReport {
        session_id: s.id.clone(),
        state,
        llm_calls: calls,
        gate_rounds: rounds,
        final_message,
        transcript: transcript.to_string_lossy().into_owned(),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
