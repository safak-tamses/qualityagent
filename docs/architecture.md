# Mimari: MVP → Ana Ürün Eşlemesi

MVP kodu, ana ürün planının ([`qualityagent-ultimate-platform-plan.md`](../qualityagent-ultimate-platform-plan.md))
modül sınırları ve sözleşmeleriyle yazıldı. Ana ürüne geçiş **ekleme** ile yapılır; mevcut
Core'u yeniden yazmak gerekmez.

## Modül eşlemesi (platform §19.2–19.3)

| Platform modülü | MVP karşılığı | MVP'de yapılan | Ana ürüne geçişte |
|---|---|---|---|
| `qa-domain` | `core/crates/qa-domain` | §5.3 EventEnvelope, §8.7 adapter capability'leri, §12.1 Finding, §17.1 AnalysisRequest/Result, §18.1 RemediationTask, §7.1 AgentManifest | Değişmez; yeni alanlar eklenir (şema sürümü `schemaVersion`) |
| `qa-policy` | `core/crates/qa-policy` | Katmanlı policy (user < repository), kilitli alanlar, mod çözümleme | Enterprise/team katmanları `with_org_layers` ile eklenir (locked alanlar zaten destekli) |
| `qa-session` | `core/crates/qa-session` | 13 durumlu makine, repair sayacı | Değişmez |
| `qa-workspace` | `core/crates/qa-workspace` | Git change set, içerik hash'i, worktree, snapshot-revert, güvenli promotion | Uzak/sandbox workspace'ler aynı API'nin yeni uygulaması olur |
| `qa-agent-runtime` | `core/crates/qa-agent-runtime` | Managed Runtime: OpenAI-compatible LLM döngüsü, worktree'ye sınırlı araçlar, Core kontrollü repair loop (MVP §9.3.2). Kalite agent'ı deterministik Sonar sarmalayıcısıdır (`agents/manifests/sonar-quality.yaml`) | Agent kataloğu (manifest yükleme, izinler, limitler) bu crate'e eklenir; `LlmClient` ve sandbox yeniden kullanılır |
| `qa-findings` | `core/crates/qa-findings` | Fingerprint (kural + yol + maskeli mesaj + satır + bağlam), exact/fuzzy eşleşme | Server issue key eşlemesi ve çapraz provider dedup buraya eklenir |
| `qa-remediation` | `core/crates/qa-remediation` | Loop kararı, ilerleme yok tespiti, agent'a görev metni + JSON blok | Remediation agent'ları aynı `RemediationTask`'ı tüketir |
| `qa-gate` | `core/crates/qa-gate` | Kanıt tabanlı karar; kanıt eksikse UNKNOWN | Çok provider'lı gate'ler aynı `GateInput` ile çalışır |
| `qa-audit` | `core/crates/qa-audit` | SQLite: sessions, events (idempotent), analyses, decisions, baseline cache | Merkezi audit sink'e event replikasyonu (EventEnvelope hazır) |
| `qa-ipc` | `core/crates/qa-ipc` | `/v1` HTTP API DTO'ları, runtime.json, token | IDE/console istemcileri aynı API'yi kullanır |
| *(control plane)* | `core/crates/qa-orchestrator` | Event işleme, doğrulama hattı, promotion, recovery | Platform §4 orchestrator'ın çekirdeği; agent DAG'ları buraya eklenir |
| `apps/qa-daemon` | `core/apps/qa-daemon` | `qualityagent` daemon + CLI + doctor + şema üretimi | Değişmez |
| `adapters/claude-code`, `adapters/github-copilot` | `adapters/hooks` (`qa-hook`) | İki agent aynı hook sözleşmesini paylaştığı için tek ikili | Copilot CLI, Cursor vb. aynı crate'e eşleme olarak eklenir |
| *(yeni)* | `adapters/llm-gateway` | OpenAI-compatible proxy adapter'ı | ACP / custom runtime adapter'ları aynı `GateClient` trait'ini kullanır |
| `providers/sonar-ide-bridge` | `providers/sonar-ide-bridge` | rmcp istemcisi, port keşfi, toleranslı normalizer | `providers/sonar-mcp` (server/cloud) aynı `AnalyzerProvider` trait'iyle; assurance `SERVER_ANALYSIS` |
| `providers/{build,test,sast,sca,secrets}` | `qa-provider::AnalyzerProvider` SPI | Pattern provider referans uygulama | Her biri yeni bir crate + `ProviderRegistry::register` |
| `extensions/vscode-qualityagent` | `extensions/vscode-qualityagent` | Durum, oturum ağacı, bulgu diagnostics, komutlar, dirty buffer, managed agent | — |
| `extensions/intellij-qualityagent` | `extensions/intellij-qualityagent` | Kotlin: tool window, durum çubuğu, Tools menüsü, dirty buffer, managed agent; aynı `/v1` API | IntelliJ SonarQube for IDE bridge doğrulaması (Phase 0/5) |
| `schemas/` | `schemas/{events,findings,manifests,policies,api}` | `qualityagent schema` ile Rust tiplerinden üretilir | Dil bağımsız SDK'lar bu şemalardan üretilir |

## Genişleme noktaları

1. **Yeni analyzer:**
   - `AnalyzerProvider` trait'ini uygula ve daemon'da `ProviderRegistry::register` ile kaydet.
   - Gate, baseline ve loop değişmez.
   - Policy'deki `requiredProviders` hangi analyzer'ların zorunlu olduğunu belirler.
2. **Yeni coding agent:**
   - `qa-orchestrator::adapters::descriptor` içine capability satırını ekle.
   - Agent'ın olaylarını `AdapterEventRequest`'e çeviren bir adapter yaz. Hook tabanlıysa bu bir
     `qa-hook` eşlemesidir.
   - Mod, capability'lerden otomatik çözülür.
3. **Kurumsal policy:**
   - Enterprise/team `PolicyLayer`'ları `locked` alanlarla verilir.
   - Repository katmanı kilitli bir alanı değiştirmeye çalışırsa çözümleme hata verir.
4. **Merkezi yönetim:**
   - `EventEnvelope`'lar `organizationId` ve `projectId` alanlarını taşır.
   - Audit store'daki event'ler merkezi bir sink'e aynen gönderilebilir.

## Doğrulama hattı

```text
TurnCompleted / ManualValidate
  → session lock (tek doğrulama)
  → changed_files(candidate, base|snapshot)        geçici GIT_INDEX_FILE; kullanıcının index'i değişmez
  → exclusions → snapshot_of(before)
  → providers (health + analyze, timeout)
  → snapshot_of(after)                             değiştiyse SnapshotMismatch → UNKNOWN
  → lazy baseline (base sürüm geçici worktree'de; içerik hash'i ile cache)
  → qa_findings::compare (exact/fuzzy, değişen hunk'lar)
  → qa_gate::evaluate
  → PASS: promote (worktree: git apply --check → apply; çakışmada CONFLICTED)
    FAIL: decide → Continue(feedback) | LimitReached/NoProgress → BLOCK (+revert)
    UNKNOWN: timeout ise "bekle" (sayaç artmaz, sınırlı), değilse BLOCK
```
