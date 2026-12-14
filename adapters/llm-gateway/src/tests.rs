//! Gateway testleri: sahte upstream (axum) + sahte gate.

use super::*;
use axum::Json;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct FakeUpstream {
    /// Sıradaki cevaplar.
    replies: Mutex<Vec<Value>>,
    /// Upstream'e gelen istekler.
    seen: Mutex<Vec<Value>>,
}

async fn upstream_chat(State(u): State<Arc<FakeUpstream>>, Json(req): Json<Value>) -> Json<Value> {
    u.seen.lock().unwrap().push(req);
    let mut r = u.replies.lock().unwrap();
    let msg = if r.is_empty() { json!({"role": "assistant", "content": "done"}) } else { r.remove(0) };
    let finish = if msg["tool_calls"].is_array() { "tool_calls" } else { "stop" };
    Json(json!({
        "id": "c1", "object": "chat.completion", "created": 1, "model": "m",
        "choices": [{"index": 0, "message": msg, "finish_reason": finish}],
        "usage": {"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110},
    }))
}

async fn start_upstream(replies: Vec<Value>) -> (String, Arc<FakeUpstream>) {
    let u = Arc::new(FakeUpstream { replies: Mutex::new(replies), seen: Mutex::new(vec![]) });
    let app = Router::new()
        .route("/v1/chat/completions", post(upstream_chat))
        .route("/v1/models", axum::routing::get(|| async { Json(json!({"data": [{"id": "m"}]})) }))
        .with_state(u.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (format!("http://{addr}/v1"), u)
}

struct FakeGate {
    directives: Mutex<Vec<Directive>>,
    events: Mutex<Vec<EventType>>,
    turns: AtomicUsize,
    payloads: Mutex<Vec<Value>>,
}

#[async_trait]
impl GateClient for FakeGate {
    async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String> {
        self.events.lock().unwrap().push(req.event.event_type.clone());
        self.payloads.lock().unwrap().push(req.event.payload.clone());
        let directive = if req.event.event_type == EventType::TurnCompleted {
            self.turns.fetch_add(1, Ordering::SeqCst);
            let mut d = self.directives.lock().unwrap();
            if d.is_empty() { Directive::Allow { message: Some("PASSED".into()) } } else { d.remove(0) }
        } else {
            Directive::Allow { message: None }
        };
        Ok(EventResponse { session_id: None, directive, decision: None, task: None, state: None, context: None })
    }
}

fn gate(d: Vec<Directive>) -> Arc<FakeGate> {
    Arc::new(FakeGate { directives: Mutex::new(d), events: Mutex::new(vec![]), turns: AtomicUsize::new(0), payloads: Default::default() })
}

async fn start_gateway(upstream: String, g: Arc<FakeGate>) -> String {
    start_gateway_with(upstream, g, None).await
}

async fn start_gateway_with(upstream: String, g: Arc<FakeGate>, max_repair_tokens: Option<u64>) -> String {
    let mut cfg = GatewayConfig::new(upstream);
    cfg.max_repair_tokens = max_repair_tokens;
    cfg.default_cwd = Some("/repo".into());
    cfg.keep_alive = Duration::from_millis(50);
    let gw = Arc::new(Gateway::new(cfg, g));
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, router(gw)).await.unwrap() });
    format!("http://{addr}")
}

async fn post_json(url: String, body: Value) -> (u16, String) {
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
        let mut r = agent.post(&url).send_json(&body).unwrap();
        (r.status().as_u16(), r.body_mut().read_to_string().unwrap())
    })
    .await
    .unwrap()
}

fn tools() -> Value {
    json!([{"type": "function", "function": {"name": "write_file", "parameters": {}}}])
}

#[tokio::test]
async fn final_answer_is_held_feedback_injected_and_reinserted() {
    let (up, u) = start_upstream(vec![
        json!({"role": "assistant", "content": "I added eval()."}),
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "t1", "type": "function", "function": {"name": "write_file", "arguments": "{}"}}]}),
        json!({"role": "assistant", "content": "Fixed."}),
    ])
    .await;
    let g = gate(vec![Directive::Continue { reason: "Fix qa:no-eval at a.js:2".into() }]);
    let gw = start_gateway(up, g.clone()).await;

    let msgs = json!([{"role": "system", "content": "sys"}, {"role": "user", "content": "write code"}]);
    let (s, body) = post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": msgs, "tools": tools()})).await;
    assert_eq!(s, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    // İlk final tutuldu; feedback sonrası model tekrar tool çağırdı → istemciye tool çağrısı döner.
    assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["id"], "t1");
    {
        let seen = u.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        let m = seen[1]["messages"].as_array().unwrap();
        assert_eq!(m.len(), 4);
        assert_eq!(m[2]["content"], "I added eval().");
        assert_eq!(m[3]["role"], "user");
        assert!(m[3]["content"].as_str().unwrap().contains("qa:no-eval"));
        assert_eq!(seen[1]["stream"], false);
    }

    // İstemci kendi geçmişiyle devam eder (enjekte mesajlar yok) → gateway onları yeniden ekler.
    let msgs2 = json!([
        {"role": "system", "content": "sys"}, {"role": "user", "content": "write code"},
        {"role": "assistant", "content": null, "tool_calls": [{"id": "t1", "type": "function", "function": {"name": "write_file", "arguments": "{}"}}]},
        {"role": "tool", "tool_call_id": "t1", "content": "ok"}
    ]);
    let (_, body) = post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": msgs2, "tools": tools()})).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["choices"][0]["message"]["content"].as_str().unwrap().contains("[QualityAgent] PASSED"));
    let seen = u.seen.lock().unwrap();
    let m = seen[2]["messages"].as_array().unwrap();
    assert_eq!(m.len(), 6, "2 enjekte mesaj yeniden eklendi");
    assert_eq!(m[2]["content"], "I added eval().");
    assert_eq!(m[4]["tool_calls"][0]["id"], "t1");
    let ev = g.events.lock().unwrap();
    assert_eq!(ev.iter().filter(|e| **e == EventType::PromptSubmitted).count(), 1, "oturum bir kez açıldı");
    assert_eq!(g.turns.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn attempt_completion_profile_answers_with_tool_result() {
    let (up, u) = start_upstream(vec![
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "ac1", "type": "function", "function": {"name": "attempt_completion", "arguments": "{\"result\":\"done\"}"}}]}),
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "ac2", "type": "function", "function": {"name": "attempt_completion", "arguments": "{\"result\":\"fixed\"}"}}]}),
    ])
    .await;
    let g = gate(vec![Directive::Continue { reason: "fix it".into() }]);
    let gw = start_gateway(up, g.clone()).await;
    let t = json!([{"type": "function", "function": {"name": "attempt_completion", "parameters": {}}}]);
    let (_, body) =
        post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": [{"role": "user", "content": "x"}], "tools": t}))
            .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["id"], "ac2");
    let seen = u.seen.lock().unwrap();
    let m = seen[1]["messages"].as_array().unwrap();
    assert_eq!(m[2]["role"], "tool");
    assert_eq!(m[2]["tool_call_id"], "ac1");
}

#[tokio::test]
async fn streaming_client_gets_sse_with_done() {
    let (up, _) = start_upstream(vec![json!({"role": "assistant", "content": "hello"})]).await;
    let g = gate(vec![]);
    let gw = start_gateway(up, g).await;
    let (s, body) = post_json(
        format!("{gw}/v1/chat/completions"),
        json!({"model": "m", "stream": true, "messages": [{"role": "user", "content": "x"}], "tools": tools()}),
    )
    .await;
    assert_eq!(s, 200);
    assert!(body.contains("chat.completion.chunk"));
    assert!(body.contains("hello"));
    assert!(body.trim_end().ends_with("data: [DONE]"));
}

#[tokio::test]
async fn requests_without_tools_and_other_endpoints_pass_through() {
    let (up, _) = start_upstream(vec![json!({"role": "assistant", "content": "chat"})]).await;
    let g = gate(vec![]);
    let gw = start_gateway(up, g.clone()).await;
    let (_, body) =
        post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": [{"role": "user", "content": "x"}]})).await;
    assert!(body.contains("\"chat\""));
    assert!(g.events.lock().unwrap().is_empty(), "tool'suz istekte gate yok");
    let models =
        tokio::task::spawn_blocking(move || ureq::get(&format!("{gw}/v1/models")).call().unwrap().body_mut().read_to_string().unwrap())
            .await
            .unwrap();
    assert!(models.contains("\"m\""));
}

#[test]
fn sse_chunk_conversion() {
    let body = json!({"id": "x", "created": 1, "model": "m", "choices": [{"index": 0, "finish_reason": "tool_calls",
        "message": {"role": "assistant", "content": null, "tool_calls": [{"id": "a", "type": "function", "function": {"name": "f", "arguments": "{}"}}]}}]});
    let c = to_sse_chunks(&body);
    assert_eq!(c.len(), 3);
    assert!(c[0].contains("\"index\":0") && c[0].contains("\"tool_calls\""));
    assert!(c[1].contains("\"finish_reason\":\"tool_calls\""));
}

/// Aynı sistem + kullanıcı mesajıyla başlayan ikinci bir konuşma aynı kimliğe düşer; yeni istem
/// yine de `PromptSubmitted` göndermeli (snapshot tool'lardan önce) ve eski enjeksiyonlar
/// yeni konuşmaya eklenmemeli.
#[tokio::test]
async fn new_prompt_with_same_prefix_reopens_session_and_drops_stale_injections() {
    let (up, u) = start_upstream(vec![
        json!({"role": "assistant", "content": "v1"}),
        json!({"role": "assistant", "content": "v1 fixed"}),
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "t9", "type": "function", "function": {"name": "write_file", "arguments": "{}"}}]}),
        json!({"role": "assistant", "content": "second done"}),
    ])
    .await;
    let g = gate(vec![Directive::Continue { reason: "fix".into() }]);
    let gw = start_gateway(up, g.clone()).await;
    let start = json!([{"role": "system", "content": "sys"}, {"role": "user", "content": "write code"}]);
    post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": start.clone(), "tools": tools()})).await;
    // İkinci, bağımsız konuşma: aynı başlangıç.
    post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": start, "tools": tools()})).await;
    let mut next = vec![json!({"role": "system", "content": "sys"}), json!({"role": "user", "content": "write code"})];
    next.push(json!({"role": "assistant", "content": null, "tool_calls": [{"id": "t9", "type": "function", "function": {"name": "write_file", "arguments": "{}"}}]}));
    next.push(json!({"role": "tool", "tool_call_id": "t9", "content": "ok"}));
    post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": next, "tools": tools()})).await;
    let ev = g.events.lock().unwrap();
    assert_eq!(ev.iter().filter(|e| **e == EventType::PromptSubmitted).count(), 2, "ikinci konuşma da istemde bildirildi");
    let seen = u.seen.lock().unwrap();
    let last = seen.last().unwrap()["messages"].as_array().unwrap();
    assert_eq!(last.len(), 4, "eski konuşmanın enjeksiyonları eklenmedi");
}

/// Cline CLI 3.x: tamamlanma aracı `submit_and_exit`; ara metin cevapları final sayılmaz.
#[tokio::test]
async fn cline_cli_submit_and_exit_is_the_final_signal() {
    let (up, u) = start_upstream(vec![
        json!({"role": "assistant", "content": "thinking out loud"}),
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "s1", "type": "function", "function": {"name": "submit_and_exit", "arguments": "{\"summary\":\"done done\"}"}}]}),
        json!({"role": "assistant", "content": null, "tool_calls": [{"id": "s2", "type": "function", "function": {"name": "submit_and_exit", "arguments": "{\"summary\":\"fixed it\"}"}}]}),
    ])
    .await;
    let g = gate(vec![Directive::Continue { reason: "fix qa:no-eval".into() }]);
    let gw = start_gateway(up, g.clone()).await;
    let t = json!([{"type": "function", "function": {"name": "editor", "parameters": {}}}, {"type": "function", "function": {"name": "submit_and_exit", "parameters": {}}}]);
    let (_, body) = post_json(
        format!("{gw}/v1/chat/completions"),
        json!({"model": "m", "messages": [{"role": "user", "content": "x"}], "tools": t.clone()}),
    )
    .await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["choices"][0]["message"]["content"], "thinking out loud", "text without the completion tool is not final");
    assert_eq!(g.turns.load(Ordering::SeqCst), 0);
    let msgs = json!([{"role": "user", "content": "x"}, {"role": "assistant", "content": "thinking out loud"}, {"role": "user", "content": "[SYSTEM] call submit_and_exit"}]);
    let (_, body) = post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": msgs, "tools": t})).await;
    let v: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(v["choices"][0]["message"]["tool_calls"][0]["id"], "s2");
    assert_eq!(g.turns.load(Ordering::SeqCst), 2);
    let seen = u.seen.lock().unwrap();
    let m = seen[2]["messages"].as_array().unwrap();
    assert_eq!(m[m.len() - 1]["role"], "tool");
    assert_eq!(m[m.len() - 1]["tool_call_id"], "s1");
}

#[tokio::test]
async fn turn_usage_is_reported_and_repair_budget_stops_the_loop() {
    // Her upstream cevabı 100 + 10 token. Gate iki kez FAIL döner.
    let (up, u) = start_upstream(vec![
        json!({"role": "assistant", "content": "v1"}),
        json!({"role": "assistant", "content": "v2"}),
        json!({"role": "assistant", "content": "v3"}),
    ])
    .await;
    let g = gate(vec![Directive::Continue { reason: "fix 1".into() }, Directive::Continue { reason: "fix 2".into() }]);
    let gw = start_gateway_with(up, g.clone(), Some(100)).await;
    let msgs = json!([{"role": "user", "content": "write code"}]);
    let (s, body) = post_json(format!("{gw}/v1/chat/completions"), json!({"model": "m", "messages": msgs, "tools": tools()})).await;
    assert_eq!(s, 200);
    let v: Value = serde_json::from_str(&body).unwrap();
    assert!(v["choices"][0]["message"]["content"].as_str().unwrap().contains("repair token budget"), "{v}");
    assert_eq!(u.seen.lock().unwrap().len(), 2, "no third upstream call after the budget is exhausted");
    let p = g.payloads.lock().unwrap();
    let turns: Vec<&Value> = p.iter().filter(|x| x["usage"].is_object()).collect();
    assert_eq!(turns.len(), 2);
    assert_eq!((turns[0]["usage"]["promptTokens"].as_u64(), turns[0]["usage"]["repairPromptTokens"].as_u64()), (Some(100), Some(0)));
    assert_eq!((turns[1]["usage"]["calls"].as_u64(), turns[1]["usage"]["repairCompletionTokens"].as_u64()), (Some(1), Some(10)));
    assert_eq!(turns[1]["usage"]["model"], "m");
}
