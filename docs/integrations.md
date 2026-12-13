# Entegrasyonlar

> Her coding agent'ın QualityAgent'a nasıl bağlandığı, hangi izolasyon ve enforcement modunda
> çalıştığı ve geri bildirimin agent'a nasıl ulaştığı. Tel düzeyindeki sözleşmeler
> [integration-contracts.md](integration-contracts.md) içinde.

**İçindekiler**

1. [Enforcement modları](#1-enforcement-modları)
2. [Yetenek matrisi](#2-yetenek-matrisi)
3. [Claude Code ve GitHub Copilot (hook'lar)](#3-claude-code-ve-github-copilot-hooklar)
4. [Local / şirket LLM'i (LLM Gateway)](#4-local--şirket-llmi-llm-gateway)
5. [Managed Runtime](#5-managed-runtime)
   - [5a. MCP sunucusu](#5a-mcp-sunucusu-bütün-agentlar-danışma)
   - [5b. ACP agent'ları](#5b-acp-agentları-zed-jetbrains-neovim)
6. [IDE eklentileri](#6-ide-eklentileri)
7. [Gate anahtarı: agent seçimi ve ON/OFF](#7-gate-anahtarı-agent-seçimi-ve-onoff)
8. [Doğrulanmış ortamlar](#8-doğrulanmış-ortamlar)

---

## 1. Enforcement modları

| Mod | Ne garanti eder | Gereken |
|---|---|---|
| **Strict** | Doğrulanmamış hiçbir değişiklik ana çalışma alanına **yazılmaz** | Stop yakalama, aynı oturuma geri bildirim, candidate worktree'ye yönlendirme |
| **Assisted** | Değişiklik ana çalışma alanına yazılır; BLOCK olursa **geri alınır** ve patch saklanır | Stop yakalama, aynı oturuma geri bildirim |
| **Advisory** | Bulgular gösterilir; engelleme yok | — |

Etkin mod, istenen mod ile adapter'ın bildirdiği yeteneklerin kesişimidir
(`qa_policy::resolve_mode`). Strict istenir ama adapter bunu desteklemezse mod açıkça düşürülür
ve eksik yetenekler `SessionView.mode.missingForStrict` alanında listelenir. Mod hiçbir zaman
sessizce yükseltilmez ([ADR-0003](adr/0003-isolation-and-modes.md)).

```mermaid
flowchart LR
    R["İstenen mod<br/>(policy)"] --> M{"resolve_mode"}
    C["Adapter yetenekleri"] --> M
    I["İzolasyon<br/>worktree / snapshot"] --> M
    M --> E["Etkin mod<br/>+ missingForStrict"]
```

## 2. Yetenek matrisi

Kaynak: `core/crates/qa-orchestrator/src/adapters.rs`

| Yetenek | Claude Code | Copilot (VS Code) | Copilot CLI | Cursor ⚠ | LLM Gateway | Managed Runtime |
|---|:-:|:-:|:-:|:-:|:-:|:-:|
| Oturum olayları | ✅ | ✅ | ✅ | ✅ | ✅ (heuristik) | ✅ |
| Prompt olayları | ✅ | ✅ | — | ✅ | — | ✅ |
| Araç öncesi yakalama | ✅ | ✅ | — | — | — | ✅ |
| Araç sonrası olaylar | ✅ | ✅ | — | ✅ | — | ✅ |
| **Stop yakalama** | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Candidate worktree'ye yönlendirme** | ✅ | — | — | — | — | ✅ |
| **Aynı oturuma geri bildirim** | ✅ | ✅ | ✅ | ✅ (`followup_message`) | ✅ | ✅ |
| Araç izin kontrolü | ✅ | ✅ | — | — | — | ✅ |
| **Ulaşılabilir en yüksek mod** | **Strict** | Assisted | Assisted | Assisted | Assisted | **Strict** |

## 3. Claude Code ve GitHub Copilot (hook'lar)

Claude Code ve GitHub Copilot aynı hook modelini paylaşır: agent yaşam döngüsü olaylarında bir
komut çalıştırır, stdin'den JSON verir ve cevaba göre davranır. QualityAgent'ın tek bir hook
ikilisi (`qa-hook`) üç hedefi de karşılar.

| Hedef | Kurulum | Yazılan dosya | Adapter kimliği |
|---|---|---|---|
| Claude Code (chat paneli + CLI) | `qa-hook install claude-code <repo>` | `.claude/settings.json` | `claude-code` |
| Copilot (VS Code agent modu) | `qa-hook install copilot <repo>` | `.github/hooks/qualityagent.json` | `copilot-vscode` |
| Copilot CLI | `qa-hook install copilot-cli <repo>` | `.github/hooks/qualityagent-copilot-cli.json` | `copilot-cli` |

VS Code panelinde agent seçip gate'i açmak bu kurulumu otomatik yapar. Kurulum:

- Mevcut hook'ları korur; yalnızca QualityAgent girdilerini ekler ya da günceller.
- `qa-hook`'un **mutlak yolunu** yazar; agent'ın `PATH`'ine bağımlı kalmaz.
- Hook dosyasını `.git/info/exclude`'a ekler; dosya commit'lere ve promote diff'ine girmez.

```mermaid
sequenceDiagram
    autonumber
    participant A as Agent (Claude / Copilot)
    participant H as qa-hook
    participant S as gate.json
    participant C as Core

    A->>H: SessionStart
    H->>S: gate bu agent için açık mı?
    alt kapalı ya da başka agent seçili
        H-->>A: {} (hiçbir şey yapma)
    else açık
        H->>C: coding-agent.session-started
        C-->>H: oturum (worktree ya da snapshot)
        H-->>A: {}
    end
    A->>H: PreToolUse (Write src/a.js)
    H->>C: coding-agent.tool-pre
    C-->>H: allow / deny (worktree dışına yazma)
    A->>H: Stop
    H->>C: coding-agent.turn-completed
    C-->>H: continue + görev ya da allow
    H-->>A: {"decision":"block","reason":…} ya da {"systemMessage":…}
```

**Strict (worktree) akışı, Claude Code:** Oturum bir candidate worktree ile açılır. Claude bu
dizinde başlatılır (VS Code'da worktree multi-root olarak eklenir; CLI'da
`cd <candidate> && claude`). Claude'un ayarları candidate'a kopyalandığı için hook'lar orada da
çalışır. PASS sonrası diff ana çalışma alanına uygulanır.

**Assisted (snapshot) akışı:** Hook'tan gelen ilk olayda Core oturumu otomatik açar ve snapshot
alır. Agent açık çalışma alanına yazar. BLOCK olursa değişiklik geri alınır.

**Güvenlik ağı:** Core'a ulaşılamazsa hook agent'ı kilitlemez (sonsuz döngü riskine karşı). Bunun
yerine bir `pending` işareti bırakır ve kullanıcıya "doğrulanmadı" mesajı gösterir. Core açılınca
oturum `INTERRUPTED` olur ve promote edilmez.

### Cursor (⚠ doğrulanmadı)

```bash
qa-hook install cursor .        # .cursor/hooks.json: beforeSubmitPrompt, afterFileEdit, stop
```

Cursor açık çalışma alanına yazar; en fazla **Assisted** olur (snapshot-revert). `stop` hook'u
engelleyemez: gate FAIL verirse bulgular `followup_message` ile aynı sohbete yeni bir mesaj olarak
gönderilir ve agent düzeltme turuna girer; tur sınırı aşılırsa değişiklik geri alınır ve patch
saklanır. Daemon'a ulaşılamazsa değişiklik doğrulanmamış kalır (`pending`).

> Bu adapter, Cursor'ın resmî hook belgesine karşı doğrulanmadı: Cursor belge adresleri farklı bir alan
> adına yönleniyor ve sözleşme (alan adları, `loop_count`, `followup_message`) topluluk kaynaklarından
> alındı. Forum raporlarına göre `followup_message` bazı sürümlerde ve Windows'ta çalışmıyor. Gerçek
> Cursor kurulumunda doğrulanana kadar [MCP aracı](#5a-mcp-sunucusu-bütün-agentlar-danışma) ve CI gate'i
> ile birlikte kullanın.

## 4. Local / şirket LLM'i (LLM Gateway)

Continue, Cline, Roo, Aider gibi istemcilerin hook API'si yoktur. Bu istemciler için kalite kapısı
**API katmanına** konur: istemci, şirket LLM'i yerine QualityAgent'ın OpenAI-compatible
gateway'ine bağlanır ([ADR-0005](adr/0005-llm-gateway.md)).

```mermaid
sequenceDiagram
    autonumber
    participant Cl as İstemci (Continue / Cline)
    participant GW as LLM Gateway :8787
    participant U as Şirket LLM'i
    participant C as Core

    Cl->>GW: chat/completions (tools)
    GW->>U: aynen ilet
    U-->>GW: tool_calls (write_file calc.js)
    GW-->>Cl: aynen ilet
    Cl->>Cl: dosyayı yazar
    Cl->>GW: chat/completions (tool sonucu)
    GW->>U: ilet
    U-->>GW: final cevap ("Bitti")
    Note over GW: Final cevap tutulur,<br/>istemciye gönderilmez
    GW->>C: turn-completed
    C-->>GW: FAIL + görev
    GW->>U: konuşma + [user: görev]
    U-->>GW: tool_calls (düzeltme)
    GW-->>Cl: düzeltme aracı
    Cl->>GW: tool sonucu
    GW->>U: ilet
    U-->>GW: final cevap
    GW->>C: turn-completed
    C-->>GW: PASS
    GW-->>Cl: final cevap + "[QualityAgent] PASS"
```

| Konu | Davranış |
|---|---|
| Final cevabın tespiti | `auto` profil: istekte `attempt_completion` aracı varsa o, yoksa "tool çağrısı yok" |
| Geri bildirim enjeksiyonu | `no-tool-calls`: `assistant(final)` + `user(görev)`; `attempt-completion`: `tool(görev)` |
| İstemci geçmişi | İstemcinin bilmediği enjekte mesajlar sonraki isteklerde aynı konuma yeniden eklenir |
| Streaming | Upstream non-stream çağrılır; beklerken SSE keep-alive yorumları gönderilir |
| Araçsız sohbet istekleri | Doğrudan geçer; yalnızca promotion gate geçerlidir |
| Workspace | `x-qualityagent-cwd` başlığı ya da `--gateway-workspace` |
| Upstream anahtarı | OS anahtar zincirindeki `QUALITYAGENT_LLM_API_KEY` ya da istemcinin `Authorization` başlığı |

**VS Code panelinden kurulum:** **Local LLM** seçilir, sunucu URL'si (ör.
`http://localhost:11434/v1`) ve isteğe bağlı API anahtarı girilir, gate açılır. Panel daemon'ı
gateway ile yeniden başlatır ve istemciye girilecek adresi (`http://127.0.0.1:8787/v1`)
kopyalama düğmesiyle gösterir.

## 5. Managed Runtime

Kurumun bir coding agent'ı yoksa ya da tam Strict mod isteniyorsa QualityAgent kendi agent
döngüsünü çalıştırabilir.

```bash
qualityagent serve --runtime-llm https://llm.sirket.local/v1 --runtime-model <model> \
                   --gateway-key-env COMPANY_LLM_API_KEY
qualityagent run "fatura modülüne KDV hesaplaması ekle" --path .
```

- Araçlar: `read_file`, `write_file`, `edit_file`, `list_dir`, `search` ve izinli komut varsa
  `run_command`.
- Araçlar yalnızca candidate worktree'ye erişebilir. `..`, mutlak yol, `.git` ve symlink
  kaçışları engellenir.
- **Araç izinleri** policy'nin `runtimePermissions` bloğundan gelir (bkz.
  [configuration.md](configuration.md#runtimepermissions)): sunulan araçlar, yazılabilir yollar,
  okunamayan secret dosyaları ve izinli komutlar. Kurum policy'si bloğu kilitleyebilir. Reddedilen
  her çağrı agent'a hata olarak döner ve audit'e `managed-runtime.tool-denied` olayı olarak yazılır.
- Konuşma dökümü `.qualityagent/sessions/<id>/transcript.json` dosyasına yazılır.
- VS Code: "QualityAgent: Run Managed Agent". IntelliJ: Tools → QualityAgent → Run Managed Agent.

## 5a. MCP sunucusu (bütün agent'lar, danışma)

`qualityagent mcp` stdio üzerinden bir MCP sunucusu çalıştırır. MCP destekleyen her agent (Claude
Code, Cursor, Windsurf, Codex, Zed, Copilot agent mode…) aynı doğrulayıcıları ve aynı policy'yi
kendisi çağırabilir.

| Araç | Ne yapar |
|---|---|
| `check_changes` | Değişiklikleri (varsayılan: commit edilmemiş değişiklikler; `base` ile bir dal) secret taraması, SAST, SCA ve deponun build/test doğrulayıcılarından geçirir. PASS / FAIL / UNKNOWN, engelleyen bulgular ve düzeltme ipuçları döner. Yalnızca değişikliğin getirdiği sorunlar raporlanır |
| `gate_status` | IDE gate'i açıksa bu deponun son oturum kararı |
| `effective_policy` | Etkin policy ve kurumun kilitlediği alanlar |
| `quality_metrics` | Yakalama ve otomatik düzeltme oranı, en sık kurallar |

Sunucu, agent'a "bitirmeden önce `check_changes` çağır; FAIL ise düzelt ve tekrar çağır; bulguyu
bastırma, istisna ya da waiver ekleme" talimatını verir.

> **Danışma düzeyindedir.** Agent aracı çağırmayabilir ya da sonucu yok sayabilir. Zorlama, hook'lu
> entegrasyonlarla (Strict / Assisted) ve [CI gate'iyle](ci.md) yapılır. MCP aracı aynı hattı
> kullandığından agent, CI'da engellenecek sorunu önceden görür ve düzeltir.

```bash
claude mcp add qualityagent -- qualityagent mcp           # Claude Code
```

```json
// Cursor: .cursor/mcp.json · VS Code: .vscode/mcp.json ("servers" anahtarı) · Windsurf: ~/.codeium/windsurf/mcp_config.json
{ "mcpServers": { "qualityagent": { "command": "qualityagent", "args": ["mcp"] } } }
```

```toml
# Codex: ~/.codex/config.toml
[mcp_servers.qualityagent]
command = "qualityagent"
args = ["mcp"]
```

`qualityagent mcp --provider auto|secrets|sast|sca` doğrulayıcıları seçer (varsayılan `auto`: secret
taraması her zaman, SAST ve SCA motor kuruluysa). SonarQube for IDE bir IDE oturumu gerektirdiğinden
MCP aracında çalışmaz; IDE gate'i açıkken `gate_status` onun kararını da gösterir.

## 5b. ACP agent'ları (Zed, JetBrains, Neovim…)

[Agent Client Protocol](https://agentclientprotocol.com) destekleyen editörler agent'ı bir alt
süreç olarak başlatır. `qualityagent acp` bu agent'ın önüne konan bir proxy'dir: editör proxy'yi
agent olarak başlatır, proxy de gerçek agent'ı.

```jsonc
// Zed settings.json
"agent_servers": {
  "Gemini (QualityAgent)": {
    "command": "qualityagent",
    "args": ["acp", "--", "gemini", "--experimental-acp"]
  }
}
```

- Daemon çalışıyor olmalıdır (`qualityagent serve`). Ulaşılamazsa tur editöre "doğrulanmadı"
  uyarısıyla döner.
- Her `session/prompt` bir QualityAgent oturumu açar; agent'ın `fs/write_text_file` istekleri
  değişen dosya olarak bildirilir.
- Tur `end_turn` ile bitince gate çalışır. FAIL olursa yanıt editöre iletilmez: bulgular editörde
  agent mesajı olarak görünür ve agent'a **aynı ACP oturumunda** yeni bir prompt olarak gönderilir.
  Gate geçince ya da döngü sınırı aşılınca editör özgün yanıtı alır.
- Agent açık çalışma alanına yazar; mod en fazla **Assisted** olur (snapshot-revert).
- Gate anahtarında `agent: acp` yalnızca ACP proxy'sini gate'ten geçirir.

> ACP proxy'si sahte bir ACP agent'ıyla uçtan uca test edildi; gerçek bir editör ve agent ile
> henüz denenmedi (bkz. owner-actions).

## 6. IDE eklentileri

### VS Code

```mermaid
flowchart TB
    subgraph ext["vscode-qualityagent"]
        panel["GatePanel (webview)<br/>3 agent kartı · ON/OFF · Local LLM ayarı ·<br/>durum · son kontrol ve bulgular"]
        dm["DaemonManager<br/>başlat · eski binary'yi yenile · gateway argümanları"]
        logic["logic.ts<br/>gate.json · hook hedefleri · serve argümanları"]
        sync["Buffer senkronu<br/>/v1/ide/sync (250 ms)"]
        ann["Dosya tanıtımı<br/>/v1/ide/open-requests (1 sn)"]
        diag["Diagnostics<br/>bulgular editörde"]
        sb["Durum çubuğu<br/>QA: on · Claude"]
    end
    panel --> logic --> dm
    panel -- "qa-hook install" --> hooks["Agent hook dosyaları"]
    logic --> gj[("gate.json")]
```

| Bileşen | Görev |
|---|---|
| **Panel** | Agent seçimi, gate anahtarı, Local LLM ayarları, kurulum eksikleri için tek tık çözümler (git init, çalışma alanı güveni, SonarQube for IDE kurulumu, Sonar token'ı) |
| **DaemonManager** | Daemon'ı başlatır; ikili güncellendiyse ya da gateway ayarı değiştiyse yeniden başlatır |
| **Buffer senkronu** | Sonar'ın analiz ettiği buffer'ın diskteki dosyayla aynı olduğunu onaylar |
| **Dosya tanıtımı** | Sonar'ın henüz bilmediği dosyaları arka planda açar |
| **Diagnostics** | Engelleyen bulguları editörde gösterir |
| **Komutlar** | Start Session, Validate Now, Promote, Override, Cancel, Install Hooks, Set Sonar Token, Run Doctor, Run Managed Agent |

### IntelliJ

Kotlin eklentisi aynı `/v1` API'sini kullanır. **QualityAgent** tool window'unda iki sekme vardır:

| Sekme | İçerik |
|---|---|
| **Gate** | VS Code paneliyle aynı basit arayüz: agent seçimi (Copilot / Claude / Local LLM), Quality Gate anahtarı, Local LLM adresi ve anahtarı (IDE parola deposunda), doğrulayıcı durumları, son kontrolün doğrulayıcıya göre gruplu bulguları |
| **Sessions** | Oturum listesi, karar ayrıntıları ve Start Session, Run Managed Agent, Validate, Promote, Cancel eylemleri |

Anahtar aynı `gate.json` dosyasına yazılır ve aynı `qa-hook install` hedeflerini kurar; bu yüzden
aynı depo iki IDE'de de aynı biçimde korunur. Saf mantık (`GateLogic.kt`) VS Code'daki
`logic.ts` ile aynı davranışı uygular ve `./gradlew unitTest` ile test edilir. Ayrıca durum
çubuğu, Tools menüsü, buffer senkronu ve dosya tanıtımı bulunur.

## 7. Gate anahtarı: agent seçimi ve ON/OFF

Panelin seçimi `<repo>/.qualityagent/gate.json` dosyasına yazılır:

```json
{ "enabled": true, "agent": "claude" }
```

| `agent` | Gate uygulanan adapter'lar |
|---|---|
| `copilot` | `copilot-vscode`, `copilot-cli` |
| `claude` | `claude-code` |
| `local-llm` | `llm-gateway` |

- `enabled: false` iken hiçbir olay Core'a gitmez ve oturum açılmaz. Hook'lar kurulu kalır ama
  devre dışıdır.
- Dosya yoksa davranış öncekiyle aynıdır: gate tüm adapter'lar için açıktır (CLI ve CI
  kullanımında geriye dönük uyumluluk).
- Kontrol iki yerde yapılır: `qa-hook` (daemon'a hiç bağlanmadan) ve Core
  (`Orchestrator::handle_event`, gateway olayları dahil).
- Dosya, çalışma dizininden yukarı doğru aranır; candidate worktree'ler ana deponun anahtarını
  bulur.

## 8. Doğrulanmış ortamlar

Phase 0 ve sonraki uçtan uca testlerde gerçek araçlarla doğrulananlar
([phase0-results.md](phase0-results.md)):

| Bileşen | Sürüm | Sonuç |
|---|---|---|
| VS Code | 1.143 | ✅ |
| SonarQube for IDE (VS Code) | 6.5.0 | ✅ yerel ve connected mode |
| SonarQube for IDE (IntelliJ) | — | ✅ |
| SonarQube MCP Server | 1.34.0.5518 (Java 21) | ✅ |
| Claude Code | chat paneli + CLI | ✅ Strict ve Assisted, FAIL → düzeltme → PASS → PROMOTED |
| GitHub Copilot | VS Code agent modu | ✅ FAIL → düzeltme → PASS → PROMOTED |
| GitHub Copilot CLI | hook hedefi | 🟡 kurulum ve sözleşme testleri geçiyor; gerçek CLI ile uçtan uca test bekliyor |
| Continue | CLI 1.5.47, VS Code 2.0.0 | ✅ gateway üzerinden |
| Cline | CLI 3.0.76, VS Code 4.1.28 | ✅ gateway üzerinden |
| OpenAI Python SDK | 3.66, stream ve non-stream | ✅ |
