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
pub const CURSOR: &str = "cursor";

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
    // Cursor girdide `cwd` yerine `workspace_roots` verir.
    let root = field(input, "workspace_roots", "workspaceRoots").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str);
    let cwd = s(input, "cwd", "cwd")
        .filter(|c| !c.is_empty())
        .or_else(|| root.map(str::to_owned))
        .or_else(|| std::env::current_dir().ok().map(|p| p.to_string_lossy().into_owned()))?;
    let name = event_name(input);
    let (t, payload) = match name.as_str() {
        "UserPromptSubmit" | "userPromptSubmitted" | "beforeSubmitPrompt" => {
            let prompt = s(input, "prompt", "prompt").unwrap_or_default();
            (EventType::PromptSubmitted, json!({"promptHash": format!("sha256:{}", hex::encode(Sha256::digest(prompt.as_bytes())))}))
        }
        "PreToolUse" | "preToolUse" => {
            (EventType::ToolPre, json!({"tool": s(input, "tool_name", "toolName"), "writes": written_paths(input, &cwd)}))
        }
        "PostToolUse" | "postToolUse" => {
            (EventType::ToolPost, json!({"tool": s(input, "tool_name", "toolName"), "files": written_paths(input, &cwd)}))
        }
        // Cursor: düzenlenen dosyanın yolu girdide; araç adı yok.
        "afterFileEdit" => {
            let f = s(input, "file_path", "filePath")
                .map(|p| if Path::new(&p).is_absolute() { p } else { Path::new(&cwd).join(p).to_string_lossy().into_owned() });
            (EventType::ToolPost, json!({"tool": "edit", "files": f.into_iter().collect::<Vec<_>>()}))
        }
        "Stop" | "agentStop" | "stop" => (EventType::TurnCompleted, json!({})),
        "SessionStart" | "sessionStart" => (EventType::Other("coding-agent.session-started".into()), json!({})),
        _ => return None,
    };
    Some(AdapterEventRequest {
        adapter: adapter.to_owned(),
        external_session_id: s(input, "session_id", "sessionId").or_else(|| s(input, "conversation_id", "conversationId")),
        cwd,
        event: EventEnvelope::new(
            t,
            EventSource { kind: "coding-agent-adapter".into(), id: adapter.to_owned(), version: Some(env!("CARGO_PKG_VERSION").into()) },
            payload,
        ),
        stop_hook_active: field(input, "stop_hook_active", "stopHookActive").and_then(Value::as_bool).unwrap_or(false)
            || field(input, "loop_count", "loopCount").and_then(Value::as_u64).is_some_and(|n| n > 0),
    })
}

/// Core kararı → hook stdout JSON'u.
/// Adapter'a göre çıktı. Cursor'ın `stop` hook'u engelleyemez; `followup_message` sohbete yeni bir
/// kullanıcı mesajı olarak gönderilir ve agent düzeltme turuna girer.
pub fn to_output_for(adapter: &str, event: &str, d: &Directive) -> Value {
    if adapter != CURSOR {
        return to_output(event, d);
    }
    match (event, d) {
        ("beforeSubmitPrompt", _) => json!({"continue": true}),
        ("stop", Directive::Continue { reason } | Directive::Deny { reason }) => json!({"followup_message": reason}),
        _ => json!({}),
    }
}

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

/// Prompt öncesi bağlam: Claude Code ve VS Code `UserPromptSubmit` hook'u `additionalContext`
/// alanını agent'ın bağlamına ekler. Diğer olay ve agent'larda çıktı değişmez.
pub fn with_context(event: &str, mut out: Value, ctx: Option<&str>) -> Value {
    if let (Some(c), "UserPromptSubmit") = (ctx, event)
        && let Some(o) = out.as_object_mut()
    {
        o.insert("hookSpecificOutput".into(), json!({"hookEventName": "UserPromptSubmit", "additionalContext": c}));
    }
    out
}

pub const UNAVAILABLE_MESSAGE: &str =
    "QualityAgent core is unavailable: this change was NOT verified and will not be promoted. Run `qualityagent doctor`.";

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn prompt_context_is_added_only_to_user_prompt_submit() {
        let out = with_context("UserPromptSubmit", to_output("UserPromptSubmit", &Directive::Allow { message: None }), Some("rules"));
        assert_eq!(out, json!({"hookSpecificOutput": {"hookEventName": "UserPromptSubmit", "additionalContext": "rules"}}));
        assert_eq!(with_context("Stop", json!({}), Some("rules")), json!({}));
        assert_eq!(with_context("UserPromptSubmit", json!({}), None), json!({}));
    }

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
        assert_eq!(r.event.payload["writes"], json!([Path::new("/r").join("src/a.ts").to_string_lossy()]));
        let out = to_output("PreToolUse", &Directive::Deny { reason: "no".into() });
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
    }

    #[test]
    fn cursor_events_map_and_stop_becomes_a_followup_message() {
        let base = json!({"conversation_id": "c1", "generation_id": "g1", "workspace_roots": ["/r"]});
        let with = |extra: Value| {
            let mut v = base.clone();
            v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            v
        };
        let r = to_request(CURSOR, &with(json!({"hook_event_name": "afterFileEdit", "file_path": "src/a.ts", "edits": []}))).unwrap();
        assert_eq!(r.event.event_type, EventType::ToolPost);
        assert_eq!(r.cwd, "/r");
        assert_eq!(r.external_session_id.as_deref(), Some("c1"));
        assert_eq!(r.event.payload["files"], json!([Path::new("/r").join("src/a.ts").to_string_lossy()]));
        let r = to_request(CURSOR, &with(json!({"hook_event_name": "stop", "status": "completed", "loop_count": 1}))).unwrap();
        assert_eq!(r.event.event_type, EventType::TurnCompleted);
        assert!(r.stop_hook_active);
        let r = to_request(CURSOR, &with(json!({"hook_event_name": "beforeSubmitPrompt", "prompt": "hi"}))).unwrap();
        assert_eq!(r.event.event_type, EventType::PromptSubmitted);
        assert_eq!(to_output_for(CURSOR, "stop", &Directive::Continue { reason: "fix x".into() }), json!({"followup_message": "fix x"}));
        assert_eq!(to_output_for(CURSOR, "stop", &Directive::Allow { message: Some("ok".into()) }), json!({}));
        assert_eq!(to_output_for(CURSOR, "beforeSubmitPrompt", &Directive::Allow { message: None }), json!({"continue": true}));
        assert_eq!(
            to_output_for(CLAUDE_CODE, "Stop", &Directive::Continue { reason: "r".into() }),
            json!({"decision": "block", "reason": "r"})
        );
    }

    #[test]
    fn read_tools_have_no_writes_and_unknown_events_are_ignored() {
        let i = json!({"cwd": "/r", "hook_event_name": "PostToolUse", "tool_name": "Read", "tool_input": {"file_path": "/r/a"}});
        assert_eq!(to_request(CLAUDE_CODE, &i).unwrap().event.payload["files"], json!([]));
        assert!(to_request(CLAUDE_CODE, &json!({"cwd": "/r", "hook_event_name": "Notification"})).is_none());
        assert_eq!(to_output("Stop", &Directive::Allow { message: None }), json!({}));
    }
}
