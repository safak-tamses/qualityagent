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

> **Sürüm 0.1, yayın öncesi.** Platform planının Faz 0–9'u ve kurumsal ölçek karar listesi
> (Faz 10, K1–K13) tamamlandı. **Şu anki adım Faz 11: v0.1 sürümü ve saha doğrulaması.** Bu fazın
> kalan işlerinin çoğu hesap, sertifika ya da karar gerektirir ([owner-actions.md](owner-actions.md)).
> Görsel özet: [roadmap.html](roadmap.html) (`python3 -m http.server 3001 --directory docs`).

```mermaid
timeline
    title Kilometre taşları (commit geçmişinden)
    2026-12-08 : Rust Core, hook'lar, LLM Gateway, Sonar köprüsü
               : Gerçek SonarQube, Claude Code ve Copilot ile go/no-go — GO
    2026-12-09 : Continue, Cline, IntelliJ, connected mode
    2026-12-13 : VS Code paneli, çoklu doğrulayıcı (secrets, SAST, paralel analiz, korelasyon)
    2026-12-14 : Faz 4–9 — SCA/SBOM, IaC, mimari, control plane, Agent SDK, CI adapter'ları, provenance
               : Windows desteği, sürüm iş akışı, KPI'lar
    2026-12-15 : Faz 10 — kurumsal ölçek K1–K13 (bağımlılık kabulü, agent koruması, SSO, SIEM, uyum eşlemesi…)
    Şimdi      : Faz 11 — v0.1 sürümü, marketplace, gerçek ortam doğrulamaları
```

### Tamamlananlar

| Alan | Teslim edilen |
|---|---|
| **Core** | 14 crate'lik Rust modüler monolit; 13 durumlu oturum makinesi; SQLite audit; `/v1` API; JSON Schema üretimi |
| **Doğrulama hattı** | Change set, içerik hash'i, lazy baseline, parmak izi karşılaştırması, fail-closed gate, kademeli zorlama (`reportOnly`) |
| **İzolasyon** | Worktree (Strict) ve snapshot-revert (Assisted); güvenli promotion; conflict tespiti; patch saklama |
| **Repair loop** | Tur sınırı, ilerleme yok tespiti, token bütçesi (`maxRepairTokens`), makine okunur görev, prompt öncesi rehberlik |
| **Agent'lar** | Claude Code (chat + CLI), Copilot (VS Code + CLI), Cursor ⚠, ACP, MCP, LLM Gateway (Continue, Cline…), Managed Runtime |
| **IDE** | VS Code ve IntelliJ: aynı panel (agent seçimi, gate anahtarı, doğrulayıcı durumu), ölçüm özeti |
| **Doğrulayıcılar** | 17 yerleşik: Sonar, secrets, SAST, SCA + SBOM, bağımlılık kabulü, agent koruması, container/IaC, mimari, API uyumluluğu, coverage, test zorunluluğu, migration, performans, operasyon, threat model, hotspot, depo komutları; harici `qualityagent-v1`, SARIF ve MCP doğrulayıcıları; imzalı plugin'ler |
| **Kurum** | Kilitli kurum policy'si, waiver ve onaylayıcı RBAC'ı, Vault, çok kiracılı control plane (SQLite/PostgreSQL), web console, SSO (OIDC), policy rollout, webhook/SIEM, uyum eşlemeli kanıt paketi, destek paketi |
| **Yaşam döngüsü** | CI/PR gate (6 CI sistemi), SLSA provenance, release readiness, production telemetrisi, git notes AI atfı, güvenlik borcu kampanyaları, policy önerileri, depolar arası etki |
| **Kalite** | 272 Rust testi (kabul testleri gerçek git depolarıyla), extension birim testleri, CI'da fmt + clippy `-D warnings`, elle tetiklenen Windows matrisi |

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
| **Phase 5** | VS Code ve IntelliJ ürünleştirme | İki IDE aynı Core ve aynı gate davranışını sunuyor | ✅ (marketplace yayını Faz 11'de) |

## 4. Yakın vade: Faz 11, v0.1 sürümü

Yazılım tarafı hazır; kalan işler sırasıyla:

| # | İş | Kimde | Durum |
|---|---|---|---|
| 1 | İlk sürüm etiketi (`v0.1.0`): ikililer, `.deb`, SHA256SUMS, provenance | Sahip | Hazır, etiket bekliyor |
| 2 | macOS imzalama ve notarization | Sahip (Apple Developer hesabı) | İş akışı hazır |
| 3 | VS Code Marketplace ve JetBrains Marketplace yayını | Sahip (yayıncı hesapları) | Paketler hazır |
| 4 | Gerçek ortam doğrulamaları: Cursor, ACP editörü, Copilot CLI, Windows'ta VS Code eklentisi, IntelliJ paneli, gerçek bir PR'da GitHub Action, GitLab/Azure/Jenkins/Bitbucket şablonları | Sahip (kurulum ve hesaplar) | Adapter'lar ve testler hazır |
| 5 | Control plane'in yayına alınması ve kimlik sağlayıcısında SSO uygulama kaydı | Sahip (sunucu, TLS, IdP) | Hazır |
| 6 | SSO tablosunun PostgreSQL'de senaryo testi; K1–K13 commit'leri için Windows CI matrisi | Geliştirme | Yapılacak |
| 7 | Lisans kararı ve `serde_yaml` yerine bakımı süren bir YAML kütüphanesi | Sahip kararı | Bekliyor |

Tamamlanan yakın vade işleri (tek tık kurulum, Windows desteği, güvence seviyesi zorlaması,
waiver akışı, kurum policy dağıtımı, MCP araçları, Cursor adapter'ı, runtime izinleri, ACP proxy'si,
ölçüm paneli) Faz 3–9 satırlarında listelenir.

## 5. Platform fazları

Her fazın çıkış kriteri karşılanmadan bir sonrakine geçilmez.

Plan §23 Faz 0–9'u tanımlar. Faz 10, pazar karşılaştırmasından çıkan karar listesidir; Faz 11–13
planın tamamlanma ölçütlerinden (§24) ve agent kataloğunun (§6) kalan kısmından türetilmiş önerilerdir.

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
    F10["<b>Faz 10</b><br/>Kurumsal ölçek<br/>K1–K13"]:::done
    F11["<b>Faz 11</b><br/>v0.1 sürümü ve<br/>saha doğrulaması"]:::active
    F12["<b>Faz 12</b><br/>Katalog genişletme<br/>AI uzmanlar"]:::todo
    F13["<b>Faz 13</b><br/>Kurumsal<br/>operasyon"]:::todo
    F0 --> F1 --> F2 --> F3 --> F4 --> F5 --> F6 --> F7 --> F8 --> F9 --> F10 --> F11 --> F12 --> F13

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
| **10** | Kurumsal ölçek (pazar karşılaştırması, [enterprise-gap-analysis.md](enterprise-gap-analysis.md)) | Bağımlılık kabulü ✅, agent koruması ✅, prompt öncesi rehberlik ✅, `reportOnly` ✅, git notes AI atfı ✅, webhook/SIEM ✅, CWE/OWASP ve SOC 2 / ISO 27001 eşlemesi ✅, destek paketi ✅, token bütçesi ✅, SSO (OIDC) ✅, policy önerileri ✅, güvenlik borcu kampanyaları ✅, depolar arası etki ✅ | ✅ |
| **11** | v0.1 sürümü ve saha doğrulaması | Sürüm etiketi, imzalı paketler, iki marketplace, gerçek Cursor / ACP / Copilot CLI / Windows / PR doğrulamaları, control plane kurulumu (§4) | 🟡 |
| **12** | Katalog genişletme | AI uzman agent'lar (code review, kök neden analizi, test tasarımı; danışma düzeyinde, kararı yine deterministik gate verir), mutation testi, flaky test tespiti, erişilebilirlik (axe), veri gizliliği (PII), Kubernetes ve bulut posture, dokümantasyon tutarlılığı | ⏳ |
| **13** | Kurumsal operasyon | SCIM ile kullanıcı/takım eşitleme, control plane yüksek erişilebilirlik, lisans ve kullanım ölçümü, sunucu tarafı analiz provider'ı (SonarQube Server/Cloud), Java'sız Sonar köprüsü | ⏳ |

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
| Dağıtım (imzalı sürüm, marketplace) | 🟡 Faz 11, sahip adımları: [owner-actions.md](owner-actions.md) |

## 8. Açık riskler

| # | Risk | Azaltma |
|---|---|---|
| R1 | VS Code agent hooks Preview; Copilot davranışı değişebilir | Yetenek doğrulaması, `doctor` kontrolleri, sürüm uyumluluk matrisi |
| R2 | Yerel IDE analizi sunucu analizinden dar | Assurance seviyesinin UI ve audit'te gösterilmesi; connected mode; server analysis provider |
| R3 | Gateway oturum tespiti context compaction ile kopabilir | `x-qualityagent-conversation` başlığı; oturum `INTERRUPTED`; promotion gate korur |
| R4 | İstemciye özel final sinyalleri | İstemci başına final sinyali profilleri |
| R5 | Java / Docker bağımlılığı | MCP Server jar'ının otomatik kurulumu; uzun vadede yerel köprüyle doğrudan konuşan provider |
| R6 | Agent ekosistemi hızla değişiyor | Adapter katmanı ince tutuldu; yeni agent yalnızca bir eşleme ve katalog satırı |
