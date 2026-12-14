//! OpenAI-compatible LLM Gateway (MVP §9.3.1).
//!
//! Şirketin OpenAI-compatible yerel LLM'ini kullanan herhangi bir istemci
//! (Continue, Cline/Roo, Aider, kendi araçları...) `baseURL`'i bu gateway'e
//! çevirerek QualityAgent döngüsüne girer; istemciye özel entegrasyon gerekmez.
//!
//! Akış:
//! 1. Konuşmanın ilk isteği ve her yeni kullanıcı istemi → `PromptSubmitted` (oturum + snapshot).
//! 2. Upstream cevabı tool çağrısı içeriyorsa istemciye aynen döner (agent çalışıyor).
//! 3. Cevap **final** ise (profil: tool çağrısı yok / `attempt_completion`)
//!    istemciye gönderilmez; `TurnCompleted` ile gate çalıştırılır.
//!    - `Continue` → feedback aynı konuşmaya enjekte edilir, upstream yeniden çağrılır.
//!    - `Allow` → final cevap (QualityAgent notuyla) istemciye döner.
//! 4. Enjekte edilen mesajlar istemcinin geçmişinde yoktur; sonraki isteklerde
//!    aynı konumlarına yeniden eklenir, böylece model bağlamı tutarlı kalır.
//!
//! Streaming isteyen istemcilere upstream non-stream çağrılır; bekleme
//! sırasında SSE keep-alive yorumları gönderilir, sonuç SSE chunk'larına çevrilir.

use async_trait::async_trait;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use qa_domain::{EventEnvelope, EventSource, EventType};
use qa_ipc::{AdapterEventRequest, Directive, EventResponse};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const ADAPTER: &str = "llm-gateway";
pub const HEADER_CWD: &str = "x-qualityagent-cwd";
pub const HEADER_CONVERSATION: &str = "x-qualityagent-conversation";
/// İstemcinin "iş bitti" sinyali olarak kullandığı araçlar: Cline / Roo (VS Code) `attempt_completion`,
/// Cline CLI 3.x `submit_and_exit` (Phase 0, gerçek istemci).
const COMPLETION_TOOLS: &[&str] = &["attempt_completion", "submit_and_exit"];

fn is_completion_tool(name: &Value) -> bool {
    name.as_str().is_some_and(|n| COMPLETION_TOOLS.contains(&n))
}

/// Gateway'in Core ile konuştuğu arayüz (daemon içinde orchestrator, testte sahte).
#[async_trait]
pub trait GateClient: Send + Sync {
    async fn event(&self, req: AdapterEventRequest) -> Result<EventResponse, String>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FinalSignal {
    /// İstekte `attempt_completion` aracı varsa o, yoksa "tool çağrısı yok".
    Auto,
    NoToolCalls,
    AttemptCompletion,
}

impl std::str::FromStr for FinalSignal {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "auto" => Ok(Self::Auto),
            "no-tool-calls" => Ok(Self::NoToolCalls),
            "attempt-completion" => Ok(Self::AttemptCompletion),
            o => Err(format!("unknown final signal profile {o}")),
        }
    }
}

#[derive(Clone, Debug)]
pub struct GatewayConfig {
    /// OpenAI-compatible taban adres, `/v1` dahil: `https://llm.sirket.local/v1`.
    pub upstream: String,
    /// Upstream anahtarının okunacağı ortam değişkeni; yoksa istemcinin Authorization başlığı iletilir.
    pub upstream_key_env: Option<String>,
    pub final_signal: FinalSignal,
    /// İstemci `x-qualityagent-cwd` göndermezse kullanılacak workspace.
    pub default_cwd: Option<String>,
    /// Tek bir istemci isteği içinde en fazla kaç kez upstream yeniden çağrılır (güvenlik sınırı).
    pub max_rounds: u32,
    pub upstream_timeout: Duration,
    pub keep_alive: Duration,
    /// Bir turda onarım çağrılarının (geri bildirimden sonra) token bütçesi; `None` sınırsız.
    pub max_repair_tokens: Option<u64>,
}

/// Bir konuşmada son `TurnCompleted`'dan beri upstream token kullanımı (OpenAI `usage`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    /// QualityAgent geri bildirimi bağlamdayken yapılan çağrılar (onarım maliyeti).
    pub repair_prompt_tokens: u64,
    pub repair_completion_tokens: u64,
    pub model: Option<String>,
}

impl Usage {
    fn add(&mut self, body: &Value, repair: bool) {
        let p = body["usage"]["prompt_tokens"].as_u64().unwrap_or(0);
        let c = body["usage"]["completion_tokens"].as_u64().unwrap_or(0);
        self.calls += 1;
        self.prompt_tokens += p;
        self.completion_tokens += c;
        if repair {
            self.repair_prompt_tokens += p;
            self.repair_completion_tokens += c;
        }
        if let Some(m) = body["model"].as_str() {
            self.model = Some(m.to_owned());
        }
    }

    fn repair_total(&self) -> u64 {
        self.repair_prompt_tokens + self.repair_completion_tokens
    }

    pub fn to_json(&self) -> Value {
        json!({
            "calls": self.calls,
            "promptTokens": self.prompt_tokens,
            "completionTokens": self.completion_tokens,
            "repairPromptTokens": self.repair_prompt_tokens,
            "repairCompletionTokens": self.repair_completion_tokens,
            "model": self.model,
        })
    }
}

impl GatewayConfig {
    pub fn new(upstream: impl Into<String>) -> Self {
        Self {
            upstream: upstream.into().trim_end_matches('/').to_owned(),
            upstream_key_env: None,
            final_signal: FinalSignal::Auto,
            default_cwd: None,
            max_rounds: 12,
            upstream_timeout: Duration::from_secs(600),
            keep_alive: Duration::from_secs(10),
            max_repair_tokens: None,
        }
    }
}

#[derive(Clone, Debug)]
struct Injection {
    /// İstemci mesaj listesinde enjeksiyonun başladığı indeks.
    anchor: usize,
    messages: Vec<Value>,
}

pub struct Gateway {
    cfg: GatewayConfig,
    gate: Arc<dyn GateClient>,
    agent: ureq::Agent,
    injections: Mutex<HashMap<String, Vec<Injection>>>,
    seen: Mutex<std::collections::HashSet<String>>,
    usage: Mutex<HashMap<String, Usage>>,
    /// Kullanıcı istemi başına harcanan onarım token'ı (bütçe; yeni istemde sıfırlanır).
    repair_spent: Mutex<HashMap<String, u64>>,
}

pub fn router(gw: Arc<Gateway>) -> Router {
    Router::new().route("/v1/chat/completions", post(chat)).route("/chat/completions", post(chat)).fallback(passthrough).with_state(gw)
}

struct Upstream {
    status: u16,
    body: Value,
}

fn conversation_id(messages: &[Value], cwd: &str) -> String {
    let mut h = Sha256::new();
    h.update(cwd.as_bytes());
    for m in messages.iter().filter(|m| matches!(m["role"].as_str(), Some("system" | "developer"))).take(1) {
        h.update(m["content"].to_string().as_bytes());
    }
    if let Some(u) = messages.iter().find(|m| m["role"] == "user") {
        h.update(u["content"].to_string().as_bytes());
    }
    format!("gw_{}", &hex::encode(h.finalize())[..24])
}

fn content_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
        _ => String::new(),
    }
}

fn tool_names(req: &Value) -> Vec<String> {
    req["tools"]
        .as_array()
        .map(|a| a.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

impl Gateway {
    pub fn new(cfg: GatewayConfig, gate: Arc<dyn GateClient>) -> Self {
        let agent: ureq::Agent =
            ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(cfg.upstream_timeout)).build().into();
        Self {
            cfg,
            gate,
            agent,
            injections: Mutex::new(HashMap::new()),
            seen: Mutex::new(Default::default()),
            usage: Default::default(),
            repair_spent: Default::default(),
        }
    }

    fn auth(&self, incoming: &HeaderMap) -> Option<String> {
        if let Some(k) = self.cfg.upstream_key_env.as_deref().and_then(qa_ipc::secret) {
            return Some(format!("Bearer {k}"));
        }
        incoming.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).map(str::to_owned)
    }

    async fn call_upstream(&self, path: &str, body: Value, auth: Option<String>) -> Result<Upstream, String> {
        let url = format!("{}{}", self.cfg.upstream, path);
        let agent = self.agent.clone();
        tokio::task::spawn_blocking(move || {
            let mut r = agent.post(&url).header("content-type", "application/json");
            if let Some(a) = &auth {
                r = r.header("authorization", a);
            }
            let mut resp = r.send_json(&body).map_err(|e| format!("upstream: {e}"))?;
            let status = resp.status().as_u16();
            let text = resp.body_mut().read_to_string().map_err(|e| format!("upstream body: {e}"))?;
            let body = serde_json::from_str(&text).unwrap_or_else(|_| json!({"error": {"message": text}}));
            Ok(Upstream { status, body })
        })
        .await
        .map_err(|e| e.to_string())?
    }

    fn profile_for(&self, req: &Value) -> FinalSignal {
        match self.cfg.final_signal {
            FinalSignal::Auto if tool_names(req).iter().any(|n| COMPLETION_TOOLS.contains(&n.as_str())) => FinalSignal::AttemptCompletion,
            FinalSignal::Auto => FinalSignal::NoToolCalls,
            p => p,
        }
    }

    fn is_final(profile: FinalSignal, msg: &Value) -> bool {
        let calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
        match profile {
            FinalSignal::AttemptCompletion => calls.iter().any(|c| is_completion_tool(&c["function"]["name"])),
            _ => calls.is_empty(),
        }
    }

    fn reinsert(&self, conv: &str, messages: &mut Vec<Value>) {
        let inj = self.injections.lock().unwrap_or_else(|p| p.into_inner()).get(conv).cloned().unwrap_or_default();
        let mut offset = 0;
        for i in inj {
            let at = i.anchor + offset;
            if messages.len() > at {
                let n = i.messages.len();
                messages.splice(at..at, i.messages);
                offset += n;
            }
        }
    }

    fn has_injections(&self, conv: &str) -> bool {
        self.injections.lock().unwrap_or_else(|p| p.into_inner()).get(conv).is_some_and(|l| !l.is_empty())
    }

    fn remember(&self, conv: &str, anchor: usize, messages: Vec<Value>) {
        let mut m = self.injections.lock().unwrap_or_else(|p| p.into_inner());
        let list = m.entry(conv.to_owned()).or_default();
        match list.iter_mut().find(|i| i.anchor == anchor) {
            Some(i) => i.messages = messages,
            None => list.push(Injection { anchor, messages }),
        }
        list.sort_by_key(|i| i.anchor);
    }

    fn event(&self, t: EventType, conv: &str, cwd: &str, payload: Value) -> AdapterEventRequest {
        AdapterEventRequest {
            adapter: ADAPTER.into(),
            external_session_id: Some(conv.to_owned()),
            cwd: cwd.to_owned(),
            event: EventEnvelope::new(
                t,
                EventSource { kind: "coding-agent-adapter".into(), id: ADAPTER.into(), version: Some(env!("CARGO_PKG_VERSION").into()) },
                payload,
            ),
            stop_hook_active: false,
        }
    }

    /// Bir chat isteğini uçtan uca işler; istemciye dönecek (non-stream) cevabı üretir.
    async fn process(&self, mut req: Value, headers: &HeaderMap) -> Result<Upstream, String> {
        let auth = self.auth(headers);
        req["stream"] = json!(false);
        if let Some(o) = req.as_object_mut() {
            o.remove("stream_options");
        }
        let cwd = headers.get(HEADER_CWD).and_then(|v| v.to_str().ok()).map(str::to_owned).or(self.cfg.default_cwd.clone());
        let client_messages: Vec<Value> = req["messages"].as_array().cloned().unwrap_or_default();
        // Tool kullanmayan istemci (sohbet / tamamlama): kod yazma döngüsü yok, doğrudan geçiş.
        let (Some(cwd), true) = (cwd, req.get("tools").is_some_and(|t| t.as_array().is_some_and(|a| !a.is_empty()))) else {
            return self.call_upstream("/chat/completions", req, auth).await;
        };
        let conv = headers
            .get(HEADER_CONVERSATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            .unwrap_or_else(|| conversation_id(&client_messages, &cwd));

        let first = self.seen.lock().unwrap_or_else(|p| p.into_inner()).insert(conv.clone());
        // Geçmiş `user` ile bitiyorsa yeni bir istem gelmiştir (tool sonucu değil): Core'a araçlar
        // çalışmadan bildirilir ki snapshot doğru anda alınsın. Aynı başlangıca sahip yeni bir
        // konuşma (kimlik çakışması) ya da geriye sarılmış geçmiş de böyle yakalanır.
        let new_prompt = client_messages.last().is_some_and(|m| m["role"] == "user");
        if new_prompt && !first {
            let len = client_messages.len();
            if let Some(list) = self.injections.lock().unwrap_or_else(|p| p.into_inner()).get_mut(&conv) {
                list.retain(|i| i.anchor < len);
            }
        }
        if first || new_prompt {
            self.repair_spent.lock().unwrap_or_else(|p| p.into_inner()).remove(&conv);
            let last_user =
                client_messages.iter().rev().find(|m| m["role"] == "user").map(|m| content_text(&m["content"])).unwrap_or_default();
            let hash = format!("sha256:{}", hex::encode(Sha256::digest(last_user.as_bytes())));
            if let Err(e) = self.gate.event(self.event(EventType::PromptSubmitted, &conv, &cwd, json!({"promptHash": hash}))).await {
                tracing::warn!(%e, "gateway: oturum açılamadı; geçiş modunda devam");
                return self.call_upstream("/chat/completions", req, auth).await;
            }
        }

        let profile = self.profile_for(&req);
        let anchor = client_messages.len();
        let mut messages = client_messages;
        self.reinsert(&conv, &mut messages);
        let mut injected: Vec<Value> = self
            .injections
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&conv)
            .and_then(|l| l.iter().find(|i| i.anchor == anchor).map(|i| i.messages.clone()))
            .unwrap_or_default();

        for _round in 0..self.cfg.max_rounds {
            req["messages"] = Value::Array(messages.clone());
            let up = self.call_upstream("/chat/completions", req.clone(), auth.clone()).await?;
            if up.status >= 300 {
                return Ok(up);
            }
            // Geri bildirim bağlamdaysa (bu istekte ya da önceki isteklerde enjekte edildiyse) onarım.
            let over_budget = {
                let mut u = self.usage.lock().unwrap_or_else(|p| p.into_inner());
                let e = u.entry(conv.clone()).or_default();
                let before = e.repair_total();
                e.add(&up.body, !injected.is_empty() || self.has_injections(&conv));
                let mut spent = self.repair_spent.lock().unwrap_or_else(|p| p.into_inner());
                let s = spent.entry(conv.clone()).or_default();
                *s += e.repair_total() - before;
                self.cfg.max_repair_tokens.is_some_and(|max| *s > max)
            };
            let msg = up.body["choices"][0]["message"].clone();
            if !Self::is_final(profile, &msg) {
                return Ok(up);
            }
            let usage = self.usage.lock().unwrap_or_else(|p| p.into_inner()).remove(&conv).unwrap_or_default();
            let r = self
                .gate
                .event(self.event(EventType::TurnCompleted, &conv, &cwd, json!({"finalSignal": profile, "usage": usage.to_json()})))
                .await;
            match r {
                Ok(EventResponse { directive: Directive::Continue { .. }, .. }) if over_budget => {
                    tracing::warn!(conversation = %conv, "gateway: onarım token bütçesi aşıldı");
                    return Ok(annotate(
                        up,
                        Some(
                            "QualityAgent: the repair token budget for this turn is exhausted; the change failed verification and will not be promoted.",
                        ),
                    ));
                }
                Ok(EventResponse { directive: Directive::Continue { reason }, .. }) => {
                    let mut assistant = msg.clone();
                    if let Some(o) = assistant.as_object_mut() {
                        o.retain(|k, _| matches!(k.as_str(), "role" | "content" | "tool_calls"));
                    }
                    let feedback = match profile {
                        FinalSignal::AttemptCompletion => {
                            let id = msg["tool_calls"]
                                .as_array()
                                .and_then(|a| a.iter().find(|c| is_completion_tool(&c["function"]["name"])))
                                .map(|c| c["id"].clone())
                                .unwrap_or(Value::Null);
                            json!({"role": "tool", "tool_call_id": id, "content": reason})
                        }
                        _ => json!({"role": "user", "content": reason}),
                    };
                    messages.push(assistant.clone());
                    messages.push(feedback.clone());
                    injected.push(assistant);
                    injected.push(feedback);
                    self.remember(&conv, anchor, injected.clone());
                    tracing::info!(conversation = %conv, "gateway: feedback enjekte edildi, upstream yeniden çağrılıyor");
                }
                Ok(EventResponse { directive: Directive::Allow { message }, .. }) => return Ok(annotate(up, message.as_deref())),
                Ok(EventResponse { directive: Directive::Deny { reason }, .. }) => return Ok(annotate(up, Some(&reason))),
                Err(e) => {
                    tracing::warn!(%e, "gateway: Core'a ulaşılamadı; final cevap doğrulanmadan dönüyor");
                    return Ok(annotate(
                        up,
                        Some("QualityAgent could not verify this change (core unavailable); it will not be promoted."),
                    ));
                }
            }
        }
        Err("QualityAgent gateway: too many repair rounds in one request".into())
    }
}

fn annotate(mut up: Upstream, note: Option<&str>) -> Upstream {
    if let Some(n) = note.filter(|n| !n.is_empty()) {
        let c = &mut up.body["choices"][0]["message"]["content"];
        let cur = c.as_str().unwrap_or("").to_owned();
        *c = Value::String(if cur.is_empty() { format!("[QualityAgent] {n}") } else { format!("{cur}\n\n[QualityAgent] {n}") });
    }
    up
}

fn json_response(status: u16, body: &Value) -> Response {
    let mut r = Response::new(Body::from(body.to_string()));
    *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    r
}

/// Non-stream chat cevabını SSE chunk'larına çevirir.
pub fn to_sse_chunks(body: &Value) -> Vec<String> {
    let base = json!({"id": body["id"], "object": "chat.completion.chunk", "created": body["created"], "model": body["model"]});
    let mut out = vec![];
    for (i, ch) in body["choices"].as_array().cloned().unwrap_or_default().into_iter().enumerate() {
        let m = &ch["message"];
        let mut delta = json!({"role": "assistant"});
        if !m["content"].is_null() {
            delta["content"] = m["content"].clone();
        }
        if let Some(calls) = m["tool_calls"].as_array() {
            delta["tool_calls"] = Value::Array(
                calls
                    .iter()
                    .enumerate()
                    .map(|(k, c)| {
                        let mut c = c.clone();
                        c["index"] = json!(k);
                        c
                    })
                    .collect(),
            );
        }
        let mut c1 = base.clone();
        c1["choices"] = json!([{"index": ch["index"].as_u64().unwrap_or(i as u64), "delta": delta, "finish_reason": Value::Null}]);
        out.push(format!("data: {c1}\n\n"));
        let mut c2 = base.clone();
        c2["choices"] = json!([{"index": ch["index"].as_u64().unwrap_or(i as u64), "delta": {}, "finish_reason": ch["finish_reason"]}]);
        if !body["usage"].is_null() {
            c2["usage"] = body["usage"].clone();
        }
        out.push(format!("data: {c2}\n\n"));
    }
    if let Some(e) = body.get("error") {
        out.push(format!("data: {}\n\n", json!({"error": e})));
    }
    out.push("data: [DONE]\n\n".into());
    out
}

async fn chat(State(gw): State<Arc<Gateway>>, headers: HeaderMap, body: Bytes) -> Response {
    let req: Value = match serde_json::from_slice(&body) {
        Ok(v) => v,
        Err(e) => return json_response(400, &json!({"error": {"message": format!("invalid JSON: {e}")}})),
    };
    let stream = req["stream"].as_bool().unwrap_or(false);
    if !stream {
        return match gw.process(req, &headers).await {
            Ok(up) => json_response(up.status, &up.body),
            Err(e) => json_response(502, &json!({"error": {"message": e}})),
        };
    }
    // Streaming: işi arka planda yürüt, beklerken keep-alive gönder.
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let keep = gw.cfg.keep_alive;
    tokio::spawn(async move {
        let work = gw.process(req, &headers);
        tokio::pin!(work);
        let res = loop {
            tokio::select! {
                r = &mut work => break r,
                _ = tokio::time::sleep(keep) => {
                    if tx.send(Ok(Bytes::from_static(b": qualityagent keep-alive\n\n"))).await.is_err() { return; }
                }
            }
        };
        let body = match res {
            Ok(up) if up.status < 300 => up.body,
            Ok(up) => json!({"error": up.body.get("error").cloned().unwrap_or(up.body)}),
            Err(e) => json!({"error": {"message": e}}),
        };
        for c in to_sse_chunks(&body) {
            if tx.send(Ok(Bytes::from(c))).await.is_err() {
                return;
            }
        }
    });
    let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|x| (x, rx)) });
    let mut r = Response::new(Body::from_stream(stream));
    r.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    r.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    r
}

/// Chat dışındaki uçlar (`/v1/models`, embeddings...) olduğu gibi iletilir; gövde akış halinde döner.
async fn passthrough(State(gw): State<Arc<Gateway>>, req: Request) -> Response {
    let (parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, 64 * 1024 * 1024).await {
        Ok(b) => b,
        Err(e) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    };
    let path = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let path = path.strip_prefix("/v1").unwrap_or(path).to_owned();
    let url = format!("{}{}", gw.cfg.upstream, path);
    let auth = gw.auth(&parts.headers);
    let ctype = parts.headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/json").to_owned();
    let method = parts.method.clone();
    let agent = gw.agent.clone();
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<Bytes, std::io::Error>>(16);
    let (head_tx, head_rx) = tokio::sync::oneshot::channel::<Result<(u16, String), String>>();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let builder = ureq::http::Request::builder().method(method).uri(&url).header("content-type", &ctype);
        let builder = match &auth {
            Some(a) => builder.header("authorization", a),
            None => builder,
        };
        let resp = builder.body(bytes.to_vec()).map_err(|e| e.to_string()).and_then(|r| agent.run(r).map_err(|e| e.to_string()));
        let resp = match resp {
            Ok(r) => r,
            Err(e) => {
                let _ = head_tx.send(Err(e));
                return;
            }
        };
        let ct = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("application/json").to_owned();
        let _ = head_tx.send(Ok((resp.status().as_u16(), ct)));
        let mut reader = resp.into_body().into_reader();
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.blocking_send(Ok(Bytes::copy_from_slice(&buf[..n]))).is_err() {
                        break;
                    }
                }
                Err(e) => {
                    let _ = tx.blocking_send(Err(e));
                    break;
                }
            }
        }
    });
    match head_rx.await {
        Ok(Ok((status, ct))) => {
            let stream = futures_util::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|x| (x, rx)) });
            let mut r = Response::new(Body::from_stream(stream));
            *r.status_mut() = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
            if let Ok(v) = HeaderValue::from_str(&ct) {
                r.headers_mut().insert(header::CONTENT_TYPE, v);
            }
            r
        }
        Ok(Err(e)) => json_response(502, &json!({"error": {"message": e}})),
        Err(_) => json_response(502, &json!({"error": {"message": "upstream failed"}})),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests;
