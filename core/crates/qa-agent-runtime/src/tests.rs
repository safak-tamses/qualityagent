use super::*;
use qa_audit::Store;
use qa_provider::{ProviderRegistry, pattern::PatternProvider};
use std::sync::{Arc, Mutex};

struct Scripted {
    replies: Mutex<Vec<Value>>,
    seen: Mutex<Vec<Vec<Value>>>,
}

#[async_trait]
impl LlmClient for Scripted {
    async fn chat(&self, messages: &[Value], _tools: &Value) -> Result<Value, String> {
        self.seen.lock().unwrap().push(messages.to_vec());
        let mut r = self.replies.lock().unwrap();
        if r.is_empty() {
            Ok(json!({"role": "assistant", "content": null, "tool_calls": [call("x", "list_dir", json!({}))]}))
        } else {
            Ok(r.remove(0))
        }
    }
}

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"id": id, "type": "function", "function": {"name": name, "arguments": args.to_string()}})
}

fn tool_msg(c: Value) -> Value {
    json!({"role": "assistant", "content": null, "tool_calls": [c]})
}

fn setup() -> (tempfile::TempDir, tempfile::TempDir, Orchestrator) {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let g = |args: &[&str]| {
        assert!(
            std::process::Command::new("git")
                .arg("-C")
                .arg(repo.path())
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    g(&["init", "-q", "-b", "main"]);
    std::fs::write(repo.path().join("a.js"), "export const a = 1;\n").unwrap();
    g(&["add", "-A"]);
    g(&["commit", "-q", "-m", "init"]);
    let mut reg = ProviderRegistry::new();
    reg.register(Arc::new(PatternProvider::demo()));
    let orch = Orchestrator::new(Arc::new(Store::in_memory().unwrap()), reg, home.path().to_owned());
    (home, repo, orch)
}

#[tokio::test]
async fn managed_runtime_repairs_in_same_conversation_and_promotes() {
    let (_h, repo, orch) = setup();
    let llm = Scripted {
        replies: Mutex::new(vec![
            tool_msg(call("1", "write_file", json!({"path": "src/f.js", "content": "export const f = (x) => eval(x);\n"}))),
            json!({"role": "assistant", "content": "Implemented f."}),
            tool_msg(call("2", "edit_file", json!({"path": "src/f.js", "old_string": "eval(x)", "new_string": "Number(x)"}))),
            json!({"role": "assistant", "content": "Fixed."}),
        ]),
        seen: Mutex::new(vec![]),
    };
    let req = RunRequest { path: repo.path().to_string_lossy().into(), prompt: "add f".into(), max_steps: None };
    let s = start(&orch, &req).unwrap();
    assert_eq!(s.enforcement, qa_domain::EnforcementMode::Strict, "managed runtime + worktree → Strict");
    assert!(!repo.path().join("src/f.js").exists());
    let r = drive(&orch, &llm, s, &req).await.unwrap();
    assert_eq!(r.state, SessionState::Promoted);
    assert_eq!((r.llm_calls, r.gate_rounds), (4, 2));
    assert_eq!(std::fs::read_to_string(repo.path().join("src/f.js")).unwrap(), "export const f = (x) => Number(x);\n");
    // Feedback aynı konuşmada: 3. çağrıda kullanıcı mesajı olarak gate raporu var.
    let seen = llm.seen.lock().unwrap();
    let last_user = seen[2].iter().rev().find(|m| m["role"] == "user").unwrap();
    assert!(last_user["content"].as_str().unwrap().contains("qa:no-eval"));
    assert!(r.final_message.contains("PASSED"));
}

#[tokio::test]
async fn step_limit_cancels_and_never_promotes() {
    let (_h, repo, orch) = setup();
    let llm = Scripted {
        replies: Mutex::new(vec![tool_msg(call("1", "write_file", json!({"path": "z.js", "content": "x\n"})))]),
        seen: Mutex::new(vec![]),
    };
    let req = RunRequest { path: repo.path().to_string_lossy().into(), prompt: "loop".into(), max_steps: Some(3) };
    let s = start(&orch, &req).unwrap();
    let id = s.id.clone();
    assert!(matches!(drive(&orch, &llm, s, &req).await, Err(RuntimeError::StepLimit(3))));
    assert_eq!(orch.view(&id).unwrap().session.state, SessionState::Cancelled);
    assert!(!repo.path().join("z.js").exists());
}
