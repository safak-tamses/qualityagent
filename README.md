# QualityAgent — Sonar-First MVP

AI coding agent'larının ürettiği kodu **deterministik bir quality gate** ile doğrular. Yeni Sonar
bulgusu varsa bulgular **aynı agent oturumuna** geri gönderilir ve agent düzeltir. Döngü,
kullanıcının belirlediği tur sayısına kadar devam eder. Doğrulama geçmeden AI değişikliği ana
çalışma alanında kalıcı olmaz.

- **Agent'lar:** Claude Code, GitHub Copilot (VS Code agent hooks) ve şirketin
  OpenAI-compatible LLM'ini kullanan **herhangi bir** istemci (Continue, Cline, Roo, Aider...;
  LLM Gateway üzerinden)
- **Analiz:** SonarQube for IDE. Bağlantı resmi SonarQube MCP Server'ın `analyze_file_list`
  aracıyla kurulur.
- **Core:** Rust. Yerel daemon, loopback HTTP üzerinden token ile konuşur.

Tasarım belgeleri:
- [`qualityagent-sonar-first-mvp-tasarimi.md`](qualityagent-sonar-first-mvp-tasarimi.md): MVP, v1.2
- [`qualityagent-ultimate-platform-plan.md`](qualityagent-ultimate-platform-plan.md): ana ürün
- [`docs/architecture.md`](docs/architecture.md): MVP → platform eşlemesi
- [`docs/integration-contracts.md`](docs/integration-contracts.md): hook, API ve gateway sözleşmeleri
- [`docs/adr/`](docs/adr): mimari kararlar
- [`docs/phase0-results.md`](docs/phase0-results.md): Phase 0 doğrulama sonuçları
- [`docs/qualityagent-mimari.html`](docs/qualityagent-mimari.html): görsel şema

## Nasıl çalışır

```text
 prompt ─► coding agent ─► candidate (worktree | snapshot) ─► Stop / final cevap
                                   │                              │
                                   ▼                              ▼
                        git change set + snapshot hash ─► Sonar (MCP → SonarQube for IDE)
                                                                  │
                           lazy baseline (base sürüm) ◄───────────┤
                                                                  ▼
                                             fingerprint karşılaştırma → Quality Gate
                                                ┌───────────────┼────────────────┐
                                              PASS            FAIL            UNKNOWN
                                           promote      aynı oturuma        fail-closed
                                                         feedback (N/max)    (kanıt yok)
                                                         limit → BLOCK + revert/izolasyon
```

| Entegrasyon | İzolasyon | Varsayılan mod | Feedback kanalı |
|---|---|---|---|
| Claude Code | `WORKTREE` (agent candidate dizininde) | **Strict** | `Stop` hook → `decision: block` + `reason` |
| Copilot (VS Code) | `SNAPSHOT_REVERT` | **Assisted** | VS Code `Stop` hook (aynı `qa-hook`) |
| OpenAI-compatible istemciler | `SNAPSHOT_REVERT` | **Assisted** | LLM Gateway final cevabı tutar, feedback mesajı enjekte eder |
| QualityAgent Managed Runtime | `WORKTREE` | **Strict** | Kendi agent döngüsü (şirket LLM'i); gate raporu aynı konuşmaya eklenir |
| Elle (IDE) | `SNAPSHOT_REVERT` / `WORKTREE` | Advisory | VS Code / IntelliJ komutları, CLI |

Strict Mode için candidate workspace izolasyonu şarttır (platform Karar 4). Ana workspace'e yazan
entegrasyonlar en fazla Assisted olur; repair loop bu entegrasyonlarda da çalışır. BLOCK
durumunda değişiklik geri alınır ve `.qualityagent/sessions/<id>/candidate.patch` olarak
saklanır.

## Depo yapısı (platform §19.3 ile hizalı)

```text
core/crates/qa-domain        sözleşmeler: EventEnvelope, Finding, GateDecision, RemediationTask, AgentManifest...
core/crates/qa-policy        policy katmanları, mod çözümleme, proje config'i
core/crates/qa-session       session durum makinesi
core/crates/qa-workspace     git change set, snapshot hash, worktree / snapshot-revert izolasyonu, promotion
core/crates/qa-findings      fingerprint + baseline karşılaştırma (ZERO_NEW_ISSUES / TOUCHED_FILES)
core/crates/qa-provider      AnalyzerProvider SPI + deterministik pattern provider
core/crates/qa-gate          PASS / FAIL / UNKNOWN / WAIVED kararı (fail-closed)
core/crates/qa-remediation   repair loop kararı, feedback üretimi
core/crates/qa-audit         SQLite audit + session store
core/crates/qa-ipc           yerel API sözleşmeleri, runtime.json (0600), token
core/crates/qa-orchestrator  control plane: event → doğrulama → loop → promote/revert, recovery
core/crates/qa-agent-runtime Managed Runtime: OpenAI-compatible LLM + worktree'ye sınırlı dosya araçları
core/apps/qa-daemon          `qualityagent` daemon + CLI
adapters/hooks               `qa-hook`: Claude Code + VS Code Copilot hook adapter'ı
adapters/llm-gateway         OpenAI-compatible LLM Gateway adapter'ı
providers/sonar-ide-bridge   Sonar MCP istemcisi, port keşfi, toleranslı normalizer
extensions/vscode-qualityagent  VS Code eklentisi (durum, bulgular, komutlar, dirty buffer)
extensions/intellij-qualityagent IntelliJ eklentisi (tool window, durum çubuğu, Tools menüsü, dirty buffer)
agents/manifests             sonar-quality agent manifest'i
schemas/                     JSON Schema'lar (events, findings, manifests, policies, api)
tools/qa-spike               Phase 0 go/no-go deney aracı
config/                      örnek konfigürasyon
```

## Kurulum

Gereksinimler:
- Rust 1.88+ (stable) ve git
- Sonar için:
  - VS Code + SonarQube for IDE + **QualityAgent VS Code eklentisi**. Eklenti, Sonar'ın
    henüz tanımadığı yeni ve candidate dosyalarını IDE'ye tanıtır.
  - Docker ya da Java 21.
  - `SONARQUBE_TOKEN`: ortam değişkeni ya da OS anahtar zinciri. Anahtar zincirine yazmak için
    `qualityagent secret set SONARQUBE_TOKEN` (token stdin'den okunur) ya da IDE'de
    "QualityAgent: Set Sonar Token" komutu.
  - SonarQube Cloud kullanılıyorsa `sonar.mcpServer.env.SONARQUBE_ORG`.
  - Repo `.gitignore`'u `.qualityagent/` dizinini **yok saymamalı**. SonarQube for IDE
    `.gitignore`'lu dosyaları sessizce atlar; QualityAgent bu klasörü `.git/info/exclude` ile gizler.

```bash
./scripts/install.sh            # qualityagent, qa-hook ve qa-spike'ı ~/.cargo/bin'e kurar
qualityagent doctor             # kurulumu kontrol et
```

VS Code eklentisi:

```bash
cd extensions/vscode-qualityagent && npm install && npm run compile   # F5 ile Extension Host'ta çalıştır
```

### Phase 0 (go/no-go), üretimden önce

```bash
qa-spike ports                                  # SonarQube for IDE köprüsü hangi portta?
qa-spike tools                                  # analyze_file_list mevcut mu?
qa-spike analyze src/app.js                     # ham çıktı → spike-out/
qa-spike worktree-matrix . src/known-issue.js   # candidate worktree dosyaları analiz ediliyor mu?
qa-spike buffer-test src/app.js                 # disk mi, IDE buffer'ı mı?
```

`spike-out/*.raw.json` dosyalarındaki gerçek çıktı, normalizer testlerine fixture olarak eklenmelidir.
IDE olmadan MCP sunucusu ile hat denemesi için `tools/qa-spike/fake-ide-bridge.py 64120 ide.log`
kullanılabilir. Bu, köprü sözleşmesini taklit eden sahte bir köprüdür; gerçek analiz yapmaz.
Sonuçlar: [`docs/phase0-results.md`](docs/phase0-results.md).

## Kullanım

### Claude Code (Strict)

```bash
qa-hook install claude-code .        # .claude/settings.json'a hook'ları ekler (mevcutları korur)
qualityagent serve &                 # ya da hook ilk çağrıda kendisi başlatır
qualityagent session start . --adapter claude-code
cd <yazdırılan candidate dizini> && claude
```

Agent turu bitirdiğinde `Stop` hook'u gate'i çalıştırır:
- Yeni bulgu varsa `{"decision":"block","reason":"…"}` döner ve agent aynı oturumda düzeltir.
- PASS olunca değişiklik ana workspace'e aktarılır.

### GitHub Copilot (Assisted)

```bash
qa-hook install copilot .            # .github/hooks/qualityagent.json
```

Copilot açık workspace'e yazar. İlk olayda snapshot alınır; `Stop` olayında gate çalışır. BLOCK
olursa değişiklik geri alınır ve patch olarak saklanır.

### Şirket LLM'i (herhangi bir OpenAI-compatible istemci)

```bash
export COMPANY_LLM_API_KEY=...
qualityagent serve --gateway-upstream https://llm.sirket.local/v1 \
                   --gateway-key-env COMPANY_LLM_API_KEY --gateway-workspace "$PWD"
# İstemcide baseURL: http://127.0.0.1:8787/v1   (isteğe bağlı başlık: x-qualityagent-cwd)
```

Gateway nasıl davranır:
- Tool çağrısı içeren cevaplar istemciye aynen iletilir.
- **Final** cevap (tool çağrısı yok ya da `attempt_completion`) tutulur ve gate çalıştırılır.
  Bulgu varsa feedback aynı konuşmaya eklenip model yeniden çağrılır.
- Streaming istemcilere beklerken SSE keep-alive gönderilir.
- `tools` göndermeyen sohbet istekleri doğrudan geçer.

### Managed Runtime (Strict, istemci gerekmez)

```bash
qualityagent serve --runtime-llm https://llm.sirket.local/v1 --runtime-model <model> --gateway-key-env COMPANY_LLM_API_KEY
qualityagent run "fatura modülüne KDV hesaplaması ekle" --path .
```

QualityAgent kendi agent döngüsünü çalıştırır:
- Araçlar: `read_file`, `write_file`, `edit_file`, `list_dir`, `search`. Yalnızca candidate
  worktree'ye yazabilirler; `..`, mutlak yol, `.git` ve symlink kaçışı engellenir.
- Tur bittiğinde gate çalışır; bulgular aynı konuşmaya eklenir.
- PASS olunca değişiklik ana workspace'e aktarılır.
- Konuşma dökümü `.qualityagent/sessions/<id>/transcript.json` dosyasına yazılır.
- VS Code'da: "QualityAgent: Run Managed Agent". IntelliJ'de: Tools → QualityAgent →
  Run Managed Agent.

### IntelliJ

```bash
cd extensions/intellij-qualityagent && ./gradlew buildPlugin   # build/distributions/*.zip → Settings › Plugins › Install from Disk
```

### CLI

```text
qualityagent status | session list | session show <id>
qualityagent validate <id>                     # elle doğrulama (döngü ilerlemez)
qualityagent promote <id>                      # PASS almış worktree oturumu
qualityagent promote <id> --override --justification "…"   # policy izin veriyorsa; audit'e yazılır
qualityagent run "<görev>" [--path .]               # Managed Runtime
qualityagent cancel <id> | cleanup <id> | stop
qualityagent schema --out schemas
```

## Güvenlik ve dayanıklılık

- Daemon yalnızca `127.0.0.1`'e bağlanır. Her istek `~/.qualityagent/runtime.json` dosyasındaki
  (izin 0600) rastgele token ile yapılır. Token'lar asla config'e ya da argümanlara yazılmaz;
  yalnızca ortam değişkenlerinden okunur.
- Gate fail-closed çalışır:
  - provider yok ya da sağlıksız, analiz eksik, çıktı tanınmıyor, analiz sırasında dosya
    değişmiş, kaydedilmemiş buffer var veya baseline yok → `UNKNOWN`. Bu sonuç promotion'a
    izin vermez.
- Hook Core'a ulaşamazsa agent'ı bloklamaz (sonsuz döngü olmasın diye). Bunun yerine bir
  "doğrulanmadı" işareti bırakır; Core açılınca oturum `INTERRUPTED` olur ve promote edilmez.
- Agent'ın "düzelttim" beyanı kanıt sayılmaz; her tur yeniden analiz edilir. Kurallar bastırılamaz.
- Kullanıcının oturum öncesindeki değişiklikleri snapshot'a dahildir ve geri alınmaz. Oturum
  sırasında kullanıcının da düzenlediği dosyalar için otomatik revert yapılmaz; oturum
  `CONFLICTED` olur.

## Test

```bash
cargo test --workspace          # birim + uçtan uca kabul testleri (gerçek git repoları, pattern provider)
cargo clippy --workspace --all-targets
```

Kabul testleri (MVP §18) `core/crates/qa-orchestrator/src/tests.rs` içindedir:
- AT-03: provider yok → fail-closed
- AT-04: temiz değişiklik → promote
- AT-05/06: aynı oturumda düzeltme
- AT-08: loop limiti
- AT-09/10: baseline policy'leri
- AT-12/22: dirty buffer ve tekrar eden event
- AT-15/16: recovery
- AT-17/18: Copilot snapshot-revert ve conflict
- Bunlara ek olarak: override, iptal, aynı worktree'de sonraki prompt
