# Mimari

> Bu belge QualityAgent'ın bileşenlerini, aralarındaki sınırları ve veri akışını anlatır.
> Doğrulama hattının ayrıntıları [quality-loop.md](quality-loop.md) içinde, API ve hook
> sözleşmeleri [integration-contracts.md](integration-contracts.md) içinde, kararların gerekçeleri
> [adr/](adr/) altında.

**İçindekiler**

1. [Tasarım ilkeleri](#1-tasarım-ilkeleri)
2. [Sistem bağlamı (C4 seviye 1)](#2-sistem-bağlamı-c4-seviye-1)
3. [Konteynerler (C4 seviye 2)](#3-konteynerler-c4-seviye-2)
4. [Core bileşenleri (C4 seviye 3)](#4-core-bileşenleri-c4-seviye-3)
5. [Crate bağımlılık grafiği](#5-crate-bağımlılık-grafiği)
6. [Bir değişikliğin yolculuğu](#6-bir-değişikliğin-yolculuğu)
7. [Sonar entegrasyonu](#7-sonar-entegrasyonu)
8. [Durum ve kalıcılık](#8-durum-ve-kalıcılık)
9. [Çalışma zamanı süreçleri](#9-çalışma-zamanı-süreçleri)
10. [Dağıtım modelleri](#10-dağıtım-modelleri)
11. [MVP → platform eşlemesi](#11-mvp--platform-eşlemesi)
12. [Genişleme noktaları](#12-genişleme-noktaları)

---

## 1. Tasarım ilkeleri

| İlke | Sonuç |
|---|---|
| **Bağımsız doğrulama** | Coding agent kendi kodunu onaylayamaz. Nihai kararı yalnızca deterministik analiz araçlarının çıktısıyla çalışan Quality Gate verir. Agent'ın "düzelttim" demesi kanıt sayılmaz. |
| **Fail-closed** | Kanıt eksikse sonuç `UNKNOWN` olur ve promotion yapılmaz. Hiçbir hata yolu sessizce PASS'e dönüşmez. |
| **Yeni borç ve eski borç ayrı** | Varsayılan policy `ZERO_NEW_ISSUES`: değişiklikten önce var olan bulgular engellemez. |
| **Agent'tan bağımsızlık** | Core agent'ları tanımaz; yalnızca normalize edilmiş yaşam döngüsü olaylarını (`EventEnvelope`) ve adapter yetenek bildirimlerini bilir. |
| **Yetenek pazarlığı** | Strict mod, adapter gerçekten Stop yakalama, aynı oturuma geri bildirim ve ayrı çalışma alanı desteklediğinde açılır. Desteklemiyorsa mod açıkça Assisted'a düşer. |
| **Yerel öncelikli** | Kod ve analiz geliştirici makinesinde kalır. Daemon yalnızca loopback'e bağlanır. |
| **Modüler monolit** | Platform modülleri ayrı crate'lerdir ama tek süreçte çalışır: dağıtık sistem karmaşıklığı olmadan net sınırlar ([ADR-0001](adr/0001-rust-core-modular-monolith.md)). |
| **Sözleşme önce** | Tüm DTO'lar `serde` + `schemars` ile tanımlanır ve `schemas/` altına JSON Schema olarak üretilir. |

## 2. Sistem bağlamı (C4 seviye 1)

```mermaid
flowchart TB
    dev(["👤 Geliştirici"])
    admin(["👤 Platform / güvenlik ekibi<br/>(enterprise, planlı)"])

    qa["<b>QualityAgent</b><br/>AI kodunu bağımsız analizle doğrular,<br/>agent'a düzelttirir, yalnızca<br/>PASS alan değişikliği kabul eder"]

    agents["AI coding agent'lar<br/>Claude Code · GitHub Copilot ·<br/>Continue · Cline · Managed Runtime"]
    ide["IDE<br/>VS Code · IntelliJ"]
    sonar["SonarQube for IDE<br/>+ SonarQube MCP Server"]
    git[("Git deposu")]
    llm["Şirket / yerel LLM<br/>OpenAI-compatible"]
    sqs["SonarQube Server / Cloud<br/>(connected mode, isteğe bağlı)"]

    dev -- "prompt, onay, panel" --> ide
    dev -- prompt --> agents
    agents -- "yaşam döngüsü olayları (hook / gateway)" --> qa
    qa -- "FAIL bulguları, düzeltme görevi" --> agents
    qa -- "analiz isteği" --> sonar
    sonar -. "kural seti, issue durumu" .- sqs
    qa -- "worktree, snapshot, promote, revert" --> git
    qa -- "proxy (LLM Gateway)" --> llm
    ide -- "panel, buffer senkronu, bulgular" --> qa
    admin -. "policy, audit (Faz 7)" .-> qa
```

## 3. Konteynerler (C4 seviye 2)

```mermaid
flowchart LR
    subgraph dev["Geliştirici makinesi"]
        direction TB
        subgraph ide["IDE süreçleri"]
            vsx["<b>VS Code eklentisi</b><br/>TypeScript<br/>Panel · durum çubuğu ·<br/>diagnostics · buffer sync"]
            ijx["<b>IntelliJ eklentisi</b><br/>Kotlin<br/>Tool window · durum"]
            slint["<b>SonarQube for IDE</b><br/>yerel analiz motoru<br/>HTTP köprüsü :64120–64130"]
        end

        hook["<b>qa-hook</b><br/>Rust, kısa ömürlü<br/>Agent hook'u → /v1"]

        subgraph daemon["qualityagent daemon (Rust, tek süreç)"]
            api["<b>Core API</b><br/>axum · 127.0.0.1:dinamik<br/>Bearer token"]
            gw["<b>LLM Gateway</b><br/>127.0.0.1:8787"]
            orch["<b>Orchestrator</b>"]
            rt["<b>Managed Runtime</b>"]
            db[("<b>SQLite</b><br/>~/.qualityagent/<br/>qualityagent.db")]
        end

        mcp["<b>SonarQube MCP Server</b><br/>Java 21 / Docker<br/>stdio MCP"]
        cli["<b>qualityagent CLI</b>"]
        agent["Coding agent<br/>(Claude Code, Copilot, …)"]
        client["OpenAI-compatible<br/>istemci"]
    end
    llm["Şirket LLM'i"]

    agent -- "stdin JSON hook" --> hook -- "HTTP /v1/adapter-events" --> api
    client -- "HTTP /v1/chat/completions" --> gw -- upstream --> llm
    gw -- "in-process GateClient" --> orch
    vsx -- "HTTP /v1" --> api
    ijx -- "HTTP /v1" --> api
    cli -- "HTTP /v1" --> api
    api --> orch
    rt --> orch
    orch --> db
    orch -- "stdio MCP (rmcp)" --> mcp -- "HTTP analyze_file_list" --> slint
```

| Konteyner | Teknoloji | Sorumluluk | Ömür |
|---|---|---|---|
| `qualityagent` daemon | Rust, tokio, axum | Core API, orchestrator, gateway, runtime, audit | Uzun ömürlü; ilk hook'ta ya da eklentiyle başlar |
| `qa-hook` | Rust | Agent hook JSON'unu `AdapterEventRequest`'e çevirir, cevabı agent'ın beklediği biçime döndürür | Her hook çağrısında birkaç ms |
| VS Code eklentisi | TypeScript | Agent seçimi + gate anahtarı, daemon yönetimi, durum, bulgu diagnostics, buffer/disk senkronu | IDE ile |
| IntelliJ eklentisi | Kotlin | Tool window, durum, buffer senkronu, Managed Runtime | IDE ile |
| SonarQube MCP Server | Java 21 / Docker | Resmi MCP arayüzü; `analyze_file_list` aracını sağlar | Sonar provider tarafından IDE portu başına başlatılır |
| SonarQube for IDE | IDE eklentisi | Gerçek analiz; açık editör buffer'ını okur | IDE ile |
| SQLite | rusqlite | Oturumlar, olaylar, analizler, kararlar, baseline cache'i | Kalıcı |

## 4. Core bileşenleri (C4 seviye 3)

```mermaid
flowchart TB
    subgraph adapters["Giriş adapter'ları"]
        hookA["adapters/hooks<br/>qa-hook"]
        gwA["adapters/llm-gateway"]
        rtA["qa-agent-runtime"]
        ideA["IDE / CLI"]
    end

    subgraph core["QualityAgent Core"]
        ipc["qa-ipc<br/>DTO · runtime.json · secrets · gate switch"]
        orch["qa-orchestrator<br/>event işleme · doğrulama hattı ·<br/>promotion · recovery"]
        sess["qa-session<br/>durum makinesi"]
        pol["qa-policy<br/>katmanlar · mod çözümleme"]
        ws["qa-workspace<br/>change set · hash · worktree ·<br/>snapshot-revert · promotion"]
        prov["qa-provider<br/>AnalyzerProvider SPI · registry"]
        find["qa-findings<br/>parmak izi · baseline karşılaştırma"]
        gate["qa-gate<br/>PASS / FAIL / UNKNOWN / WAIVED"]
        rem["qa-remediation<br/>döngü kararı · görev metni"]
        aud["qa-audit<br/>SQLite store"]
        dom["qa-domain<br/>sözleşmeler"]
    end

    sonar["providers/sonar-ide-bridge"]

    hookA --> ipc
    gwA --> orch
    rtA --> orch
    ideA --> ipc
    ipc --> orch
    orch --> sess & pol & ws & prov & find & gate & rem & aud
    prov --> sonar
```

| Crate | Ne yapar | Önemli tipler / fonksiyonlar |
|---|---|---|
| `qa-domain` | Tüm sözleşmeler; başka crate'e bağımlı değil | `EventEnvelope`, `QualitySession`, `Finding`, `GateDecision`, `RemediationTask`, `AdapterCapabilities`, `AgentManifest` |
| `qa-policy` | Katmanlı policy (user < repository, enterprise kilitli alanlar), etkin modu çözümler | `resolve_mode`, `PolicyLayer`, `ProjectConfig` |
| `qa-session` | 13 durumlu makine, repair sayacı, geçiş kuralları | `can_transition`, `SessionMachine` |
| `qa-workspace` | Git change set (geçici index ile), içerik hash'i, candidate worktree, snapshot commit'i, güvenli promotion ve revert | `changed_files`, `snapshot_of`, `create_candidate_worktree`, `begin_snapshot_revert`, `promote_worktree`, `revert_session` |
| `qa-provider` | Analiz aracı SPI'ı ve kaydı; referans `PatternProvider` | `AnalyzerProvider`, `ProviderRegistry` |
| `qa-findings` | Bulgu parmak izi ve baseline ile karşılaştırma | `fingerprint`, `compare` |
| `qa-gate` | Kanıta dayalı karar; eksik kanıt `UNKNOWN` | `evaluate(GateInput)` |
| `qa-remediation` | Döngüye devam / limit / ilerleme yok kararı, agent'a görev metni | `decide`, `build_task`, `render_for_agent` |
| `qa-audit` | SQLite: oturumlar, idempotent olaylar, analizler, kararlar, baseline cache'i | `Store` |
| `qa-ipc` | `/v1` DTO'ları, `runtime.json` (0600), OS anahtar zinciri, `gate.json` anahtarı | `RuntimeInfo`, `secret`, `gate_switch::gate_applies` |
| `qa-orchestrator` | Control plane: event → oturum → doğrulama → döngü → promote/revert; çökme sonrası kurtarma | `Orchestrator::handle_event`, `validate`, `promote` |
| `qa-agent-runtime` | Managed Runtime: OpenAI-compatible LLM döngüsü, worktree'ye kilitli dosya araçları | `start`, `drive`, `LlmClient`, `Sandbox` |
| `qa-daemon` | `qualityagent` ikilisi: `serve`, CLI alt komutları, `doctor`, `schema` | — |

## 5. Crate bağımlılık grafiği

Bağımlılıklar tek yönlüdür: sözleşmeler en altta, control plane en üstte. Döngüsel bağımlılık
yoktur ve adapter'lar Core'un iç crate'lerine değil, `qa-ipc` ya da `qa-orchestrator`
yüzeyine bağlanır.

```mermaid
flowchart BT
    domain["qa-domain"]
    policy["qa-policy"] --> domain
    session["qa-session"] --> domain
    workspace["qa-workspace"] --> domain
    findings["qa-findings"] --> domain
    provider["qa-provider"] --> domain
    gate["qa-gate"] --> domain
    remediation["qa-remediation"] --> domain
    audit["qa-audit"] --> domain
    ipc["qa-ipc"] --> domain
    sonar["qa-provider-sonar"] --> provider
    sonar --> ipc
    orch["qa-orchestrator"] --> policy & session & workspace & findings & provider & gate & remediation & audit & ipc
    runtime["qa-agent-runtime"] --> orch
    gateway["qa-llm-gateway"] --> ipc
    hooks["qa-hook"] --> ipc
    daemon["qa-daemon"] --> orch & runtime & gateway & sonar
```

## 6. Bir değişikliğin yolculuğu

Aşağıdaki diyagram Claude Code ile bir FAIL → düzeltme → PASS döngüsünü gösterir. Copilot aynı
hook sözleşmesini kullanır; LLM Gateway akışı [integrations.md](integrations.md#4-local--şirket-llmi-llm-gateway)
içinde.

```mermaid
sequenceDiagram
    autonumber
    actor Dev as Geliştirici
    participant Ag as Claude Code
    participant H as qa-hook
    participant C as Core (orchestrator)
    participant W as qa-workspace
    participant S as Sonar provider
    participant IDE as SonarQube for IDE

    Dev->>Ag: "src/cipher.js oluştur…"
    Ag->>H: SessionStart / UserPromptSubmit
    H->>C: POST /v1/adapter-events
    C->>W: oturum aç (worktree ya da snapshot)
    Ag->>Ag: dosyaları yazar (PreToolUse / PostToolUse)
    Ag->>H: Stop
    H->>C: coding-agent.turn-completed
    C->>W: changed_files + içerik hash'i
    C->>S: analyze(candidate dosyaları)
    S->>IDE: analyze_file_list (MCP → köprü)
    IDE-->>S: bulgular (S1523 eval, S4790 MD5)
    S-->>C: AnalysisResult
    C->>C: baseline karşılaştırma → gate: FAIL
    C-->>H: directive: continue + görev metni
    H-->>Ag: {"decision":"block","reason":"…S1523…S4790…"}
    Ag->>Ag: aynı oturumda düzeltir
    Ag->>H: Stop
    H->>C: turn-completed (repair 1/5)
    C->>S: yeniden analiz
    S-->>C: yeni bulgu yok
    C->>C: gate: PASS
    C->>W: promote (git apply --check → apply)
    C-->>H: directive: allow + özet
    H-->>Ag: {"systemMessage":"QualityAgent: PASS"}
    Ag-->>Dev: doğrulanmış sonuç
```

## 7. Sonar entegrasyonu

QualityAgent kendi kural motorunu yazmaz. Analizi, geliştiricinin IDE'sinde zaten çalışan
**SonarQube for IDE** yapar; erişim, SonarSource'un resmi **SonarQube MCP Server**'ı üzerindendir.

```mermaid
flowchart LR
    prov["Sonar provider<br/>(qa-provider-sonar)"]
    subgraph pool["MCP istemci havuzu<br/>(IDE portu başına bir süreç)"]
        m1["MCP Server<br/>SONARQUBE_IDE_PORT=64120"]
        m2["MCP Server<br/>SONARQUBE_IDE_PORT=64121"]
    end
    subgraph w1["VS Code penceresi A"]
        b1["köprü :64120<br/>repo-a"]
    end
    subgraph w2["VS Code penceresi B"]
        b2["köprü :64121<br/>repo-b"]
    end

    prov -- "1. port keşfi<br/>GET /sonarlint/api/status" --> b1 & b2
    prov -- "2. dosyanın sahibi olan pencere<br/>(workspace → port cache)" --> m1
    m1 -- "3. analyze_file_list" --> b1
    m2 --> b2
```

- **Port keşfi:** Köprüler 64120–64130 aralığında yoklanır. Bir dosyanın hangi pencereye ait
  olduğu bulunur ve workspace → port eşlemesi cache'lenir. Cache'deki port artık yanıt vermiyorsa
  eşleme silinir, MCP istemcisi kapatılır ve keşif yeniden yapılır.
- **Buffer senkronu:** SonarQube for IDE diski değil, **açık editör buffer'ını** analiz eder
  (Phase 0 adım 1c). Bu yüzden provider analizden önce dosyanın disk hash'ini yayınlar ve IDE
  eklentisinin "buffer diskle aynı" onayını bekler. Onay gelmezse dosya analiz edilmemiş sayılır
  (UNKNOWN). Ayrıntılar: [integration-contracts.md §1](integration-contracts.md#1-yerel-core-api-v1).
- **Tanınmayan dosyalar:** Sonar'ın henüz bilmediği yeni ya da candidate dosyaları, IDE eklentisi
  tarafından arka planda açılarak tanıtılır (`/v1/ide/open-requests`).
- **Toleranslı normalizer:** MCP çıktısı sürümler arasında değişebilir. Normalizer bilinen
  biçimleri kabul eder; tanımadığı bir biçimde `completed=false` döner ve gate UNKNOWN verir.
- **Güvence seviyesi:** `IDE_LOCAL` (yerel kural seti), `IDE_CONNECTED` (SonarQube Server/Cloud
  kural setine bağlı) ve ileride `SERVER_ANALYSIS`. Policy minimum seviye isteyebilir.
- **Token:** Yerel köprü modunda Sonar token'ı gerekmez. Connected mode için OS anahtar
  zincirinde `SONARQUBE_TOKEN` saklanır.

## 8. Durum ve kalıcılık

| Konum | İçerik | Notlar |
|---|---|---|
| `~/.qualityagent/runtime.json` | Daemon portu, token, PID, gateway URL'si | İzin 0600, atomik yazım |
| `~/.qualityagent/qualityagent.db` | SQLite: `sessions`, `events`, `analyses`, `decisions`, `baselines` | Olaylar `eventId` ile idempotent |
| `~/.qualityagent/config.yaml` | Kullanıcı policy katmanı | Repo katmanı bunu ezer, enterprise katmanı kilitler |
| `~/.qualityagent/pending/` | Core'a ulaşılamadığında hook'un bıraktığı işaretler | Core açılınca oturum `INTERRUPTED` olur |
| `~/.qualityagent/bin/` | SonarQube MCP Server jar'ı | Daemon otomatik bulur |
| `<repo>/.qualityagent/gate.json` | Panelin gate anahtarı: `{enabled, agent}` | `.git/info/exclude` ile gizlenir |
| `<repo>/.qualityagent/config.yaml` | Repo policy katmanı | Commit'lenir |
| `<repo>/.qualityagent/hotspots.json` | Production olayları (`qualityagent telemetry import`) | Commit'lenir; `hotspots` gate'i taban sürümden okur |
| `<repo>/.qualityagent/sessions/<id>/candidate` | Strict oturumun worktree'si | PASS'te promote, sonra temizlenir |
| `<repo>/.qualityagent/sessions/<id>/candidate.patch` | BLOCK olan değişikliğin saklanan patch'i | Kullanıcı isterse elle uygular |
| `refs/qualityagent/snapshots/<id>` | Assisted oturumun başlangıç snapshot commit'i | GC'den korunur |
| OS anahtar zinciri (`qualityagent` servisi) | `SONARQUBE_TOKEN`, LLM API anahtarları | Hiçbir zaman dosyaya ya da argümana yazılmaz |

Çalışma zamanı dosyaları (`.qualityagent/sessions/`, `.qualityagent/gate.json`) ve agent hook
dosyaları `.gitignore` yerine `.git/info/exclude` ile gizlenir. SonarQube for IDE, `.gitignore`'daki
dosyaları sessizce analiz dışı bıraktığı için bu ayrım zorunludur. Paylaşılan dosyalar
(`config.yaml`, `hotspots.json`) commit'lenebilir kalır. Eski sürümlerin eklediği, bütün dizini
dışlayan `.qualityagent/` satırı bir sonraki oturumda kaldırılır.

## 9. Çalışma zamanı süreçleri

```mermaid
flowchart TB
    vsx["VS Code eklentisi"] -- "DaemonManager.ensure(args)<br/>eski binary ya da farklı gateway → yeniden başlat" --> d
    hook["qa-hook"] -- "daemon yoksa otomatik başlatır" --> d
    d["qualityagent serve<br/>(tek örnek, runtime.json kilidi)"]
    d -- "IDE portu başına, gerektiğinde" --> j1["java -jar sonarqube-mcp-server.jar"]
    d -- "--gateway-upstream verilirse" --> g["Gateway dinleyicisi :8787"]
    d -- "qualityagent run / panel" --> r["Managed Runtime görevleri (tokio task)"]
```

- Aynı anda tek daemon çalışır. İkinci bir `serve` çağrısı, çalışan örnek sağlıklıysa hemen çıkar.
- Daemon kapanırken MCP alt süreçlerini sonlandırır. Yarım kalan oturumlar bir sonraki açılışta
  `INTERRUPTED` olarak işaretlenir ve promote edilmez.
- VS Code eklentisi daemon ikilisinin değiştirilme zamanını sürecin başlangıç zamanıyla
  karşılaştırır. Daemon eski bir ikiliyle çalışıyorsa yeniden başlatır.

## 10. Dağıtım modelleri

| Model | Durum | Açıklama |
|---|---|---|
| **Local Developer Mode** | ✅ MVP | Core, eklenti ve analiz tamamen geliştirici makinesinde |
| **Hybrid Mode** | Planlı (Faz 7) | Yerel runner kodu makinede tutar; merkezi sunucu policy, agent kataloğu, lisans ve audit toplar |
| **Enterprise Managed Mode** | Planlı (Faz 7) | Merkezi policy ve kimlik; çok kiracılı control plane, PostgreSQL |
| **CI/CD Mode** | Planlı (Faz 9) | Aynı policy ve gate sözleşmesi pipeline'da; IDE'deki PASS başka bir commit için geçerli sayılmaz |

```mermaid
flowchart LR
    subgraph today["Bugün: Local"]
        l1["IDE + agent"] --> l2["QualityAgent Core"] --> l3["SonarQube for IDE"]
    end
    subgraph future["Hedef: Hybrid / Enterprise"]
        r1["Yerel runner<br/>(bugünkü Core)"] -- "EventEnvelope replikasyonu" --> cp["Enterprise Control Plane<br/>policy · audit · katalog · RBAC"]
        cp -- "kilitli policy katmanları" --> r1
        ci["CI/CD gate"] --> cp
        con["Web console"] --> cp
    end
    today -.-> future
```

Bugünkü Core, hedef mimarideki **yerel runner**'ın kendisidir. `EventEnvelope`'lar zaten
`organizationId` ve `projectId` alanlarını taşır; policy katmanları kilitli alanları destekler.
Merkezi düzleme geçiş, mevcut Core'u yeniden yazmayı değil, yeni bir replikasyon ve policy
dağıtım katmanı eklemeyi gerektirir.

## 11. MVP → platform eşlemesi

MVP kodu, [ana platform planının](../qualityagent-ultimate-platform-plan.md) §19.2–19.3 modül
sınırlarıyla yazıldı.

| Platform modülü | MVP karşılığı | MVP'de yapılan | Ana ürüne geçişte |
|---|---|---|---|
| `qa-domain` | `core/crates/qa-domain` | EventEnvelope, adapter yetenekleri, Finding, AnalysisRequest/Result, RemediationTask, AgentManifest | Değişmez; yeni alanlar `schemaVersion` ile eklenir |
| `qa-policy` | `core/crates/qa-policy` | Katmanlı policy (user < repository), kilitli alanlar, mod çözümleme | Enterprise/team katmanları `with_org_layers` ile |
| `qa-session` | `core/crates/qa-session` | 13 durumlu makine, repair sayacı | Değişmez |
| `qa-workspace` | `core/crates/qa-workspace` | Change set, içerik hash'i, worktree, snapshot-revert, güvenli promotion, agent hook provizyonu | Uzak/sandbox workspace'ler aynı API'nin yeni uygulaması |
| `qa-agent-runtime` | `core/crates/qa-agent-runtime` | OpenAI-compatible LLM döngüsü, worktree'ye sınırlı araçlar | Agent kataloğu (manifest, izinler, limitler) |
| `qa-findings` | `core/crates/qa-findings` | Parmak izi, exact/fuzzy eşleşme | Server issue key eşlemesi, çapraz provider dedup |
| `qa-remediation` | `core/crates/qa-remediation` | Döngü kararı, ilerleme yok tespiti, görev metni + JSON | Remediation agent'ları aynı `RemediationTask`'ı tüketir |
| `qa-gate` | `core/crates/qa-gate` | Kanıta dayalı karar | Çok provider'lı gate'ler aynı `GateInput` ile |
| `qa-audit` | `core/crates/qa-audit` | SQLite store | Merkezi audit sink'e replikasyon |
| `qa-ipc` | `core/crates/qa-ipc` | `/v1` DTO'ları, runtime.json, secrets, gate anahtarı | IDE/console istemcileri aynı API'yi kullanır |
| Orchestrator | `core/crates/qa-orchestrator` | Event işleme, doğrulama hattı, promotion, recovery | Agent DAG'ları ve trigger router |
| `apps/qa-daemon` | `core/apps/qa-daemon` | Daemon + CLI + doctor + şema üretimi | Değişmez |
| Claude Code / Copilot adapter'ları | `adapters/hooks` | Claude Code, Copilot VS Code, Copilot CLI | Cursor, Windsurf vb. aynı crate'e eşleme |
| *(yeni)* | `adapters/llm-gateway` | OpenAI-compatible proxy | ACP / özel runtime adapter'ları aynı `GateClient` ile |
| `providers/sonar-ide-bridge` | `providers/sonar-ide-bridge` | MCP istemcisi, port keşfi, normalizer | `providers/sonar-mcp` (server analysis) |
| `providers/{build,test,sast,sca,secrets}` | `AnalyzerProvider` SPI | Pattern provider referans uygulaması | Her biri yeni crate + `ProviderRegistry::register` |
| IDE eklentileri | `extensions/*` | VS Code paneli, IntelliJ tool window | Enterprise console ile ortak durum |

## 12. Genişleme noktaları

| Ne eklenecek | Nasıl | Core değişir mi? |
|---|---|---|
| **Yeni analiz aracı** (ESLint, Semgrep, Fortify…) | `AnalyzerProvider` uygula, daemon'da `ProviderRegistry::register` ile kaydet; policy `requiredProviders` ile zorunlu kıl | Hayır |
| **Yeni coding agent** (Cursor, Windsurf…) | `qa-orchestrator::adapters::descriptor` içine yetenek satırı; olayları `AdapterEventRequest`'e çeviren adapter (hook tabanlıysa `qa-hook` eşlemesi) | Hayır (yalnızca katalog satırı) |
| **Kurumsal policy** | `locked` alanlı enterprise/team `PolicyLayer`'ları; repo katmanı kilitli alanı değiştirmeye çalışırsa çözümleme hata verir | Hayır |
| **Merkezi yönetim** | Audit store'daki `EventEnvelope`'ları merkezi sink'e gönder | Hayır |
| **Yeni IDE** | `/v1` API'sine bağlanan bir eklenti; şemalardan istemci üret | Hayır |

Adım adım rehber: [development.md](development.md#yeni-bir-analiz-aracı-eklemek).
