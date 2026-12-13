<div align="center">

# QualityAgent

### AI coding agent'ları için deterministik kalite kapısı

**AI'ın yazdığı her satır, bağımsız bir analizden geçmeden kod tabanına girmez.**

[![CI](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml/badge.svg)](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml)
![Version](https://img.shields.io/badge/version-0.1.0--mvp-blue)
![Core](https://img.shields.io/badge/core-Rust%202024-orange)
![Analyzer](https://img.shields.io/badge/analyzer-SonarQube%20for%20IDE-4E9BCD)
![IDE](https://img.shields.io/badge/IDE-VS%20Code%20%7C%20IntelliJ-6f42c1)
![License](https://img.shields.io/badge/license-proprietary-lightgrey)

[Hızlı başlangıç](docs/getting-started.md) ·
[Mimari](docs/architecture.md) ·
[Kalite döngüsü](docs/quality-loop.md) ·
[Entegrasyonlar](docs/integrations.md) ·
[Güvenlik](docs/security.md) ·
[Yol haritası](docs/roadmap.md)

</div>

---

## Problem

AI coding agent'ları (Claude Code, GitHub Copilot, şirket içi LLM'ler) kodu insanlardan çok daha
hızlı üretir. Ancak bir agent'ın "bitti" demesi kodun doğru, güvenli ya da kurum standartlarına
uygun olduğu anlamına gelmez. Bugün:

- Agent `eval`, MD5 ya da sabit gizli anahtar içeren kodu kendinden emin bir şekilde teslim edebilir.
- Statik analiz sonuçları ancak PR ya da CI aşamasında görülür. O noktada bağlam kaybolmuş ve
  düzeltme maliyeti artmıştır.
- Agent'ın kendi yazdığı kodu kendisinin onaylaması, bağımsız bir doğrulama sayılmaz.

## Çözüm

QualityAgent, coding agent ile kod tabanı arasına **bağımsız ve deterministik bir kalite kapısı**
koyar. Analizi **SonarQube for IDE** yapar; kapı değişikliği **aynı agent oturumuna** geri
gönderir ve agent sorunu düzeltir. Kapıdan geçemeyen değişiklik kod tabanında kalıcı olmaz.

```mermaid
flowchart LR
    Dev([Geliştirici]) -- prompt --> Agent["AI coding agent<br/>Claude · Copilot · Local LLM"]
    Agent -- "kod değişikliği" --> Cand["Aday çalışma alanı<br/>worktree · snapshot"]
    Cand -- "tur bitti" --> Gate{"QualityAgent<br/>Quality Gate"}
    Gate -- "analiz" --> Sonar[("SonarQube<br/>for IDE")]
    Sonar -- bulgular --> Gate
    Gate -- "FAIL: bulgular + görev" --> Agent
    Gate -- "PASS" --> Repo[("Ana kod tabanı")]
    Gate -- "limit / UNKNOWN" --> Block["BLOCK<br/>geri alındı + patch saklandı"]

    classDef gate fill:#1f6feb,color:#fff,stroke:#1f6feb
    classDef ok fill:#2da44e,color:#fff,stroke:#2da44e
    classDef bad fill:#cf222e,color:#fff,stroke:#cf222e
    class Gate gate
    class Repo ok
    class Block bad
```

Kapı yalnızca **yeni** sorunları engeller; kod tabanındaki eski teknik borç işi durdurmaz. Kanıt
eksikse (Sonar ulaşılamıyor, dosya analiz edilmedi, buffer kaydedilmemiş) sonuç **PASS değil
UNKNOWN** olur ve değişiklik içeri alınmaz.

## Öne çıkanlar

| | Yetenek | Açıklama |
|---|---|---|
| 🔁 | **Aynı oturumda düzeltme** | Bulgular kural kimliği, dosya, satır ve açıklamayla agent'a görev olarak döner. Agent düzeltir, kod yeniden analiz edilir. Döngü yapılandırılabilir bir tur sınırına kadar sürer. |
| 🧱 | **Fail-closed kapı** | Kanıt eksikliği hiçbir zaman PASS sayılmaz. Provider yoksa, analiz eksikse ya da dosya analiz sırasında değiştiyse sonuç UNKNOWN olur. |
| 🧬 | **Yalnızca yeni bulgular** | Lazy baseline ve satır kaymasına dayanıklı parmak izi karşılaştırması ile eski borç yeni değişikliği engellemez. |
| 🪟 | **İzole aday çalışma alanı** | Strict modda agent ayrı bir git worktree'de çalışır; ana kod yalnızca PASS sonrası güncellenir. Assisted modda değişiklik snapshot ile geri alınabilir. |
| 🧩 | **Agent'tan bağımsız** | Claude Code (chat + CLI), GitHub Copilot (chat + CLI), OpenAI-compatible her istemci (Continue, Cline, Roo…) ve yerleşik Managed Runtime. |
| 🎛️ | **Tek tıkla kullanım** | VS Code panelinde agent'ı seç, Quality Gate'i aç. Hook'lar, daemon ve gateway otomatik kurulur. |
| 🔐 | **Yerel ve güvenli** | Kod makineden çıkmaz. Daemon yalnızca loopback'e bağlanır; token'lar OS anahtar zincirinde tutulur. |
| 🧾 | **Denetlenebilir** | Her olay, analiz, karar ve promotion SQLite audit kaydına yazılır. |

## Desteklenen agent'lar

| Agent | Yüzey | İzolasyon | Mod | Geri besleme kanalı |
|---|---|---|---|---|
| Claude Code | Chat paneli + CLI | Worktree / snapshot | **Strict** / Assisted | `Stop` hook → `decision: block` |
| GitHub Copilot | VS Code agent modu | Snapshot | Assisted | VS Code agent hooks (`Stop`) |
| GitHub Copilot CLI | Terminal | Snapshot | Assisted | `agentStop` hook |
| Local / şirket LLM'i | OpenAI-compatible her istemci | Snapshot | Assisted | LLM Gateway final cevabı tutar, geri bildirimi enjekte eder |
| QualityAgent Managed Runtime | VS Code / IntelliJ / CLI | Worktree | **Strict** | Yerleşik agent döngüsü |

Ayrıntılar: [docs/integrations.md](docs/integrations.md)

## Hızlı başlangıç

**Gereksinimler:** macOS ya da Linux, Rust 1.88+, git, Java 21, VS Code ve
[SonarQube for IDE](https://marketplace.visualstudio.com/items?itemName=SonarSource.sonarlint-vscode).

```bash
git clone https://github.com/safak-tamses/qualityagent.git && cd qualityagent
./scripts/install.sh                                            # qualityagent, qa-hook, qa-spike
code --install-extension extensions/vscode-qualityagent/dist/qualityagent-0.1.0.vsix
qualityagent doctor                                             # kurulumu kontrol et
```

Ardından VS Code'da bir git projesi aç:

1. Sol kenar çubuğundaki **QualityAgent** simgesine tıkla.
2. **Copilot**, **Claude** ya da **Local LLM** seçeneklerinden birini seç.
3. **Quality Gate** anahtarını **ON** yap.
4. Agent'tan kod iste. Sonar bulgusu çıkarsa agent onu düzeltmeden işi bitiremez.

Kurulum, Sonar MCP Server ayarı ve CLI kullanımı: [docs/getting-started.md](docs/getting-started.md)

## Mimari özet

```mermaid
flowchart TB
    subgraph IDE["Geliştirici ortamı"]
        VSC["VS Code eklentisi<br/>panel · durum · buffer senkronu"]
        IJ["IntelliJ eklentisi"]
        CLI["qualityagent CLI"]
    end
    subgraph Agents["Coding agent'lar"]
        CC["Claude Code"]
        CP["GitHub Copilot"]
        LLM["OpenAI-compatible istemciler"]
    end
    subgraph Core["QualityAgent Core — Rust daemon (127.0.0.1)"]
        API["/v1 API · token"]
        ORC["Orchestrator<br/>oturum · doğrulama · döngü · promotion"]
        GW["LLM Gateway :8787"]
        POL["Policy · Gate · Findings · Remediation"]
        WS["Workspace<br/>worktree · snapshot-revert"]
        AUD[("SQLite audit")]
    end
    subgraph Analyzers["Analiz"]
        SP["Sonar provider<br/>MCP istemcisi"]
        MCP["SonarQube MCP Server"]
        SL["SonarQube for IDE<br/>yerel köprü :64120-64130"]
    end

    CC -- "qa-hook" --> API
    CP -- "qa-hook" --> API
    LLM --> GW --> ORC
    VSC --> API
    IJ --> API
    CLI --> API
    API --> ORC
    ORC --> POL
    ORC --> WS
    ORC --> AUD
    ORC --> SP --> MCP --> SL
```

Core, ana platform planındaki modül sınırlarına göre 13 crate'e bölünmüş bir **modüler
monolittir**; yanında 2 adapter, 1 analiz provider'ı ve 2 IDE eklentisi bulunur. Yeni bir analiz
aracı, agent ya da policy katmanı eklemek için Core'u yeniden yazmak gerekmez; yeni bir crate
eklemek yeterlidir.

→ [docs/architecture.md](docs/architecture.md) (C4 diyagramları, crate bağımlılık grafiği,
veri akışı, dağıtım modelleri)

## Proje durumu

> **Sürüm 0.1 — Sonar-first MVP.** Phase 0 doğrulaması tamamlandı; MVP'nin Phase 1–4 kapsamı
> çalışıyor; **Phase 5 (IDE ürünleştirme) devam ediyor.**

| Faz | Kapsam | Durum |
|---|---|---|
| Phase 0 | Teknik doğrulama: gerçek Sonar, Claude Code, Copilot, Continue, Cline, IntelliJ | ✅ Tamamlandı |
| Phase 1 | Sonar Core: provider SPI, MCP istemcisi, port keşfi, normalizer | ✅ Tamamlandı |
| Phase 2 | Quality session ve git izolasyonu, baseline | ✅ Tamamlandı |
| Phase 3 | Recursive feedback: hook'lar, LLM Gateway, Managed Runtime | ✅ Tamamlandı |
| Phase 4 | Quality Gate, promotion, conflict tespiti, audit | ✅ Tamamlandı |
| Phase 5 | IDE ürünleştirme: VS Code paneli, IntelliJ, kurulum sihirbazları | 🟡 Devam ediyor |
| Platform Faz 4+ | Çoklu analiz aracı, güvenlik, enterprise control plane, SDK | ⚪ Planlandı |

Tam yol haritası, kurumsal ürün vizyonu ve sonraki adımlar: [docs/roadmap.md](docs/roadmap.md)

## Dokümantasyon

| Belge | İçerik |
|---|---|
| [Başlangıç](docs/getting-started.md) | Kurulum, VS Code paneli, CLI, Sonar ayarı, sorun giderme |
| [Mimari](docs/architecture.md) | Sistem bağlamı, bileşenler, crate'ler, veri akışı, dağıtım |
| [Kalite döngüsü](docs/quality-loop.md) | Doğrulama hattı, gate kararı, baseline, repair loop, durum makinesi |
| [Entegrasyonlar](docs/integrations.md) | Agent başına akış, izolasyon ve enforcement modları |
| [Entegrasyon sözleşmeleri](docs/integration-contracts.md) | `/v1` API, hook sözleşmesi, gateway, provider SPI |
| [Konfigürasyon](docs/configuration.md) | `config.yaml`, gate anahtarı, policy katmanları |
| [Güvenlik](docs/security.md) | Tehdit modeli, güven sınırları, fail-closed tasarım |
| [Geliştirme](docs/development.md) | Derleme, test, CI, yeni provider/agent ekleme |
| [Yol haritası](docs/roadmap.md) | Mevcut faz, MVP sonrası, enterprise platform |
| [ADR'ler](docs/adr/) | Mimari karar kayıtları |
| [Phase 0 sonuçları](docs/phase0-results.md) | Gerçek araçlarla yapılan doğrulamaların kanıtları |
| [MVP teknik tasarımı](qualityagent-sonar-first-mvp-tasarimi.md) | Sonar-first MVP tasarım belgesi (v1.2) |
| [Platform planı](qualityagent-ultimate-platform-plan.md) | Nihai ürün vizyonu ve uçtan uca sistem planı |
| [Görsel mimari şeması](docs/qualityagent-mimari.html) | Tarayıcıda açılan HTML şema |

## Depo yapısı

```text
core/
  crates/qa-domain          Sözleşmeler: EventEnvelope, Finding, GateDecision, RemediationTask, AgentManifest
  crates/qa-policy          Katmanlı policy, mod çözümleme, proje konfigürasyonu
  crates/qa-session         Oturum durum makinesi (13 durum)
  crates/qa-workspace       Git change set, içerik hash'i, worktree / snapshot-revert, promotion
  crates/qa-findings        Parmak izi ve baseline karşılaştırması
  crates/qa-provider        AnalyzerProvider SPI ve referans pattern provider
  crates/qa-gate            PASS / FAIL / UNKNOWN / WAIVED kararı
  crates/qa-remediation     Repair loop kararı ve geri bildirim üretimi
  crates/qa-audit           SQLite audit ve oturum deposu
  crates/qa-ipc             /v1 API DTO'ları, runtime.json, gizli değerler, gate anahtarı
  crates/qa-orchestrator    Control plane: event → doğrulama → döngü → promote/revert
  crates/qa-agent-runtime   Managed Runtime: OpenAI-compatible agent döngüsü, sandbox'lı araçlar
  apps/qa-daemon            `qualityagent` daemon + CLI
adapters/
  hooks                     `qa-hook`: Claude Code, Copilot (VS Code + CLI) hook adapter'ı
  llm-gateway               OpenAI-compatible LLM Gateway
providers/
  sonar-ide-bridge          SonarQube MCP istemcisi, köprü keşfi, toleranslı normalizer
extensions/
  vscode-qualityagent       VS Code eklentisi (TypeScript)
  intellij-qualityagent     IntelliJ eklentisi (Kotlin)
schemas/                    Rust tiplerinden üretilen JSON Schema'lar
agents/manifests/           Kalite agent manifest'leri
config/                     Örnek konfigürasyon
tools/qa-spike/             Phase 0 doğrulama araçları ve uçtan uca senaryolar
docs/                       Mimari, sözleşmeler, ADR'ler, yol haritası
```

## Lisans

Telif hakkı © 2026 QualityAgent. Tüm hakları saklıdır. Bu yazılım tescillidir; yazılı izin
olmadan kopyalanamaz, dağıtılamaz ve türev çalışmalarda kullanılamaz.

SonarQube, SonarQube for IDE ve SonarQube MCP Server, SonarSource SA'nın ürünleridir.
QualityAgent bu ürünleri resmi arayüzleri üzerinden kullanır ve SonarSource ile bağlantılı
değildir.
