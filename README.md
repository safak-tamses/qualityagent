<div align="center">

# QualityAgent

### AI coding agent'ları için kurumsal kalite ve güvenlik orkestrasyon platformu

**AI'ın ürettiği hiçbir değişiklik, bağımsız doğrulamadan geçmeden kod tabanına ilerlemez.**

[![CI](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml/badge.svg)](https://github.com/safak-tamses/qualityagent/actions/workflows/ci.yml)
![Stage](https://img.shields.io/badge/stage-v0.1%20yay%C4%B1n%20%C3%B6ncesi-blue)
![Core](https://img.shields.io/badge/core-Rust%202024-orange)
![IDE](https://img.shields.io/badge/IDE-VS%20Code%20%7C%20IntelliJ-6f42c1)
![Agents](https://img.shields.io/badge/agents-Claude%20%7C%20Copilot%20%7C%20Local%20LLM-555)
![License](https://img.shields.io/badge/license-proprietary-lightgrey)

**Türkçe** · [English](README.en.md)

[Platform](#platform) ·
[Mimari](#platform-mimarisi) ·
[Agent kataloğu](#agent-kataloğu) ·
[Bugün çalışan](#bugün-çalışan) ·
[Kurumsal özellikler](#kurumsal-özellikler) ·
[Yol haritası](docs/roadmap.md) ·
[Dokümantasyon](#dokümantasyon)

</div>

---

## Problem

Yazılım ekipleri kodun giderek daha büyük bir kısmını AI coding agent'larına yazdırıyor: Claude
Code, GitHub Copilot, kurum içi LLM'ler. Bu agent'lar insanlardan çok daha hızlı kod üretiyor,
ama kurumların kalite ve güvenlik süreçleri bu hıza göre tasarlanmadı:

- Bir agent'ın "bitti" demesi kodun doğru, güvenli ya da kurum standartlarına uygun olduğu
  anlamına gelmez; agent kendi işini kendisi onaylıyor.
- Statik analiz, güvenlik taraması ve testler ancak PR ya da CI aşamasında çalışıyor. O noktada
  bağlam kaybolmuş, düzeltme pahalanmış oluyor.
- Her ekip, her agent ve her IDE için ayrı kurallar ve araçlar var; kurum genelinde tek bir
  kalite politikası ve denetim kanıtı yok.

## Platform

**QualityAgent, herhangi bir IDE veya coding agent ile çalışan; kod değişikliklerini izole bir
aday çalışma alanında doğrulayan, uzman agent'larla kalite ve güvenlik kontrolleri yapan,
sorunları aynı coding agent'a düzelttiren ve yalnızca bağımsız kalite kapısından geçen
değişiklikleri onaylı çalışma alanına aktaran kurumsal bir Agent Platform'udur.**

QualityAgent yeni bir SonarQube, Fortify, ESLint ya da test framework'ü yazmaz. Bu kanıtlanmış
motorları **tek bir kontrol düzleminde** birleştirir, AI agent'ların ürettiği kodu bu motorlarla
**geliştirme anında** doğrulatır ve bulguları **kodu yazan agent'a** düzelttirir.

```mermaid
flowchart LR
    Dev([Geliştirici]) -- prompt --> CA["Coding agent<br/>Claude · Copilot · ACP · Local LLM"]
    CA -- "değişiklik" --> Cand["İzole aday<br/>çalışma alanı"]
    Cand --> Core{"QualityAgent<br/>Core"}
    Core -- "policy'ye göre" --> V["Doğrulayıcılar<br/>statik analiz · SAST · SCA · secrets ·<br/>build · test · mimari · …"]
    V -- bulgular --> Core
    Core -- "FAIL: görev + kanıt" --> CA
    Core -- "PASS" --> Repo[("Onaylı kod")]
    Core -- "BLOCK / UNKNOWN" --> Stop["Geri alındı<br/>kanıt saklandı"]
    Core -. "audit, policy" .- CP["Enterprise<br/>Control Plane"]

    classDef core fill:#1f6feb,color:#fff,stroke:#1f6feb
    classDef ok fill:#2da44e,color:#fff,stroke:#2da44e
    classDef bad fill:#cf222e,color:#fff,stroke:#cf222e
    class Core core
    class Repo ok
    class Stop bad
```

Platform üç sorumluluğu kesin çizgilerle ayırır:

| Rol | Kim | Sorumluluk |
|---|---|---|
| **Coding Agent** | Claude Code, GitHub Copilot, ACP agent'ları, kurum içi agent'lar, QualityAgent Managed Runtime | Kodu planlar ve değiştirir |
| **QualityAgent Core** | Bu depo | Oturum, olay, değişiklik, policy, agent çalıştırma, düzeltme döngüsü ve nihai karar |
| **Quality Agents ve Tool Provider'lar** | Sonar, Fortify, SCA, linter'lar, test araçları + AI destekli uzmanlar | Bağımsız analiz, kök neden, düzeltme planı |

Bir coding agent'ın kendi yazdığı kodu onaylamasına hiçbir koşulda izin verilmez. Nihai karar,
deterministik doğrulayıcıların kanıtıyla çalışan **Quality Gate**'indir.

## Ürün ilkeleri

| İlke | Anlamı |
|---|---|
| **Deterministik doğrulama, AI destekli muhakeme** | Karar her zaman deterministik araçların kanıtına dayanır. AI bulguları yorumlar, kök nedeni açıklar ve düzeltme görevi üretir; ama "düzelttim" beyanı doğrulama sayılmaz. |
| **Platform bağımsızlığı** | Core IDE'ye gömülü değildir. Her coding agent ince bir adapter ile bağlanır; enforcement seviyesi her platformun gerçek yeteneğine göre belirlenir. |
| **Güvenli varsayılanlar** | Sonuç bilinmiyorsa "geçti" sayılmaz. Aday değişiklikler onaylanana kadar izoledir. Agent'lar en az yetkiyle çalışır. |
| **Eski borç ayrı, yeni değişiklik ayrı** | Varsayılan ölçüt "tüm depo sıfır bulgu" değil, "değişiklik yeni sorun getirmedi"dir. Eski kod tabanı işi durdurmaz. |
| **Denetlenebilirlik** | Her karar; hangi policy, hangi araç ve sürüm, hangi snapshot, hangi bulgu ve hangi agent talimatıyla verildiğiyle birlikte kaydedilir. |

## Platform mimarisi

```mermaid
flowchart TB
    subgraph DX["Geliştirici deneyimi"]
        direction LR
        vsc["VS Code"] ~~~ ij["IntelliJ"] ~~~ cli["CLI"] ~~~ web["Web Console"]
    end
    subgraph AD["Entegrasyon adapter'ları"]
        direction LR
        cc["Claude Code"] ~~~ cp["GitHub Copilot"] ~~~ acp["ACP agent'ları"] ~~~ llm["Local / şirket LLM'i"] ~~~ cicd["Git hook · CI/CD"]
    end
    subgraph CORE["QualityAgent Core"]
        direction TB
        c1["Session Manager · Change Tracker · Project Profiler"]
        c2["Policy Engine · Trigger Router · Orchestrator"]
        c3["Workspace Isolation · Agent Runtime · Tool Gateway"]
        c4["Finding Normalizer · Correlator · Remediation Coordinator"]
        c5["Independent Validator · Quality Gate · Promotion Controller"]
        c6["Audit · Secrets · Permissions · Budgets · Recovery"]
        c1 --> c2 --> c3 --> c4 --> c5
    end
    subgraph ECO["Agent ve araç ekosistemi"]
        direction LR
        det["Deterministik provider'lar<br/>Sonar · Fortify · SCA · Secrets ·<br/>Linters · Build · Tests · DAST"]
        ai["AI uzman agent'lar<br/>Mimari · Güvenlik muhakemesi · RCA ·<br/>Review · Test tasarımı · Remediation"]
        ent["Kurumsal sistemler<br/>Git · CI/CD · Issue tracker ·<br/>Policy repository · SIEM"]
    end
    DX --> AD -- "normalize yaşam döngüsü olayları" --> CORE --> ECO
```

- **Control plane** kararları yönetir: oturum, policy, agent seçimi, bütçe, bulgu korelasyonu,
  kalite kapısı ve audit.
- **Execution plane** işi yürütür: analiz araçları, build/test komutları, AI agent görevleri ve
  izole çalışma alanındaki değişiklikler.

Ayrıntılı bileşen, veri akışı ve dağıtım diyagramları: [docs/architecture.md](docs/architecture.md).

## Kalite döngüsü

Hangi doğrulayıcılar çalışırsa çalışsın, her AI değişikliği aynı döngüden geçer:

```mermaid
flowchart LR
    A["Agent turunu<br/>bitirmek ister"] --> B["Değişiklik seti<br/>+ snapshot hash'i"]
    B --> C["Policy: hangi<br/>doğrulayıcılar?"]
    C --> D["Bağımsız analiz<br/>(paralel provider'lar)"]
    D --> E["Baseline ile karşılaştır<br/>yalnızca yeni bulgular"]
    E --> F{"Quality Gate"}
    F -- PASS --> G["Promote"]
    F -- FAIL --> H["Aynı agent'a<br/>düzeltme görevi"] --> A
    F -- "limit / UNKNOWN" --> I["BLOCK + geri al"]
```

| Sonuç | Anlamı |
|---|---|
| **PASS** | Kanıt tam, engelleyen yeni bulgu yok → değişiklik onaylı alana aktarılır |
| **FAIL** | Yeni bulgu var → bulgular kanıtla birlikte aynı agent oturumuna görev olarak döner |
| **UNKNOWN** | Kanıt eksik (araç yok, analiz yarım, dosya değişti) → asla PASS sayılmaz |
| **WAIVED** | Policy izin verdi ve gerekçeli istisna yapıldı → audit'e yazılır |

Ayrıntılar: [docs/quality-loop.md](docs/quality-loop.md).

## Agent kataloğu

Platformun uzun vadeli kapsamı, dokuz alanda **73 uzman agent**'tır. Her agent yalnızca proje
profili, policy, tetikleyici ve yetenek eşleşmesi varsa çalışır.

| Alan | Örnek agent'lar |
|---|---|
| **Governance, requirements & risk** | Project Profiler, Change Impact, Threat Modeling, Architecture Review, Compliance & Evidence, Data Privacy |
| **Code quality & architecture** | Static Code Quality *(Sonar — MVP'de çalışıyor)*, Language Lint, Complexity & Duplication, Architecture Conformance, API Compatibility, Code Review |
| **Application security & DevSecOps** | SAST, SCA, Secret Detection, DAST, API Security, Container, IaC, Kubernetes, Cryptography, SBOM & License, Vulnerability Triage |
| **Test engineering** | Build & Compile, Unit Test, Integration, Contract, E2E/UI, Regression Selection, Coverage, Mutation, Flaky Test, Performance, Resilience |
| **Database & data** | Database Migration, SQL & Query Performance, Data Contract & Schema, Data Quality |
| **Build, release & supply chain** | Build Reproducibility, Artifact Integrity, Dependency Policy, Release Readiness, Deployment Safety |
| **Documentation & DX** | Documentation Consistency, API Documentation, ADR, Onboarding |
| **Operations & reliability** | Observability, SLO & Reliability, Logging & Audit, Runbook Readiness, Cost Efficiency |
| **Teknolojiye özel** | Mobile, Frontend, Backend Service, AI/ML Model Quality, LLM Application Security |

Yatırım önceliği dört katmanda ilerler:

| Katman | Kapsam |
|---|---|
| **Tier 0 — Core Assurance** | Build, lint, Sonar, secret detection, unit test, SCA, Quality Gate |
| **Tier 1 — Engineering Quality** | Mimari, API uyumluluğu, entegrasyon testleri, coverage, dokümantasyon |
| **Tier 2 — Security & Release** | Fortify/SAST, DAST, container/IaC, SBOM, release readiness |
| **Tier 3 — Enterprise & Runtime** | Compliance kanıtı, SLO, operasyon, cloud posture, ileri performans |

Her agent sürümlenmiş bir **manifest** ile tanımlanır (tetikleyiciler, girdiler, çıktılar,
izinler, limitler). Kurumlar kendi agent'larını **Agent SDK** ile yazıp private registry'de
dağıtabilir. Tam katalog: [platform planı §6](qualityagent-ultimate-platform-plan.md#6-nihai-agent-kataloğu).

## Enforcement modları

| Mod | Garanti | Ne zaman |
|---|---|---|
| **Strict** | Doğrulanmamış hiçbir değişiklik ana çalışma alanına **yazılmaz** | Agent izole çalışma alanında çalıştırılabiliyor ve Stop yakalama + aynı oturuma geri bildirim destekliyor |
| **Assisted** | Değişiklik ana alana yazılır; BLOCK olursa **geri alınır** | Agent açık çalışma alanına yazıyor (ör. Copilot) |
| **Advisory** | Bulgular gösterilir, engelleme yok | Yaşam döngüsü yakalanamayan entegrasyonlar |

Mod her entegrasyonun **gerçek** yeteneğinden hesaplanır; hiçbir entegrasyon desteklemediği bir
güvenceyle pazarlanmaz. Ayrıntılar: [docs/integrations.md](docs/integrations.md).

## Dağıtım modelleri

| Model | Açıklama |
|---|---|
| **Local Developer** | Core, geliştirici makinesinde çalışır; kod makineden çıkmaz |
| **Hybrid** | Yerel runner kodu ve hassas veriyi kurum ağında tutar; merkezi sunucu policy, katalog, lisans ve audit'i yönetir |
| **Enterprise Managed** | Merkezi policy, kimlik (SSO), RBAC, audit ve raporlama; çok kiracılı control plane |
| **CI/CD** | Aynı policy ve gate sözleşmesi pipeline'da; IDE'deki PASS farklı bir commit için geçerli sayılmaz |

---

## Bugün çalışan

Platform planının on fazı (Faz 0–9) ve kurumsal ölçek karar listesi (K1–K13) **tamamlandı**:
272 Rust testi, her commit'te fmt + clippy `-D warnings` + test CI'ı. Sonar-first MVP ile
başlayan Core artık 17 yerleşik doğrulayıcıyı, kurum control plane'ini ve prompt'tan release'e
kanıt zincirini çalıştırır. Sırada **v0.1 sürümü ve gerçek ortam doğrulamaları** var
([yol haritası](docs/roadmap.md#2-şu-an-neredeyiz), görsel hali: `docs/roadmap.html`).

| | Platform hedefi | Bugün |
|---|---|---|
| Doğrulayıcılar | 73 agent, deterministik + AI | SonarQube for IDE, secrets, SAST, SCA + SBOM, bağımlılık kabulü, agent koruması, container/IaC, mimari, API uyumluluğu, coverage, test zorunluluğu, migration, performans, operasyon, threat model, hotspot; harici `qualityagent-v1` / SARIF / MCP doğrulayıcıları ✅. AI uzman agent'lar planlı |
| Coding agent'lar | Tüm büyük agent aileleri, ACP, MCP | Claude Code (chat + CLI), Copilot (VS Code + CLI), Cursor ⚠, ACP agent'ları (`qualityagent acp`), MCP (`qualityagent mcp`, `protocol: mcp` doğrulayıcıları), OpenAI-compatible istemciler, Managed Runtime ✅ |
| Enforcement | Strict / Assisted / Advisory | Üçü de ✅ |
| Policy | Platform → enterprise → team → repo → session | Katmanlar ve kilitler, kurum policy'si (MDM / `policy pull`), control plane rollout, kademeli zorlama (`reportOnly`) ✅ |
| Arayüz | IDE + web console | VS Code paneli ✅, IntelliJ ✅, CLI ✅, web console + SSO (OIDC) ✅ |
| Audit | Merkezi, evidence export | Yerel SQLite, control plane (SQLite/PostgreSQL), kanıt paketi (SOC 2 / ISO 27001 / NIST SSDF eşlemeli), webhook + SIEM akışı, git notes AI atfı ✅ |
| Dağıtım | Local / hybrid / enterprise / CI | Local ✅, CI/CD (GitHub, GitLab, Azure, Jenkins, Bitbucket) ✅, control plane ✅; imzalı sürüm ve marketplace [sahip adımı](docs/owner-actions.md) |

### Desteklenen agent'lar

| Agent | Yüzey | Mod | Geri bildirim kanalı |
|---|---|---|---|
| Claude Code | Chat paneli + CLI | **Strict** / Assisted | `Stop` hook → `decision: block` |
| GitHub Copilot | VS Code agent modu | Assisted | VS Code agent hooks |
| GitHub Copilot CLI | Terminal | Assisted | `agentStop` hook |
| Local / şirket LLM'i | Continue, Cline, Roo, Aider… | Assisted | LLM Gateway final cevabı tutar, görevi enjekte eder |
| QualityAgent Managed Runtime | VS Code, IntelliJ, CLI | **Strict** | Yerleşik agent döngüsü |

### Hızlı başlangıç

**Gereksinimler:** macOS ya da Linux, Rust 1.89+, git, Java 21, VS Code ve
[SonarQube for IDE](https://marketplace.visualstudio.com/items?itemName=SonarSource.sonarlint-vscode).

```bash
git clone https://github.com/safak-tamses/qualityagent.git && cd qualityagent
./scripts/install.sh                                            # qualityagent, qa-hook, qa-spike
code --install-extension extensions/vscode-qualityagent/dist/qualityagent-0.1.0.vsix
qualityagent doctor
```

VS Code'da bir git projesi açın, kenar çubuğundaki **QualityAgent** panelinde agent'ınızı
(**Copilot**, **Claude** ya da **Local LLM**) seçin ve **Quality Gate**'i **ON** yapın. Bundan
sonra o agent'ın yazdığı her kod Sonar'dan geçer; bulgu varsa agent düzeltmeden işi bitiremez.

Tam kurulum ve ilk test: [docs/getting-started.md](docs/getting-started.md).

### Doğrulanmış

Her entegrasyon varsayımı gerçek araçlarla test edildi: SonarQube for IDE (VS Code ve IntelliJ,
yerel ve connected mode), SonarQube MCP Server 1.34, Claude Code, GitHub Copilot, Continue ve
Cline. Bu testlerde bulunan üç fail-open açığı kapatıldı. Kanıtlar:
[docs/phase0-results.md](docs/phase0-results.md).

## Yol haritası

```mermaid
flowchart LR
    F0["Faz 0<br/>Sözleşmeler ve<br/>doğrulama"]:::done --> F1["Faz 1<br/>Core<br/>Foundation"]:::done --> F2["Faz 2<br/>Sonar-first<br/>MVP"]:::done --> F3["Faz 3<br/>Agent ve IDE<br/>adapter'ları"]:::done --> F4["Faz 4<br/>Quality<br/>Agents"]:::done --> F5["Faz 5<br/>Security &<br/>Enterprise"]:::done --> F6["Faz 6<br/>Test, mimari,<br/>operasyon"]:::done --> F7["Faz 7<br/>Enterprise<br/>Control Plane"]:::done --> F8["Faz 8<br/>Agent SDK ve<br/>ekosistem"]:::done --> F9["Faz 9<br/>Lifecycle<br/>governance"]:::done
    F9 --> F10["Faz 10<br/>Kurumsal ölçek<br/>K1–K13"]:::done --> F11["Faz 11<br/>v0.1 sürümü ve<br/>saha doğrulaması"]:::active --> F12["Faz 12<br/>Katalog genişletme<br/>AI uzmanlar"]:::todo --> F13["Faz 13<br/>Kurumsal<br/>operasyon"]:::todo

    classDef done fill:#2da44e,color:#fff,stroke:#2da44e
    classDef active fill:#bf8700,color:#fff,stroke:#bf8700
    classDef todo fill:#eaeef2,color:#24292f,stroke:#8c959f
```

| Faz | Hedef | Durum |
|---|---|---|
| 0–2 | Sözleşmeler, Core, Sonar-first MVP | ✅ Tamamlandı |
| 3 | Coding agent ve IDE adapter'ları (Claude, Copilot, Cursor ⚠, ACP, MCP, VS Code, IntelliJ, Managed Runtime) | ✅ Tamamlandı (Cursor ve ACP gerçek ortamda doğrulanacak) |
| 4 | Çoklu doğrulama: secret taraması ✅, SAST ✅, paralel doğrulayıcılar ✅, bulgu korelasyonu ✅, profiller ✅, build/lint/test ✅, değişen satır coverage'ı ✅, SCA + SBOM ✅, mimari kurallar ✅, API uyumluluğu ✅ | ✅ Tamamlandı |
| 5 | Güvenlik ve kurum: SAST ✅, Fortify/DAST (SARIF) ✅, container/IaC (Trivy) ✅, SBOM ✅, threat model gate'i ✅, waiver onaylayıcı RBAC'ı ✅, Vault ✅, compliance kanıtı ✅ | ✅ Tamamlandı |
| 6 | Test, mimari ve operasyon: test zorunluluğu, regresyon seçimi, etki grafiği, performans, migration, SLO/runbook | ✅ Tamamlandı |
| 7 | Kurum control plane'i: çok kiracılı sunucu (SQLite/PostgreSQL), web console, policy rollout, özel agent kaydı, trend dashboard'u | ✅ Tamamlandı |
| 8 | Genişletilebilir platform: Provider SDK v1, Agent SDK (Python/TypeScript), imzalı plugin'ler, registry, uyumluluk test seti, izin sandbox'ı | ✅ Tamamlandı |
| 9 | Prompt'tan production'a: PR/merge gate ve CI/CD adapter'ları ([ci.md](docs/ci.md)), artifact provenance, release readiness, production telemetrisiyle geri besleme ([lifecycle.md](docs/lifecycle.md)) | ✅ Tamamlandı |
| 10 | Kurumsal ölçek: pazar karşılaştırmasından çıkan 13 karar ([enterprise-gap-analysis.md](docs/enterprise-gap-analysis.md)) | ✅ Tamamlandı |
| 11 | v0.1 sürümü: imzalı paketler, marketplace, Cursor / ACP / Copilot CLI / Windows / gerçek PR doğrulamaları ([owner-actions.md](docs/owner-actions.md)) | 🟡 Şu an |
| 12 | Katalog genişletme: AI uzman agent'lar (code review, kök neden, test tasarımı), mutation ve flaky test, erişilebilirlik, veri gizliliği | ⏳ Planlı |
| 13 | Kurumsal operasyon: SCIM, yüksek erişilebilirlik, lisans ve kullanım ölçümü, sunucu tarafı analiz provider'ı | ⏳ Planlı |

Ayrıntılar, yakın vade öncelikleri ve ürün paketleri: [docs/roadmap.md](docs/roadmap.md).
Görsel yol haritası: [docs/roadmap.html](docs/roadmap.html) (`python3 -m http.server 3001 --directory docs`).

## Kurumsal özellikler

Pazardaki benzer ürünler (Sonar, Snyk, Codacy, Qodo, Semgrep, Checkmarx, GitHub, CodeRabbit,
Endor Labs, Veracode, Apiiro, Git AI) karşılaştırıldı; çıkan karar listesi uygulandı:

| # | Özellik | Komut / ayar |
|---|---|---|
| K1 | Bağımlılık kabulü: izin/yasak listesi, typosquat, registry'de olmayan ya da çok yeni paket, zararlı paket (OSV `MAL-`) | `dependencies` |
| K2 | Agent koruması: görünmez Unicode, agent ayar dosyaları, izinsiz MCP sunucusu ve model adresi | `agent-guard` |
| K3 | Prompt öncesi rehberlik: etkin policy ve depoda en sık engelleyen kurallar ilk prompt'a eklenir | `promptGuidance` |
| K4 | Kademeli zorlama: kural önce yalnızca raporlanır, sonra engeller | `reportOnly` |
| K5 | AI atfı: hangi commit'i hangi agent yazdı, gate kararıyla birlikte git notes'ta | `qualityagent notes` |
| K6 | Bildirimler (webhook, Slack, dosya; HMAC imzalı) ve SIEM için audit akışı | `notifications`, `/v1/audit?since=` |
| K7 | Bulgulara CWE ve OWASP etiketi; kanıt paketinde SOC 2, ISO 27001, NIST SSDF, EU AI Act eşlemesi | `qualityagent evidence` |
| K8 | Secret ve kaynak kod içermeyen destek paketi | `qualityagent doctor --bundle` |
| K9 | Gateway turlarında token kullanımı ve düzeltme bütçesi | `maxRepairTokens`, `qualityagent metrics` |
| K10 | Control plane'e SSO (OIDC; Okta, Entra ID, Google) | `/v1/sso` |
| K11 | Audit kayıtlarından policy önerileri | `qualityagent policy suggest` |
| K12 | Eski bulguları gruplar halinde agent'a düzelttiren kampanyalar | `qualityagent campaign` |
| K13 | Bir kütüphane değişikliğinin tüketici depolara etkisi (tavsiye) | `qualityagent impact --consumer` |

## Dokümantasyon

| Belge | İçerik |
|---|---|
| [Platform planı](qualityagent-ultimate-platform-plan.md) | Nihai ürün vizyonu ve uçtan uca sistem planı |
| [Yol haritası](docs/roadmap.md) | Mevcut faz, sıradaki işler, platform fazları, ürün paketleri |
| [Görsel yol haritası](docs/roadmap.html) | Nerede olduğumuz, sıradaki adımlar ve agent kataloğu kapsamı, tek sayfada |
| [Kurumsal karşılaştırma](docs/enterprise-gap-analysis.md) | Pazar araştırması, K1–K13 karar listesi, kaynaklar |
| [Sahip adımları](docs/owner-actions.md) | Hesap, sertifika ya da karar gerektiren, yazılımla bitirilemeyen işler |
| [Mimari](docs/architecture.md) | Sistem bağlamı, bileşenler, crate'ler, veri akışı, dağıtım |
| [Kalite döngüsü](docs/quality-loop.md) | Doğrulama hattı, gate kararı, baseline, düzeltme döngüsü, durum makinesi |
| [Entegrasyonlar](docs/integrations.md) | Agent başına akış, izolasyon, enforcement modları |
| [CI/PR gate](docs/ci.md) | `qualityagent ci`, GitHub Action, SARIF, çıkış kodları |
| [Doğrulayıcılar ve SDK](docs/validators.md) | Yerleşik doğrulayıcılar, build/test komutları, harici doğrulayıcı sözleşmesi |
| [Güvenlik](docs/security.md) | Tehdit modeli, güven sınırları, fail-closed tasarım |
| [Başlangıç](docs/getting-started.md) | Kurulum, VS Code paneli, CLI, sorun giderme |
| [Konfigürasyon](docs/configuration.md) | Policy katmanları ve tüm ayarlar |
| [İşletim](docs/operations.md) | Kurtarma, yükseltme, saklama süresi, ölçütler |
| [Geliştirme](docs/development.md) | Derleme, test, yeni doğrulayıcı ve agent ekleme |
| [Entegrasyon sözleşmeleri](docs/integration-contracts.md) | `/v1` API, hook, gateway ve provider sözleşmeleri |
| [Control plane](docs/control-plane.md) | Çok kiracılı sunucu, web console, SSO, policy rollout, audit akışı |
| [Yaşam döngüsü](docs/lifecycle.md) | Provenance, release readiness, production geri beslemesi, AI atfı, kampanyalar |
| [Plugin'ler](docs/plugins.md) ve [Agent SDK](docs/agent-sdk.md) | İmzalı doğrulayıcı plugin'leri, registry, sandbox; Python/TypeScript SDK |
| [MVP teknik tasarımı](qualityagent-sonar-first-mvp-tasarimi.md) | Sonar-first MVP tasarımı (v1.2) |
| [ADR'ler](docs/adr/) | Mimari karar kayıtları |
| [Phase 0 sonuçları](docs/phase0-results.md) | Gerçek araçlarla doğrulama kanıtları |

## Depo yapısı

```text
core/crates/       Platform Core: domain, policy, session, workspace, findings, provider SPI,
                   gate, remediation, audit, ipc, orchestrator, agent runtime
core/apps/         qualityagent daemon + CLI, qualityagent-control-plane
adapters/          Coding agent adapter'ları: hook'lar (Claude, Copilot, Cursor), LLM Gateway, CI şablonları
providers/         Doğrulayıcılar: sonar-ide-bridge, secrets, sast, sca, dependencies, agent-guard, iac, …
extensions/        VS Code (TypeScript) ve IntelliJ (Kotlin) eklentileri
schemas/           Rust tiplerinden üretilen JSON Schema sözleşmeleri
agents/manifests/  Agent manifest'leri
docs/              Mimari, sözleşmeler, ADR'ler, yol haritası
```

## Lisans

Telif hakkı © 2026 QualityAgent. Tüm hakları saklıdır. Bu yazılım tescillidir; yazılı izin
olmadan kopyalanamaz, dağıtılamaz ve türev çalışmalarda kullanılamaz.

SonarQube, SonarQube for IDE ve SonarQube MCP Server, SonarSource SA'nın ürünleridir.
QualityAgent bu ürünleri resmi arayüzleri üzerinden kullanır ve SonarSource ile bağlantılı
değildir. Diğer ürün adları sahiplerinin ticari markalarıdır.
