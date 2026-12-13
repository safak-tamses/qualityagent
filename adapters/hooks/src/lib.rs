//! Hook adapter'ı: agent'ın hook JSON'unu platform `EventEnvelope`'ına, Core'un
//! `Directive`'ini agent'ın beklediği çıktıya çevirir. Durumsuzdur; döngü
//! sayacı ve tüm kararlar Core'dadır (`stop_hook_active` ile kısa devre yapılmaz).
//!
//! Claude Code ve VS Code agent hooks aynı biçimi kullanır (VS Code, Claude
//! Code hook yapılandırmasıyla uyumludur); alan adlarının camelCase
//! varyantları da kabul edilir.

use qa_domain::{EventEnvelope, EventSource, EventType};
use qa_ipc::{AdapterEventRequest, Directive};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const CLAUDE_CODE: &str = "claude-code";
pub const COPILOT_VSCODE: &str = "copilot-vscode";
pub const COPILOT_CLI: &str = "copilot-cli";

/// Dosya yazan araçlar (Claude Code ve VS Code/Copilot adları).
const WRITE_TOOLS: &[&str] = &[
    "Write",
    "Edit",
    "MultiEdit",
    "NotebookEdit",
    "create_file",
    "replace_string_in_file",
    "multi_replace_string_in_file",
    "insert_edit_into_file",
    "edit_file",
    "apply_patch",
    "editFiles",
    "createFile",
];

fn field<'a>(v: &'a Value, snake: &str, camel: &str) -> Option<&'a Value> {
    v.get(snake).or_else(|| v.get(camel))
}

fn s(v: &Value, snake: &str, camel: &str) -> Option<String> {
    field(v, snake, camel).and_then(Value::as_str).map(str::to_owned)
}

pub fn event_name(input: &Value) -> String {
    s(input, "hook_event_name", "hookEventName").unwrap_or_default()
}

/// Bir araç çağrısının yazacağı dosya yolları (mutlak).
pub fn written_paths(input: &Value, cwd: &str) -> Vec<String> {
    let tool = s(input, "tool_name", "toolName").unwrap_or_default();
    if !WRITE_TOOLS.iter().any(|t| t.eq_ignore_ascii_case(&tool)) {
        return vec![];
    }
    let ti = field(input, "tool_input", "toolInput").cloned().unwrap_or(Value::Null);
    let mut out = vec![];
    for k in ["file_path", "filePath", "notebook_path", "path"] {
        if let Some(p) = ti.get(k).and_then(Value::as_str) {
            out.push(p.to_owned());
        }
    }
    if let Some(a) = ti.get("files").and_then(Value::as_array) {
        out.extend(
            a.iter().filter_map(|x| x.as_str().map(str::to_owned).or_else(|| x.get("path").and_then(Value::as_str).map(str::to_owned))),
        );
    }
    out.into_iter().map(|p| if Path::new(&p).is_absolute() { p } else { Path::new(cwd).join(p).to_string_lossy().into_owned() }).collect()
}

/// Hook girdisi → Core isteği. Desteklenmeyen olaylar için `None`.
pub fn to_request(adapter: &str, input: &Value) -> Option<AdapterEventRequest> {
    let cwd = s(input, "cwd", "cwd").or_else(|| std::env::current_dir().ok().map(|p| p.to_string_lossy().into_owned()))?;
    let name = event_name(input);
    let (t, payload) = match name.as_str() {
        "UserPromptSubmit" | "userPromptSubmitted" => {
            let prompt = s(input, "prompt", "prompt").unwrap_or_default();
            (EventType::PromptSubmitted, json!({"promptHash": format!("sha256:{}", hex::encode(Sha256::digest(prompt.as_bytes())))}))
        }
        "PreToolUse" | "preToolUse" => {
            (EventType::ToolPre, json!({"tool": s(input, "tool_name", "toolName"), "writes": written_paths(input, &cwd)}))
        }
        "PostToolUse" | "postToolUse" => {
            (EventType::ToolPost, json!({"tool": s(input, "tool_name", "toolName"), "files": written_paths(input, &cwd)}))
        }
        "Stop" | "agentStop" | "stop" => (EventType::TurnCompleted, json!({})),
        "SessionStart" | "sessionStart" => (EventType::Other("coding-agent.session-started".into()), json!({})),
        _ => return None,
    };
    Some(AdapterEventRequest {
        adapter: adapter.to_owned(),
        external_session_id: s(input, "session_id", "sessionId"),
        cwd,
        event: EventEnvelope::new(
            t,
            EventSource { kind: "coding-agent-adapter".into(), id: adapter.to_owned(), version: Some(env!("CARGO_PKG_VERSION").into()) },
            payload,
        ),
        stop_hook_active: field(input, "stop_hook_active", "stopHookActive").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// Core kararı → hook stdout JSON'u.
pub fn to_output(event: &str, d: &Directive) -> Value {
    match (event, d) {
        ("PreToolUse" | "preToolUse", Directive::Deny { reason }) => json!({
            "hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason}
        }),
        (_, Directive::Continue { reason }) | (_, Directive::Deny { reason }) => json!({"decision": "block", "reason": reason}),
        (_, Directive::Allow { message: Some(m) }) => json!({"systemMessage": m}),
        (_, Directive::Allow { message: None }) => json!({}),
    }
}

pub const UNAVAILABLE_MESSAGE: &str =
    "QualityAgent core is unavailable: this change was NOT verified and will not be promoted. Run `qualityagent doctor`.";

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn claude_stop_maps_to_turn_completed_and_block() {
        let i = json!({"session_id": "abc", "cwd": "/r", "hook_event_name": "Stop", "stop_hook_active": true});
        let r = to_request(CLAUDE_CODE, &i).unwrap();
        assert_eq!(r.event.event_type, EventType::TurnCompleted);
        assert!(r.stop_hook_active, "döngü kontrolü Core'da; bayrak iletilir");
        assert_eq!(r.external_session_id.as_deref(), Some("abc"));
        let out = to_output("Stop", &Directive::Continue { reason: "fix".into() });
        assert_eq!(out, json!({"decision": "block", "reason": "fix"}));
    }

    #[test]
    fn camel_case_copilot_input_and_write_paths() {
        let i = json!({"sessionId": "s", "cwd": "/r", "hookEventName": "PreToolUse", "toolName": "create_file", "toolInput": {"filePath": "src/a.ts"}});
        let r = to_request(COPILOT_VSCODE, &i).unwrap();
        assert_eq!(r.event.event_type, EventType::ToolPre);
        assert_eq!(r.event.payload["writes"], json!(["/r/src/a.ts"]));
        let out = to_output("PreToolUse", &Directive::Deny { reason: "no".into() });
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    }

    #[test]
    fn read_tools_have_no_writes_and_unknown_events_are_ignored() {
        let i = json!({"cwd": "/r", "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_input": {"file_path": "/r/a"}});
        assert_eq!(to_request(CLAUDE_CODE, &i).unwrap().event.payload["files"], json!([]));
        assert!(to_request(CLAUDE_CODE, &json!({"cwd": "/r", "hook_event_name": "Notification"})).is_none());
        assert_eq!(to_output("Stop", &Directive::Allow { message: None }), json!({}));
    }
}
