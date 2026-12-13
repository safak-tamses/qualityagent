# Geliştirme

> Kaynaktan derleme, test, CI ve QualityAgent'a yeni bir analiz aracı ya da coding agent ekleme.

**İçindekiler**

1. [Derleme](#derleme)
2. [Test stratejisi](#test-stratejisi)
3. [CI](#ci)
4. [Kod standartları](#kod-standartları)
5. [Yeni bir analiz aracı eklemek](#yeni-bir-analiz-aracı-eklemek)
6. [Yeni bir coding agent eklemek](#yeni-bir-coding-agent-eklemek)
7. [Şemalar](#şemalar)
8. [Phase 0 araçları](#phase-0-araçları)
9. [Katkı akışı](#katkı-akışı)

---

## Derleme

```bash
cargo build --workspace                       # debug
cargo build --release -p qa-daemon -p qa-hook # dağıtım ikilileri → target/release/

cd extensions/vscode-qualityagent
npm ci && npm run compile                     # out/*.js
npm test                                      # birim testleri (node:test)

cd extensions/intellij-qualityagent
./gradlew buildPlugin                         # build/distributions/*.zip
```

VS Code eklentisini geliştirirken `extensions/vscode-qualityagent` klasörünü açıp **F5** ile
Extension Development Host başlatın.

## Test stratejisi

```mermaid
flowchart TB
    U["Birim testleri<br/>her crate içinde<br/>saf fonksiyonlar: gate, findings, policy, session"]
    C["Sözleşme testleri<br/>Sonar normalizer fixture'ları,<br/>hook JSON eşlemeleri, gateway enjeksiyonu"]
    A["Kabul testleri<br/>qa-orchestrator/tests.rs<br/>gerçek git depoları + pattern provider"]
    E["Uçtan uca doğrulama<br/>gerçek Sonar, Claude Code, Copilot,<br/>Continue, Cline — phase0-results.md"]
    U --> C --> A --> E
```

| Katman | Nerede | Ne doğrular |
|---|---|---|
| Birim | Her crate'in `#[cfg(test)]` modülü | Gate kararı, parmak izi eşleşmesi, policy kilitleri, durum geçişleri, gate anahtarı |
| Sözleşme | `providers/sonar-ide-bridge/tests/fixtures`, `adapters/*` | Gerçek MCP çıktısının normalize edilmesi; hook ve gateway biçimleri |
| Kabul | `core/crates/qa-orchestrator/src/tests.rs` | Tüm hat: oturum, izolasyon, döngü, promotion, recovery |
| Uçtan uca | `tools/qa-spike`, [phase0-results.md](phase0-results.md) | Gerçek IDE ve agent'larla davranış |

Kabul testleri gerçek geçici git depoları oluşturur ve Sonar yerine deterministik
`PatternProvider` kullanır; bu yüzden CI'da IDE gerektirmeden çalışır.

| Test | MVP kabul kriteri |
|---|---|
| `at03_no_analyzer_is_fail_closed` | AT-03 |
| `at04_clean_change_is_promoted_in_strict_mode` | AT-04 |
| `at05_at06_issue_goes_back_to_same_session_and_fix_passes` | AT-05, AT-06 |
| `at08_loop_limit_blocks_and_keeps_candidate_isolated` | AT-08 |
| `no_progress_stops_loop_early` | İlerleme yok koruması |
| `at09_preexisting_issue_does_not_block_but_touched_files_policy_does` | AT-09, AT-10 |
| `at12_dirty_buffer_and_duplicate_event_handling` | AT-12, AT-22 |
| `at15_at16_recovery_marks_sessions_interrupted_and_they_resume` | AT-15, AT-16 |
| `pending_marker_interrupts_matching_session` | AT-16 |
| `at17_copilot_snapshot_revert_is_assisted_and_reverts_on_block` | AT-17 |
| `at18_user_edit_during_snapshot_session_is_conflicted_not_reverted` | AT-18 |
| `pre_tool_write_outside_candidate_is_denied` | Strict yazma sınırı |
| `override_requires_policy_and_justification` | Override yönetişimi |
| `manual_validate_in_worktree_then_explicit_promote` | Elle doğrulama |
| `worktree_candidate_gets_agent_hooks_and_they_are_not_promoted` | Hook provizyonu |
| `next_prompt_in_same_worktree_starts_new_session_from_promoted_state` | Ardışık prompt'lar |
| `cancel_reverts_snapshot_session` | İptal |
| `gate_switch_off_or_other_agent_lets_events_through_without_a_session` | Gate anahtarı |

```bash
cargo test --workspace                 # 115 test
cargo test -p qa-orchestrator at17     # tek bir kabul testi
```

## CI

`.github/workflows/ci.yml` her push ve PR'da çalışır:

| Job | Adımlar |
|---|---|
| `rust` | `cargo fmt --check` → `cargo clippy --all-targets -D warnings` → `cargo test --workspace` (Ubuntu; macOS elle tetiklenir) |
| `vscode-extension` | `npm ci` → `npm run compile` → `npm test` |
| `intellij-plugin` | `./gradlew buildPlugin` (Java 21) |

## Kod standartları

- Rust 2024 edition, `rust-version = 1.88`. `unsafe` kod yasak.
- `clippy -D warnings` temiz olmalı; `unwrap` üretim kodunda kullanılmaz (`clippy::unwrap_used`;
  testlerde serbest, bkz. `clippy.toml`).
- Biçim: `rustfmt.toml` (`max_width = 140`). `cargo fmt --all` çalıştırın.
- Kamuya açık her DTO `serde` + `schemars` türetir; alan adları JSON'da `camelCase`.
- Hata yolları fail-closed olmalı: belirsiz durum hiçbir zaman PASS'e dönüşmemeli.
- Mimari bir karar değişiyorsa `docs/adr/` altına yeni bir ADR ekleyin.

## Yeni bir analiz aracı eklemek

Örnek: ESLint provider'ı.

```mermaid
flowchart LR
    A["1. Yeni crate<br/>providers/eslint"] --> B["2. AnalyzerProvider<br/>uygula"] --> C["3. Daemon'da<br/>register"] --> D["4. Policy'de<br/>requiredProviders"]
```

**1. Crate oluşturun** ve kök `Cargo.toml`'daki `members` listesine ekleyin.

**2. Trait'i uygulayın:**

```rust
use async_trait::async_trait;
use qa_domain::{AnalysisRequest, AnalysisResult, ProviderCapabilities, ProviderHealth};
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};

pub struct EslintProvider { /* ... */ }

#[async_trait]
impl AnalyzerProvider for EslintProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: "eslint".into(),
            display_name: "ESLint".into(),
            tool: "eslint".into(),
            category: "code-quality".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        // ESLint çalıştırılabilir mi? Değilse Unhealthy { reason } — gate UNKNOWN verir.
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        todo!()
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        // req.root altında req.files'ı analiz et.
        // Analiz edilemeyen her dosyayı skipped_files'a yaz — sessizce atlamak yasak.
        // Çıktı tanınmıyorsa completed = false döndür.
        todo!()
    }
}
```

**3. Kaydedin:** `core/apps/qa-daemon/src/serve.rs` içindeki `providers()` fonksiyonunda
`reg.register(Arc::new(EslintProvider::new(...)))`.

**4. Zorunlu kılın (isteğe bağlı):** policy'de `requiredProviders: [eslint]`.

Gate, baseline, repair loop ve promotion hiçbir değişiklik gerektirmez; bulgular otomatik olarak
aynı akıştan geçer.

**Kontrol listesi:**

- [ ] `skipped_files` ve `completed` doğru dolduruluyor (fail-closed)
- [ ] Bulgu yolları köke göre göreli
- [ ] `rule_id` kararlı (parmak izi buna dayanır)
- [ ] Gerçek araç çıktısından alınmış fixture ile normalizer testi
- [ ] `health()` bağımlılık eksikliğini açıkça bildiriyor

## Yeni bir coding agent eklemek

Örnek: hook destekleyen yeni bir IDE agent'ı.

1. **Yetenekleri bildirin:** `core/crates/qa-orchestrator/src/adapters.rs` içinde yeni bir
   adapter sabiti ve `descriptor()` satırı. Yetenekler gerçekçi olmalı: Strict mod bu satıra göre
   açılır.
2. **Olayları eşleyin:** Agent'ın hook JSON'u `qa-hook`'un `snake_case` / `camelCase`
   toleransıyla zaten okunabiliyorsa yalnızca `adapters/hooks/src/main.rs` içine bir `install_*`
   hedefi ekleyin. Farklı bir biçimse `adapters/hooks/src/lib.rs` içindeki `to_request` (olay → istek) ve
   `to_output` (karar → agent cevabı) fonksiyonlarını genişletin.
3. **Gate anahtarına bağlayın:** Agent panelde seçilebilecekse `qa-ipc::gate_switch` ve
   `extensions/vscode-qualityagent/src/logic.ts` içine eşlemesini ekleyin.
4. **Kabul testi:** `qa-orchestrator/src/tests.rs` içine en az bir FAIL → düzeltme → PASS testi.
5. **Uçtan uca doğrulama:** Gerçek agent ile deneyin ve sonucu `docs/phase0-results.md` ya da
   [integrations.md](integrations.md#8-doğrulanmış-ortamlar) tablosuna işleyin.

Hook'u olmayan agent'lar için LLM Gateway yolu genellikle yeterlidir; istemci yalnızca base URL'i
değiştirir.

## Şemalar

Tüm sözleşmeler Rust tiplerinden üretilir:

```bash
qualityagent schema --out schemas
```

| Klasör | İçerik |
|---|---|
| `schemas/events` | `EventEnvelope`, `AdapterEventRequest`, `EventResponse` |
| `schemas/findings` | `Finding`, `AnalysisRequest`, `AnalysisResult`, `GateDecision`, `RemediationTask` |
| `schemas/manifests` | `AgentManifest`, `AdapterDescriptor` |
| `schemas/policies` | `QualityPolicy`, `ProjectConfig` |
| `schemas/api` | `/v1` istek ve cevapları |

Bir DTO değiştiğinde şemaları yeniden üretip commit'e dahil edin. Diğer dillerdeki SDK'lar bu
şemalardan üretilir.

## Phase 0 araçları

`qa-spike`, entegrasyon varsayımlarını gerçek araçlarla hızlıca doğrulamak içindir:

```bash
qa-spike ports                                  # hangi portlarda SonarQube for IDE köprüsü var?
qa-spike tools                                  # MCP Server analyze_file_list sunuyor mu?
qa-spike analyze src/app.js                     # ham çıktı → spike-out/
qa-spike worktree-matrix . src/known-issue.js   # candidate worktree dosyaları analiz ediliyor mu?
qa-spike buffer-test src/app.js                 # köprü diski mi buffer'ı mı okuyor?
```

`tools/qa-spike/gateway-e2e/` altında gateway için senaryolu sahte LLM'ler ve minimal agent
istemcileri bulunur. `tools/qa-spike/fake-ide-bridge.py`, IDE olmadan MCP hattını denemek için
köprü sözleşmesini taklit eder (gerçek analiz yapmaz).

## Katkı akışı

1. Değişikliği `main` üzerinde küçük ve odaklı commit'lerle yapın.
2. Push'tan önce yerelde:
   ```bash
   cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
   (cd extensions/vscode-qualityagent && npm test)
   ```
3. Mimari bir karar değişiyorsa ADR ekleyin; davranış değişiyorsa ilgili belgeyi güncelleyin.
4. Commit mesajı: `<bileşen>: <ne değişti>` (ör. `qa-hook: Copilot CLI hook target`).
