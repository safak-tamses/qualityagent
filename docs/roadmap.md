# Yol haritası

> QualityAgent'ın nerede olduğu, sırada ne olduğu ve hedeflenen kurumsal platform.
> Ayrıntılı tasarım: [MVP teknik tasarımı](../qualityagent-sonar-first-mvp-tasarimi.md) ve
> [nihai platform planı](../qualityagent-ultimate-platform-plan.md).

**İçindekiler**

1. [Vizyon](#1-vizyon)
2. [Şu an neredeyiz](#2-şu-an-neredeyiz)
3. [MVP fazları (Sonar-first)](#3-mvp-fazları-sonar-first)
4. [Yakın vade: MVP'yi ürüne çevirmek](#4-yakın-vade-mvpyi-ürüne-çevirmek)
5. [Platform fazları](#5-platform-fazları)
6. [Ürün paketleri](#6-ürün-paketleri)
7. [Başarı ölçütleri](#7-başarı-ölçütleri)
8. [Açık riskler](#8-açık-riskler)

---

## 1. Vizyon

> **QualityAgent, herhangi bir IDE veya coding agent ile çalışan; kod değişikliklerini izole bir
> aday çalışma alanında doğrulayan, uzman agent'larla kalite ve güvenlik kontrolleri yapan,
> sorunları otomatik düzelttiren ve yalnızca bağımsız kalite kapısından geçen değişiklikleri
> onaylı çalışma alanına aktaran kurumsal bir Agent Platform'dur.**

Ürünün farkı yeni bir SonarQube, Fortify ya da test framework'ü yazmak değildir. Bu kanıtlanmış
motorları **tek bir kontrol düzleminde** birleştirmek, AI agent'ların ürettiği kodu bu motorlarla
**geliştirme anında** doğrulatmak ve bulguları **aynı agent'a düzelttirmektir**.

```mermaid
flowchart LR
    subgraph now["Bugün — MVP"]
        a1["1 analiz aracı<br/>SonarQube for IDE"]
        a2["5 agent entegrasyonu"]
        a3["Yerel daemon"]
    end
    subgraph next["Yakın vade"]
        b1["Çoklu analiz aracı<br/>build · test · lint · secrets · SCA"]
        b2["Kurulum ve dağıtım<br/>imzalı paketler, marketplace"]
        b3["Onay ve waiver akışı"]
    end
    subgraph target["Hedef — Enterprise Platform"]
        c1["Uzman agent kataloğu<br/>güvenlik · mimari · test · veri"]
        c2["Merkezi control plane<br/>policy · RBAC · audit · dashboard"]
        c3["IDE → PR → CI → release<br/>uçtan uca kalite kanıtı"]
    end
    now --> next --> target
```

## 2. Şu an neredeyiz

> **Sürüm 0.1 — Sonar-first MVP.** MVP planının Phase 0–4 kapsamı tamamlandı ve gerçek araçlarla
> doğrulandı. **Phase 5 (IDE ürünleştirme) devam ediyor.** Platform yol haritasında Faz 0–2
> tamamlandı; Faz 3 tamamlandı (Cursor adapter'ı ve ACP proxy'si gerçek ortamda doğrulanmayı bekliyor).

```mermaid
timeline
    title MVP kilometre taşları (commit geçmişinden)
    2026-12-08 : Rust Core, hook'lar, LLM Gateway, Sonar köprüsü (Phase 1–4)
               : Gerçek SonarQube MCP Server ve SonarQube for IDE ile go/no-go — GO
               : Gerçek Claude Code ve Copilot ile döngü doğrulandı
    2026-12-09 : Continue ve Cline (CLI + VS Code) gateway üzerinden doğrulandı
               : IntelliJ + SonarQube for IDE doğrulandı
               : Connected mode ve buffer/disk senkronu
               : Sonar token'ı OS anahtar zincirinde
    2026-12-11 : Copilot CLI hook hedefi, VSIX paketi
    2026-12-13 : VS Code basit paneli — agent seçimi ve Quality Gate anahtarı
               : Çoklu doğrulayıcı — secret taraması, SAST, paralel analiz, bulgu korelasyonu, profiller
    Sıradaki   : IntelliJ paneli, imzalı dağıtım, marketplace (Phase 5)
```

### Tamamlananlar

| Alan | Teslim edilen |
|---|---|
| **Core** | 13 crate'lik Rust modüler monolit; 13 durumlu oturum makinesi; SQLite audit; `/v1` API; JSON Schema üretimi |
| **Doğrulama hattı** | Change set, içerik hash'i, lazy baseline, parmak izi karşılaştırması, fail-closed gate |
| **İzolasyon** | Worktree (Strict) ve snapshot-revert (Assisted); güvenli promotion; conflict tespiti; patch saklama |
| **Repair loop** | Tur sınırı, ilerleme yok tespiti, zaman aşımında bekleme, makine okunur görev |
| **Sonar** | Resmi MCP Server istemcisi, çok pencereli köprü keşfi, ölü port kurtarma, buffer/disk senkronu, connected mode, token'sız yerel mod |
| **Agent'lar** | Claude Code (chat + CLI), Copilot (VS Code), Copilot CLI, LLM Gateway (Continue, Cline…), Managed Runtime |
| **IDE** | VS Code ve IntelliJ: aynı basit panel (agent seçimi + gate anahtarı + doğrulayıcı durumu), daemon yönetimi; VS Code'da diagnostics; IntelliJ'de oturum sekmesi ve Managed Runtime |
| **Doğrulayıcılar** | SonarQube for IDE; yerleşik secret taraması (`secrets`); SAST (`sast`, OpenGrep/Semgrep + QualityAgent'ın kendi kural paketi); paralel çalıştırma; provider başına kapsam; aynı satırdaki bulguların tek görevde birleştirilmesi; depo tanımlı build/test komutları ve harici doğrulayıcı sözleşmesi (`qualityagent-v1`, [validators.md](validators.md)); süreli, onaylı waiver'lar; SCA (`sca`, OSV-Scanner) ve `qualityagent sbom` (CycloneDX 1.5) |
| **Policy** | Katmanlı policy ve kilitler; `fast-feedback` · `standard` · `strict-enterprise` profilleri; `requiredProviders` |
| **Kalite** | 139 Rust testi (kabul testleri gerçek git depolarıyla, SAST testi gerçek Semgrep ile), extension birim testleri, CI'da fmt + clippy `-D warnings` |

### Kanıtlar

Phase 0'da her varsayım gerçek araçlarla test edildi ve sonuçlar
[phase0-results.md](phase0-results.md) içinde kayıtlı. Bu testlerde üç fail-open açığı bulunup
kapatıldı. Bunlardan biri buffer/disk yarışıydı ve connected mode testinde ortaya çıktı.

## 3. MVP fazları (Sonar-first)

| Faz | Hedef | Çıkış kriteri | Durum |
|---|---|---|---|
| **Phase 0** | En riskli entegrasyon varsayımlarını doğrula | Go kararı + en az Claude Code ve bir gateway istemcisinde tam döngü | ✅ |
| **Phase 1** | Sonar Core | Dosya analiz edilip normalize bulgu alınabiliyor | ✅ |
| **Phase 2** | Quality session ve git izolasyonu | Bir oturumun tüm değişiklikleri ayrıştırılıyor; ana çalışma alanı korunuyor | ✅ |
| **Phase 3** | Recursive feedback | Sonar bulgusu aynı agent'a gidiyor, düzeltme sonrası analiz otomatik | ✅ |
| **Phase 4** | Quality Gate ve promotion | Sonar PASS olmadan ana çalışma alanına değişiklik aktarılamıyor | ✅ |
| **Phase 5** | VS Code ve IntelliJ ürünleştirme | İki IDE aynı Core ve aynı gate davranışını sunuyor | 🟡 |

## 4. Yakın vade: MVP'yi ürüne çevirmek

Phase 5'in kalan işleri ve ilk ticari sürüm için gerekenler, öncelik sırasıyla:

| # | İş | Neden | Faz |
|---|---|---|---|
| 1 | ~~**IntelliJ basit paneli**~~ ✅ Gate sekmesi: agent seçimi, gate anahtarı, doğrulayıcı durumu, gruplu bulgular | İki IDE'de aynı deneyim | P5 |
| 2 | **Tek tık kurulum**: ~~MCP Server jar'ının otomatik indirilmesi ve hash doğrulaması~~ ✅ (`qualityagent setup`); sürüm iş akışı ✅ (`release.yml`: Linux x86_64/arm64 `.tar.gz` ve `.deb`, macOS arm64, Windows `.zip`, SHA256SUMS, build provenance); macOS imzalama ve notarization adımı hazır, Apple sertifikası bekliyor | Kurulum sürtünmesi en büyük benimseme engeli | P5 |
| 3 | **Marketplace yayını**: VS Code Marketplace ve JetBrains Marketplace | Dağıtım | P5 |
| 4 | **Windows desteği**: Credential Manager ✅ (`qualityagent:<ad>` genel kimlik bilgisi), Windows CI (elle tetiklenen matris, 235 test) ✅, `PATHEXT` ile komut çözümü ✅, tutarlı oturum yolları ✅, SARIF `file:///C:/` URI'leri ✅, süreç sonlandırma ✅ | Kurumsal geliştirici tabanı | P5 |
| 5 | **Copilot CLI uçtan uca doğrulaması** | Matristeki son açık hücre | P5 |
| 6 | **Güvence seviyesi zorlaması** ✅: kilitlenebilir `minimumAssurance: IDE_CONNECTED` (connected mode zorunlu), `strict-enterprise` profili SAST'ı zorunlu tutar (SQL injection gibi yerel analizde görünmeyen sınıflar; motor yoksa `UNKNOWN`) | [Bilinen sınır](security.md#7-bilinen-sınırlar) | P5 → Faz 4 |
| 7 | **Onay ve waiver akışı**: ✅ bulgu bazında waiver (taban commit'ten okunur, süreli, onaylayanlı, `WAIVED` kararı) | Kurumsal süreç | Faz 5 |
| 8a | **Kurum policy dağıtımı**: ✅ kilitli alanlı kurum policy dosyası (MDM sistem yolu, `policy pull`, CI `--org-policy`), `policy show`; depo konfigürasyonu agent'tan korunur | Kurumsal yönetişim | Faz 7'den öne alındı |
| 8b | **MCP araçları**: ✅ `qualityagent mcp` (stdio): `check_changes`, `gate_status`, `effective_policy`, `quality_metrics`; MCP destekleyen her agent için danışma düzeyi | Hook'u olmayan agent'lar | Faz 3 |
| 8c | **Cursor hook adapter'ı**: ⚠ `qa-hook install cursor` (beforeSubmitPrompt, afterFileEdit, stop → `followup_message`); Assisted; gerçek Cursor'da doğrulanmadı | Agent kapsamı | Faz 3 |
| 8d | **Managed Runtime araç izinleri**: ✅ `runtimePermissions` (araçlar, yazılabilir yollar, secret yolları, `run_command` argv izin listesi); reddedilenler audit'te; kurum kilidi | Güvenlik | Faz 3 |
| 8e | **ACP proxy'si** ✅ `qualityagent acp -- <agent>`: tur sonunda gate, FAIL bulguları aynı ACP oturumuna prompt olarak; **harici MCP araçları** ✅ `protocol: mcp` doğrulayıcısı | Agent ve araç kapsamı | Faz 3 |
| 8 | **Ölçüm paneli**: ✅ `qualityagent metrics`, `/v1/metrics`, iki IDE panelinde 30 günlük özet (yakalama ve otomatik düzeltme oranı, düzeltme turu, en sık kurallar, doğrulayıcı süreleri) | Ürünün değerini göstermek | Faz 7'ye hazırlık |

## 5. Platform fazları

Her fazın çıkış kriteri karşılanmadan bir sonrakine geçilmez.

```mermaid
flowchart TB
    F0["<b>Faz 0</b><br/>Sözleşmeler ve<br/>teknik doğrulama"]:::done
    F1["<b>Faz 1</b><br/>Core Foundation"]:::done
    F2["<b>Faz 2</b><br/>Sonar-first MVP"]:::done
    F3["<b>Faz 3</b><br/>Coding agent ve<br/>IDE adapter'ları"]:::done
    F4["<b>Faz 4</b><br/>Quality Assurance<br/>Agents"]:::done
    F5["<b>Faz 5</b><br/>Security & Enterprise<br/>Assurance"]:::done
    F6["<b>Faz 6</b><br/>Test, mimari ve<br/>operasyon zekâsı"]:::done
    F7["<b>Faz 7</b><br/>Enterprise<br/>Control Plane"]:::done
    F8["<b>Faz 8</b><br/>Agent Ecosystem<br/>ve SDK"]:::done
    F9["<b>Faz 9</b><br/>Lifecycle-wide<br/>Quality Governance"]:::done
    F0 --> F1 --> F2 --> F3 --> F4 --> F5 --> F6 --> F7 --> F8 --> F9

    classDef done fill:#2da44e,color:#fff,stroke:#2da44e
    classDef active fill:#bf8700,color:#fff,stroke:#bf8700
    classDef todo fill:#eaeef2,color:#24292f,stroke:#8c959f
```

| Faz | Amaç | Ana teslimatlar | Durum |
|---|---|---|---|
| **0** | Yanlış soyutlama üzerine Core kurmamak | ADR'ler, event/finding/manifest/provider sözleşmeleri, worktree spike'ı, Sonar ve agent yetenek spike'ları | ✅ |
| **1** | Bağımsız kontrol çekirdeği | Rust daemon, session manager, event gateway, change tracker, workspace manager, policy engine v1, audit store, CLI | ✅ |
| **2** | İlk gerçek kalite döngüsü | Sonar provider, normalizer, baseline, remediation coordinator, loop guard'ları, gate, promotion/rollback, IDE durum paneli | ✅ |
| **3** | Aynı Core'u birçok ortamda kullanmak | Claude Code ✅, Copilot ✅, VS Code v1 ✅, IntelliJ v1 ✅, Managed Runtime ✅, yetenek pazarlığı ✅, Copilot CLI ✅, Cursor ⚠ (doğrulanmadı), MCP sunucusu ✅, ACP proxy'si ✅, harici MCP araçları doğrulayıcı olarak ✅ | ✅ |
| **4** | Sonar-first üründen çoklu doğrulamaya | Secret detection ✅, SAST ✅ (Faz 5'ten öne alındı), paralel doğrulayıcılar ✅, bulgu korelasyonu v1 ✅, policy profilleri ✅, build & compile / unit test / lint (depo doğrulayıcıları) ✅; SCA (OSV-Scanner) ✅, SBOM (CycloneDX) ✅; değişen satır coverage'ı ✅; mimari uyum (bağımlılık kuralları) ✅; API uyumluluğu (OpenAPI, Protobuf) ✅ | ✅ |
| **5** | Güvenlik ve kurum politikalarını zorunlu kılmak | Fortify/SAST ✅ ve DAST ✅ (`protocol: sarif` doğrulayıcısı), container/IaC ✅ (Trivy), SBOM ✅, threat model gate'i ✅ (hassas değişiklikte belge güncellemesi, STRIDE görevi), onay ve waiver akışı ✅, RBAC: waiver onaylayıcı listesi ✅ (`waiverApprovers`, kurum kilidi), Vault entegrasyonu ✅ (`vault:` referansı, KV v1/v2), compliance kanıt paketi ✅ (`qualityagent evidence`, SHA-256/HMAC) | ✅ |
| **6** | Statik kontrolün ötesi | Test zorunluluğu ✅ (`test-required`), entegrasyon/sözleşme/E2E testleri doğrulayıcı olarak ✅, regresyon seçimi ✅ (`{affectedTests}`), performans ✅, DB/migration ✅ (`migrations`), SLO ve runbook ✅ (`operations`), değişiklik etki grafiği ✅ (`qa-impact`, `qualityagent impact`) | ✅ |
| **7** | Çok takım ve çok repo yönetimi | Çok kiracılı control plane ✅ (`qualityagent-control-plane`: kiracı/takım token'ları, kanıt toplama, audit), PostgreSQL deposu ✅ (SQLite varsayılan), web console ✅, policy rollout ✅ (kararlı/canary, takım ve depo yüzdesi), özel agent kaydı ✅ (kilitli `allowedAgents`), kalite trend dashboard'u ✅ | ✅ |
| **8** | Genişletilebilir platform | Provider SDK v1 ✅ (`qualityagent-v1`), stabil Agent SDK ✅ (`qualityagent-agent/v1`, Python ve TypeScript), plugin imzalama ✅ (Ed25519, kilitli `trustedPluginKeys`), registry ✅ (JSON dizini, özet doğrulamalı paketler), uyumluluk test seti ✅ (`qualityagent plugin test`), plugin izin sandbox'ı ✅ (macOS `sandbox-exec`, Linux `bwrap`) | ✅ |
| **9** | Prompt'tan production'a kalite kanıtı | PR/merge gate ✅ (`qualityagent ci`, GitHub Action, SARIF), CI/CD adapter'ları ✅ (GitLab Code Quality, JUnit, Azure Pipelines, Jenkins, Bitbucket; `--base auto`), artifact provenance ✅ (SLSA v1 + gate kanıtı, in-toto/DSSE, Ed25519), release readiness ✅ (`qualityagent release check`), production telemetrisiyle geri besleme ✅ (`telemetry import`, `hotspots` gate'i, control plane `escapeRate`) | ✅ |

### Hedef mimari (Faz 7+)

```mermaid
flowchart TB
    subgraph cp["Enterprise Control Plane (merkezi)"]
        pol["Policy repository<br/>kilitli katmanlar · rollout"]
        reg["Agent / provider registry<br/>imzalı plugin'ler"]
        aud[("Audit & evidence<br/>PostgreSQL")]
        con["Web console<br/>dashboard · RBAC · waiver"]
        lic["Lisans · kimlik (SSO)"]
    end
    subgraph runners["Geliştirici makineleri ve CI"]
        r1["QualityAgent runner<br/>(bugünkü Core)"]
        r2["QualityAgent runner"]
        ci["CI/CD gate"]
    end
    subgraph eco["Agent ve araç ekosistemi"]
        det["Deterministik: Sonar · Fortify · SCA ·<br/>secrets · lint · build · test · DAST"]
        ai["AI uzmanlar: mimari · güvenlik ·<br/>RCA · test tasarımı · remediation"]
    end
    pol -- "policy katmanları" --> r1 & r2 & ci
    reg -- "agent'lar" --> r1 & r2 & ci
    r1 & r2 & ci -- "EventEnvelope" --> aud
    con --> pol & aud
    r1 & r2 & ci --> det & ai
```

## 6. Ürün paketleri

Hedeflenen ticari paketleme (taslak):

| | **Developer** | **Team** | **Enterprise** |
|---|---|---|---|
| Hedef | Bireysel geliştirici | Takım / tek ürün | Kurum geneli |
| Agent entegrasyonları | Tümü | Tümü | Tümü + özel agent'lar (SDK) |
| Analiz araçları | SonarQube for IDE | + build, test, lint, secrets | + SAST (Fortify vb.), SCA, DAST, IaC |
| Enforcement | Strict / Assisted | + paylaşılan repo policy'leri | + kilitli kurumsal policy, zorunlu hook doğrulaması |
| Onay / waiver | — | Takım lideri onayı | RBAC, çok aşamalı onay, gerekçe şablonları |
| Audit | Yerel SQLite | Takım raporları | Merkezi audit, evidence export, compliance eşlemesi |
| Yönetim | — | Web console | Çok kiracılı control plane, SSO, private registry |
| Dağıtım | Yerel | Yerel + bulut console | Yerel / hybrid / on-prem |
| CI/CD gate | — | ✅ | ✅ + release readiness |

## 7. Başarı ölçütleri

| Ölçüt | Tanım |
|---|---|
| **Yakalama oranı** | Gate'in FAIL verdiği AI turlarının oranı |
| **Otomatik düzeltme oranı** | FAIL sonrası insan müdahalesi olmadan PASS'e ulaşan oturumların oranı |
| **Ortalama düzeltme turu** | PASS'e ulaşmak için gereken repair turu |
| **Kaçak oranı** | PASS alan ama sonradan CI ya da sunucu analizinde bulgu çıkan değişikliklerin oranı |
| **Ek gecikme** | Agent turu başına gate'in eklediği süre (p50 / p95) |
| **UNKNOWN oranı** | Kanıt eksikliği yüzünden karar verilemeyen doğrulamalar; altyapı sağlığının göstergesi |
| **İlk turda temiz** | İlk kararı PASS olan oturumların oranı |
| **Prompt'tan temiz koda süre** | Oturum açılışından ilk PASS/WAIVED kararına (medyan, ortalama) |
| **Waiver oranı** | Geliştirici istisnasıyla geçen kararların oranı |
| **Strict kapsamı** | Strict modda yürütülen oturumların oranı |

Kaçak oranı dışındaki ölçütler yerel audit kayıtlarından hesaplanır: `qualityagent metrics`
(`--json` ile makine okunur; şema `schemas/api/metrics.schema.json`). Ölçümler kod ya da bulgu
mesajı içermez. Kaçak oranı production olaylarıyla control plane dashboard'unda hesaplanır
(`escapeRate`, [lifecycle.md](lifecycle.md)). Tanımlar: [operations.md](operations.md#5-ölçütler).

### Platform tamamlanma ölçütleri (plan §24)

| Ölçüt | Durum |
|---|---|
| En az iki agent ailesi, iki IDE aynı Core | ✅ Claude Code ve GitHub Copilot (VS Code), ACP agent'ları, OpenAI-compatible istemciler, Managed Runtime; Cursor ⚠ ve Copilot CLI doğrulaması sahipte; VS Code ve IntelliJ |
| ACP ve MCP; sınırlar belgeli | ✅ `qualityagent acp`, `qualityagent mcp`, `protocol: mcp` doğrulayıcı ([integrations.md](integrations.md)) |
| Yerel model runtime | ✅ Managed Runtime + Ollama ([getting-started.md](getting-started.md)) |
| Capability discovery ve güvence seviyesi | ✅ adapter tanımlayıcıları, `minimumAssurance` |
| Ortak bulgu modeli; yeni/legacy ayrımı; bağımsız doğrulama; fail-closed; strict promotion | ✅ |
| Agent manifest, SDK, registry, plugin izinleri, timeout/budget/health | ✅ ([plugins.md](plugins.md), [agent-sdk.md](agent-sdk.md)) |
| RBAC, audit, secret, policy hiyerarşisi, waiver | ✅ |
| Merkezi yönetim + yerel yürütme; multi-tenant izolasyon testi | ✅ control plane (SQLite ve PostgreSQL senaryo testi) |
| Veri residency ve saklama süresi | ✅ `auditRetentionDays`, control plane `--retention-days` |
| Kurtarma ve yükseltme stratejisi | ✅ [operations.md](operations.md) |
| Dağıtım (imzalı sürüm, marketplace) | ⏳ sahip adımları: [owner-actions.md](owner-actions.md) |

## 8. Açık riskler

| # | Risk | Azaltma |
|---|---|---|
| R1 | VS Code agent hooks Preview; Copilot davranışı değişebilir | Yetenek doğrulaması, `doctor` kontrolleri, sürüm uyumluluk matrisi |
| R2 | Yerel IDE analizi sunucu analizinden dar | Assurance seviyesinin UI ve audit'te gösterilmesi; connected mode; server analysis provider |
| R3 | Gateway oturum tespiti context compaction ile kopabilir | `x-qualityagent-conversation` başlığı; oturum `INTERRUPTED`; promotion gate korur |
| R4 | İstemciye özel final sinyalleri | İstemci başına final sinyali profilleri |
| R5 | Java / Docker bağımlılığı | MCP Server jar'ının otomatik kurulumu; uzun vadede yerel köprüyle doğrudan konuşan provider |
| R6 | Agent ekosistemi hızla değişiyor | Adapter katmanı ince tutuldu; yeni agent yalnızca bir eşleme ve katalog satırı |
