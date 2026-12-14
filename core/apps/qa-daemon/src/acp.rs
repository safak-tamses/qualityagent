//! `qualityagent acp -- <agent> [args]`: Agent Client Protocol (ACP) proxy'si.
//!
//! Editör (Zed, JetBrains, Neovim…) proxy'yi bir ACP agent'ı gibi başlatır; proxy gerçek agent'ı
//! alt süreç olarak çalıştırır ve satır başına JSON-RPC mesajlarını iki yöne aktarır. Araya girdiği
//! noktalar:
//!
//! - `session/new`, `session/load`: ACP oturumu ile çalışma dizini eşlenir.
//! - `session/prompt`: QualityAgent oturumu açılır (`PromptSubmitted`).
//! - `fs/write_text_file` (agent → editör): yazılan dosya gate'e bildirilir (`ToolPost`).
//! - `session/prompt` yanıtı `end_turn` ise gate çalışır (`TurnCompleted`). FAIL olursa yanıt
//!   editöre iletilmez: bulgular editöre `agent_message_chunk` olarak gösterilir ve agent'a aynı
//!   oturumda yeni bir `session/prompt` olarak gönderilir. Gate geçince (ya da döngü sınırı
//!   aşılınca) özgün yanıt editöre döner.
//!
//! Agent açık çalışma alanına yazdığı için oturum Assisted moddadır (snapshot-revert).

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use qa_domain::{EventEnvelope, EventSource, EventType};
use qa_ipc::{AdapterEventRequest, Directive, EventResponse};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::Path;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;

pub const ADAPTER: &str = "acp";

/// Gate'e olay gönderen taraf (daemon ya da testte süreç içi orchestrator).
#[async_trait]
pub trait Gate: Send + Sync {
    async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String>;
}

/// Çalışan daemon'a HTTP ile bağlanır.
pub struct DaemonGate {
    pub home: std::path::PathBuf,
}

#[async_trait]
impl Gate for DaemonGate {
    async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String> {
        let home = self.home.clone();
        tokio::task::spawn_blocking(move || {
            let c = crate::client::Client::connect(&home).map_err(|e| e.to_string())?;
            c.post::<_, EventResponse>("/adapter-events", &req).map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn request(t: EventType, session: &str, cwd: &str, payload: Value, repeated: bool) -> AdapterEventRequest {
    AdapterEventRequest {
        adapter: ADAPTER.into(),
        external_session_id: Some(session.to_owned()),
        cwd: cwd.to_owned(),
        event: EventEnvelope::new(
            t,
            EventSource { kind: "coding-agent-adapter".into(), id: ADAPTER.into(), version: Some(env!("CARGO_PKG_VERSION").into()) },
            payload,
        ),
        stop_hook_active: repeated,
    }
}

fn chunk(session: &str, text: &str) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session,
        "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})
}

fn is_response(m: &Value) -> bool {
    m.get("method").is_none() && m.get("id").is_some() && (m.get("result").is_some() || m.get("error").is_some())
}

/// Editörün beklediği `session/prompt` isteği.
struct Turn {
    client_id: Value,
    session: String,
    rounds: u32,
}

#[derive(Default)]
struct State {
    /// `session/new` istek kimliği → cwd.
    pending_new: HashMap<String, String>,
    /// ACP oturumu → cwd.
    cwd: HashMap<String, String>,
    /// Agent'a giden prompt isteği kimliği → tur.
    turns: HashMap<String, Turn>,
    next: u64,
}

fn key(id: &Value) -> String {
    id.to_string()
}

async fn write_line<W: AsyncWrite + Unpin>(w: &mut W, m: &Value) -> std::io::Result<()> {
    let mut s = m.to_string();
    s.push('\n');
    w.write_all(s.as_bytes()).await?;
    w.flush().await
}

/// Proxy döngüsü. `client_in`/`client_out` editör tarafı, `agent_in`/`agent_out` agent süreci.
pub async fn proxy<CI, CO, AI, AO>(client_in: CI, mut client_out: CO, mut agent_in: AI, agent_out: AO, gate: &dyn Gate) -> Result<()>
where
    CI: AsyncBufRead + Unpin + Send + 'static,
    CO: AsyncWrite + Unpin,
    AI: AsyncWrite + Unpin + Send + 'static,
    AO: AsyncBufRead + Unpin,
{
    // Editör → proxy olayları ve agent'a yazılacak satırlar tek kanalda sıralanır.
    enum In {
        Client(Value),
        ClientRaw(String),
        ClientClosed,
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<In>();
    tokio::spawn(async move {
        let mut lines = client_in.lines();
        while let Ok(Some(l)) = lines.next_line().await {
            let msg = match serde_json::from_str::<Value>(&l) {
                Ok(v) => In::Client(v),
                Err(_) => In::ClientRaw(l),
            };
            if tx.send(msg).is_err() {
                return;
            }
        }
        let _ = tx.send(In::ClientClosed);
    });
    let (to_agent, mut agent_rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        while let Some(mut l) = agent_rx.recv().await {
            l.push('\n');
            if agent_in.write_all(l.as_bytes()).await.is_err() || agent_in.flush().await.is_err() {
                break;
            }
        }
    });

    let mut st = State::default();
    let mut agent_lines = agent_out.lines();
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Some(In::Client(m)) => {
                    let method = m.get("method").and_then(Value::as_str).unwrap_or("");
                    let params = &m["params"];
                    match method {
                        "session/new" => if let (Some(id), Some(cwd)) = (m.get("id"), params["cwd"].as_str()) {
                            st.pending_new.insert(key(id), cwd.to_owned());
                        },
                        "session/load" => if let (Some(s), Some(cwd)) = (params["sessionId"].as_str(), params["cwd"].as_str()) {
                            st.cwd.insert(s.to_owned(), cwd.to_owned());
                        },
                        "session/prompt" => if let (Some(id), Some(s)) = (m.get("id"), params["sessionId"].as_str()) {
                            st.turns.insert(key(id), Turn { client_id: id.clone(), session: s.to_owned(), rounds: 0 });
                            if let Some(cwd) = st.cwd.get(s) {
                                let prompt = params["prompt"].to_string();
                                let hash = format!("sha256:{}", hex::encode(Sha256::digest(prompt.as_bytes())));
                                let _ = gate.event(request(EventType::PromptSubmitted, s, cwd, json!({"promptHash": hash}), false)).await;
                            }
                        },
                        _ => {}
                    }
                    let _ = to_agent.send(m.to_string());
                }
                Some(In::ClientRaw(l)) => { let _ = to_agent.send(l); }
                Some(In::ClientClosed) | None => break,
            },
            l = agent_lines.next_line() => {
                let Ok(Some(l)) = l else { break };
                let Ok(m) = serde_json::from_str::<Value>(&l) else {
                    client_out.write_all(format!("{l}\n").as_bytes()).await?;
                    client_out.flush().await?;
                    continue;
                };
                if m.get("method").and_then(Value::as_str) == Some("fs/write_text_file")
                    && let Some(s) = m["params"]["sessionId"].as_str()
                    && let (Some(cwd), Some(path)) = (st.cwd.get(s), m["params"]["path"].as_str())
                {
                    let _ = gate.event(request(EventType::ToolPost, s, cwd, json!({"tool": "fs/write_text_file", "files": [path]}), false)).await;
                }
                if is_response(&m) {
                    let k = key(&m["id"]);
                    if let Some(cwd) = st.pending_new.remove(&k)
                        && let Some(s) = m["result"]["sessionId"].as_str()
                    {
                        st.cwd.insert(s.to_owned(), cwd);
                    }
                    if let Some(turn) = st.turns.remove(&k) {
                        let mut out = m.clone();
                        out["id"] = turn.client_id.clone();
                        let ended = m["result"]["stopReason"].as_str() == Some("end_turn");
                        let cwd = st.cwd.get(&turn.session).cloned();
                        if let (true, Some(cwd)) = (ended, cwd) {
                            let r = gate.event(request(EventType::TurnCompleted, &turn.session, &cwd, json!({}), turn.rounds > 0)).await;
                            match r {
                                Ok(EventResponse { directive: Directive::Continue { reason }, .. }) => {
                                    write_line(&mut client_out, &chunk(&turn.session, &format!("\n\n[QualityAgent] {reason}\n\n"))).await?;
                                    st.next += 1;
                                    let id = Value::String(format!("qualityagent-{}", st.next));
                                    let p = json!({"jsonrpc": "2.0", "id": id, "method": "session/prompt",
                                        "params": {"sessionId": turn.session, "prompt": [{"type": "text", "text": reason}]}});
                                    st.turns.insert(key(&id), Turn { rounds: turn.rounds + 1, ..turn });
                                    let _ = to_agent.send(p.to_string());
                                    continue;
                                }
                                Ok(EventResponse { directive: Directive::Allow { message: Some(t) } | Directive::Deny { reason: t }, .. }) => {
                                    write_line(&mut client_out, &chunk(&turn.session, &format!("\n\n[QualityAgent] {t}\n"))).await?;
                                }
                                Ok(_) => {}
                                Err(e) => {
                                    tracing::warn!("acp: gate unavailable: {e}");
                                    write_line(&mut client_out, &chunk(&turn.session, &format!("\n\n[QualityAgent] {}\n", qa_ipc_unavailable()))).await?;
                                }
                            }
                        }
                        write_line(&mut client_out, &out).await?;
                        continue;
                    }
                }
                write_line(&mut client_out, &m).await?;
            }
        }
    }
    drop(to_agent);
    let _ = writer.await;
    Ok(())
}

fn qa_ipc_unavailable() -> &'static str {
    "QualityAgent core is unavailable: this change was NOT verified and will not be promoted. Run `qualityagent doctor`."
}

/// Komut satırı girişi: agent'ı başlatır ve stdio'yu proxy'ler.
pub async fn run(home: &Path, agent: &[String]) -> Result<()> {
    let Some((prog, args)) = agent.split_first() else { bail!("usage: qualityagent acp -- <agent command> [args]") };
    let mut child = tokio::process::Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("cannot start {prog}"))?;
    let (Some(ai), Some(ao)) = (child.stdin.take(), child.stdout.take()) else { bail!("agent stdio unavailable") };
    let gate = DaemonGate { home: home.to_owned() };
    let r = proxy(tokio::io::BufReader::new(tokio::io::stdin()), tokio::io::stdout(), ai, tokio::io::BufReader::new(ao), &gate).await;
    let _ = child.kill().await;
    r
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_orchestrator::Orchestrator;
    use std::sync::Arc;

    struct InProcess(Orchestrator);

    #[async_trait]
    impl Gate for InProcess {
        async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String> {
            self.0.handle_event(req).await.map_err(|e| e.to_string())
        }
    }

    /// Sahte ACP agent'ı: ilk turda `eval` içeren dosya yazar, düzeltme isteğinde onarır.
    const AGENT: &str = r#"
import json, sys, os
def send(m): sys.stdout.write(json.dumps(m) + "\n"); sys.stdout.flush()
cwd = None
for line in sys.stdin:
    m = json.loads(line)
    meth, p = m.get("method"), m.get("params", {})
    if meth == "initialize":
        send({"jsonrpc": "2.0", "id": m["id"], "result": {"protocolVersion": 1, "agentCapabilities": {}}})
    elif meth == "session/new":
        cwd = p["cwd"]; send({"jsonrpc": "2.0", "id": m["id"], "result": {"sessionId": "s1"}})
    elif meth == "session/prompt":
        text = p["prompt"][0]["text"]
        body = "return Number(x);" if "eval" in text and "qa:" in text else "return eval(x);"
        open(os.path.join(cwd, "feature.js"), "w", newline="\n").write("export function f(x) {\n  " + body + "\n}\n")
        send({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1", "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "done"}}}})
        send({"jsonrpc": "2.0", "id": m["id"], "result": {"stopReason": "end_turn"}})
"#;

    #[tokio::test]
    async fn failing_turn_is_sent_back_to_the_agent_and_the_editor_sees_one_answer() {
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let g = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(repo.path())
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(a)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.path().join("a.js"), "export const a = 1;\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", "init"]);
        std::fs::write(home.path().join("agent.py"), AGENT).unwrap();
        let mut reg = qa_provider::ProviderRegistry::new();
        reg.register(Arc::new(qa_provider::pattern::PatternProvider::demo()));
        let orch = Orchestrator::new(Arc::new(qa_audit::Store::in_memory().unwrap()), reg, home.path().to_owned());

        let mut child = tokio::process::Command::new("python3")
            .arg(home.path().join("agent.py"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (ai, ao) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let cwd = repo.path().canonicalize().unwrap().to_string_lossy().into_owned();
        let input = [
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}}),
            json!({"jsonrpc": "2.0", "id": 1, "method": "session/new", "params": {"cwd": cwd, "mcpServers": []}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": [{"type": "text", "text": "add f"}]}}),
        ];
        // Editör: istekleri sırayla gönderir, her birinin yanıtını bekler.
        let (client_w, proxy_r) = tokio::io::duplex(1 << 16);
        let (proxy_w, client_r) = tokio::io::duplex(1 << 16);
        let gate = InProcess(orch);
        let editor = async move {
            let mut w = client_w;
            let mut lines = tokio::io::BufReader::new(client_r).lines();
            let mut seen = vec![];
            for m in input {
                write_line(&mut w, &m).await.unwrap();
                loop {
                    let v: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
                    let done = v.get("id") == m.get("id");
                    seen.push(v);
                    if done {
                        break;
                    }
                }
            }
            drop(w);
            seen
        };
        let (seen, r) = tokio::join!(editor, proxy(tokio::io::BufReader::new(proxy_r), proxy_w, ai, tokio::io::BufReader::new(ao), &gate));
        r.unwrap();

        let answers: Vec<&Value> = seen.iter().filter(|v| v.get("id") == Some(&json!(2))).collect();
        assert_eq!(answers.len(), 1, "editör tek bir prompt yanıtı görür");
        assert_eq!(answers[0]["result"]["stopReason"], "end_turn");
        assert!(seen.iter().all(|v| !v["id"].as_str().is_some_and(|s| s.starts_with("qualityagent-"))), "proxy istekleri editöre sızmaz");
        let texts: String = seen.iter().filter_map(|v| v["params"]["update"]["content"]["text"].as_str()).collect();
        assert!(texts.contains("qa:no-eval"), "{texts}");
        assert!(texts.contains("PASSED"), "{texts}");
        assert_eq!(std::fs::read_to_string(repo.path().join("feature.js")).unwrap(), "export function f(x) {\n  return Number(x);\n}\n");
    }
}
