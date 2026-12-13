# Entegrasyon Sözleşmeleri

Makine tarafından okunabilir şemalar `schemas/` altındadır (`qualityagent schema` ile üretilir).

## 1. Yerel Core API (`/v1`)

- Yalnızca `127.0.0.1` üzerinden erişilir. Port ve token `~/.qualityagent/runtime.json`
  dosyasındadır (izin 0600; yerine `QUALITYAGENT_HOME` kullanılabilir).
- `/v1/health` dışındaki her istek `Authorization: Bearer <token>` başlığı ister.

| Yöntem | Yol | Gövde → Cevap |
|---|---|---|
| GET | `/v1/health` | → `{status, version}` (token gerekmez) |
| GET | `/v1/capabilities` | → `CapabilitiesResponse` (adapter'lar + provider sağlığı) |
| POST | `/v1/sessions` | `CreateSessionRequest` → `SessionView` |
| GET | `/v1/sessions?limit=N` | → `QualitySession[]` |
| GET | `/v1/sessions/{id}` | → `SessionView` (mod çözümü, policy, son karar, patch yolu) |
| POST | `/v1/sessions/{id}/events` | `EventEnvelope` → `EventResponse` (IDE: `candidate.file-changed` `{dirty:[...]}` / `{userEdited:[...]}`) |
| GET | `/v1/sessions/{id}/events` | → audit `EventEnvelope[]` |
| POST | `/v1/adapter-events` | `AdapterEventRequest` → `EventResponse` (hook ve gateway buraya gönderir) |
| POST | `/v1/sessions/{id}/validate` | → `EventResponse` (elle doğrulama, döngü ilerlemez) |
| POST | `/v1/sessions/{id}/promote` | `PromoteRequest{overrideUnverified, justification}` → `PromoteResponse` |
| POST | `/v1/sessions/{id}/cancel` | → `SessionView` |
| POST | `/v1/sessions/{id}/cleanup` | → `{ok}` |
| POST | `/v1/runtime/runs` | `{path, prompt, maxSteps?}` → `SessionView` (Managed Runtime arka planda çalışır) |
| GET | `/v1/runtime/runs/{sessionId}` | → `{running}` / `{running:false, report}` / `{running:false, error}` |
| GET | `/v1/ide/open-requests` | → `{paths: [abs...]}`: SonarQube for IDE'nin henüz tanımadığı dosyalar. IDE eklentisi kendi workspace'indekileri arka planda açar (`openTextDocument`). |
| POST | `/v1/ide/sync` | `{client, roots: [abs...]}` → `{requests: [{path, sha256}]}`: IDE eklentisi yoklaması (~250 ms). Provider analizden önce dosyanın disk sha256'sını yayınlar. Son 5 sn içinde yoklama yapan bir eklentinin `roots`'u dosyayı kapsıyorsa analiz, aynı hash için "in sync" onayı gelene kadar bekler (en fazla 15 sn); gelmezse dosya analiz edilmemiş sayılır (UNKNOWN). |
| POST | `/v1/ide/sync-acks` | `{acks: [{path, sha256, inSync}]}`: açık belge yoksa `inSync: true` (köprü diski okur); belge kirli ya da diskten farklıysa `false`. Dosya kendi workspace'inde değilse ya da disk hash'i farklıysa eklenti onay göndermez. |
| POST | `/v1/shutdown` | → `{ok}` |

Hata gövdesi `{error, code}` biçimindedir. HTTP kodları:

| Kod | Anlamı |
|---|---|
| 401 | Token eksik ya da yanlış |
| 403 | Policy izin vermiyor |
| 404 | Kayıt bulunamadı |
| 409 | Çakışma ya da geçersiz durum |
| 422 | Git hatası |

### `Directive`

Core'un adapter'a döndürdüğü karar:

```json
{"action": "allow", "message": "…"}      // agent durabilir; mesaj kullanıcıya gösterilir
{"action": "continue", "reason": "…"}    // agent durmasın; reason aynı oturumda yeni tur girdisi
{"action": "deny", "reason": "…"}        // (PreToolUse) aracı çalıştırma
```

## 2. Hook sözleşmesi (`qa-hook`)

Claude Code ve VS Code (Copilot) agent hook'ları aynı biçimi kullanır. `qa-hook --adapter <id>`
stdin'den hook JSON'unu okur. `snake_case` ve `camelCase` alan adlarının ikisini de kabul eder.

| Hook olayı | Platform event'i | Çıktı |
|---|---|---|
| `SessionStart` | `coding-agent.session-started` | `{}` |
| `UserPromptSubmit` | `coding-agent.prompt-submitted` (`promptHash`) | `{}` |
| `PreToolUse` (yazma araçları) | `coding-agent.tool-pre` (`writes`) | Worktree dışına yazma: `hookSpecificOutput.permissionDecision = "deny"` |
| `PostToolUse` | `coding-agent.tool-post` (`files`) | `{}` |
| `Stop` | `coding-agent.turn-completed` | `continue` → `{"decision":"block","reason":…}`, `allow` → `{"systemMessage":…}` |

Kurallar:
- `stop_hook_active` ile kısa devre yapılmaz; Core'a iletilir. Döngü sınırını Core uygular.
  Bu bayrak Copilot adapter'ının doğrulandığını da gösterir.
- Core'a ulaşılamazsa `Stop` çağrısı agent'ın durmasına izin verir. Bunun için
  `~/.qualityagent/pending/<eventId>.json` işareti yazılır ve
  `{"systemMessage": "…NOT verified…"}` döndürülür. Core açıldığında ilgili oturum
  `INTERRUPTED` olur.
- Daemon çalışmıyorsa `qa-hook` onu başlatmayı dener. Bu davranış
  `QUALITYAGENT_NO_AUTOSTART` ile kapatılır.
- Analiz süresi aşılırsa Core şu `continue` cevabını döner: "analiz sürüyor, tekrar dur".
  Repair sayacı artmaz ve bekleme sayısı sınırlıdır.

## 3. LLM Gateway sözleşmesi

- `POST /v1/chat/completions` (ayrıca `/chat/completions`). Diğer yollar upstream'e akış
  halinde aynen iletilir.
- İsteğe bağlı başlıklar:
  - `x-qualityagent-cwd`: workspace yolu. Gönderilmezse `--gateway-workspace` kullanılır.
  - `x-qualityagent-conversation`: konuşma kimliği. Gönderilmezse kimlik
    `sha256(cwd + ilk system + ilk user)` ile türetilir.
- Final sinyali profilleri:

  | Profil | Final sayılan durum |
  |---|---|
  | `no-tool-calls` | Cevapta `tool_calls` yok |
  | `attempt-completion` | `attempt_completion` aracı çağrılmış |
  | `auto` (varsayılan) | İstekte `attempt_completion` aracı varsa onu, yoksa `no-tool-calls`'u kullanır |

- `tools` göndermeyen istekler ve workspace'i bilinmeyen istekler doğrudan geçer. Bu
  istekler için yalnızca promotion gate geçerlidir.
- Feedback enjeksiyonu iki biçimde olur:
  - `no-tool-calls`: `assistant(final)` + `user(feedback)` eklenir.
  - `attempt-completion`: `tool(tool_call_id, feedback)` eklenir.
- İstemcinin geçmişinde bulunmayan enjekte mesajlar, sonraki isteklerde aynı konumlarına
  yeniden eklenir.
- `stream: true` isteklerde upstream non-stream çağrılır. Bekleme sırasında
  `: qualityagent keep-alive` yorumları gönderilir, sonuç `chat.completion.chunk` olarak
  aktarılır ve `[DONE]` ile biter.
- Upstream anahtarı `upstreamKeyEnv` ile belirtilen ortam değişkeninden okunur. Bu değişken
  yoksa istemcinin `Authorization` başlığı iletilir.

## 4. Analyzer Provider SPI

```rust
#[async_trait]
pub trait AnalyzerProvider: Send + Sync {
    fn descriptor(&self) -> ProviderDescriptor;
    async fn health(&self) -> ProviderHealth;
    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError>;
    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError>;
    async fn shutdown(&self) {}
}
```

Provider analiz edemediği dosyaları `skipped_files` içinde bildirmek zorundadır. Çıktısı
tanınmazsa `completed=false` döner. Gate bu iki durumu kanıt eksikliği (UNKNOWN) sayar.

## 5. Gate anahtarı (`.qualityagent/gate.json`)

IDE panelinin seçimi depoda bir dosya olarak tutulur. Hem `qa-hook` (daemon'a bağlanmadan önce)
hem de Core (`Orchestrator::handle_event`, gateway olayları dahil) bu dosyayı okur.

```json
{ "enabled": true, "agent": "copilot" }
```

| Alan | Tip | Anlamı |
|---|---|---|
| `enabled` | bool | `false` → olay gate'e girmez; hook `{}` döner, Core oturum açmadan `allow` döner |
| `agent` | `copilot` \| `claude` \| `local-llm` (isteğe bağlı) | Yalnızca eşleşen adapter'lar gate'lenir: `copilot` → `copilot-*`, `claude` → `claude-code`, `local-llm` → `llm-gateway`. Bilinmeyen değer → tüm adapter'lar |

Kurallar:
- Dosya olayın `cwd`'sinden yukarı doğru aranır; candidate worktree'ler ana deponun dosyasını bulur.
- Dosya yoksa ya da okunamıyorsa gate açıktır (geriye dönük uyumluluk).
- Uygulama: `core/crates/qa-ipc/src/gate_switch.rs`.
