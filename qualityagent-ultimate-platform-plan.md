# QualityAgent — Nihai Ürün Vizyonu ve Uçtan Uca Sistem Planı

> **Belge türü:** Ürün vizyonu, hedef mimari, teknik tasarım ve aşamalı uygulama yol haritası  
> **Ürün:** QualityAgent  
> **İlk dikey dilim:** Sonar-first Quality Enforcement  
> **Nihai hedef:** IDE, coding agent, model sağlayıcısı ve analiz motorundan bağımsız; kurumsal yazılım geliştirme yaşam döngüsünde kalite, güvenlik, mimari, test ve yönetişim denetimini otomatik yürüten genişletilebilir Agent Platform

---

## 1. Yönetici özeti

QualityAgent, yazılım geliştirme sırasında üretilen değişiklikleri yalnızca raporlayan bir analiz aracı değildir. Kullanıcının veya bir AI coding agent'ın başlattığı işi izleyen, değişen kodu uygun kalite ve güvenlik uzmanlarına yönlendiren, bulunan problemleri aynı coding agent'a geri besleyerek düzelttiren, bağımsız araçlarla yeniden doğrulayan ve tanımlı politikalar karşılanmadan değişikliklerin ilerlemesine izin vermeyen bir **kalite güvence ve agent orkestrasyon platformudur**.

Ürünün temel farkı yeni bir SonarQube, Fortify, ESLint veya test framework'ü yazmak değildir. Bu mevcut ve doğrulanabilir motorları tek bir kontrol düzleminde bir araya getirip AI ile yorumlama, kök neden analizi, düzeltme planlama ve kontrollü otomasyonu birleştirmektir.

### 1.1 Nihai ürünün tek cümlelik tanımı

**QualityAgent, herhangi bir IDE veya coding agent ile çalışan; kod değişikliklerini izole bir aday çalışma alanında doğrulayan, uzman agent'larla kalite ve güvenlik kontrolleri yapan, sorunları otomatik düzelttiren ve yalnızca bağımsız kalite kapısından geçen değişiklikleri onaylı çalışma alanına aktaran kurumsal bir Agent Platform'dur.**

### 1.2 Ürünün temel sonuçları

- AI tarafından üretilen kod, yalnızca modelin “tamamlandı” demesiyle tamamlanmış sayılmaz.
- Yeni değişiklikler, proje için geçerli kalite ve güvenlik politikalarından geçer.
- Tespit edilen bulgular rapor olarak bırakılmaz; uygun olduğunda coding agent'a görev ve kanıt olarak geri verilir.
- Her düzeltmeden sonra aynı aday kod sürümü yeniden doğrulanır.
- Doğrulama başarısızsa, eksikse veya teknik olarak tamamlanamıyorsa değişiklik başarılı olarak işaretlenmez.
- Eski kod tabanındaki tüm borçları tek seferde düzeltmek yerine, varsayılan olarak yeni veya değişiklikten kaynaklanan problemler kontrol edilir.
- Kurum kendi agent'larını, kurallarını, araç adaptörlerini ve kalite profillerini ekleyebilir.
- Farklı coding agent'lar, IDE'ler ve LLM sağlayıcıları tek bir ortak kalite kontrol düzlemine bağlanabilir.

### 1.3 Ürün sınırları

QualityAgent üç farklı sorumluluğu birbirinden ayırır:

1. **Coding Agent:** Claude Code, GitHub Copilot, JetBrains üzerinden kullanılan ACP agent'ı, kurum içi agent veya QualityAgent'ın kendi coding runtime'ı gibi kodu planlayan ve değiştiren aktör.
2. **QualityAgent Core:** Oturumları, olayları, değişiklikleri, politikaları, agent çalıştırmalarını, tekrar döngülerini ve nihai kararları yöneten kontrol düzlemi.
3. **Quality Agents ve Tool Providers:** Sonar, Fortify, ESLint, test araçları gibi deterministik analiz motorları ile mimari inceleme, kök neden analizi ve remediation koordinasyonu yapan AI destekli uzmanlar.

Bu ayrım korunmalıdır. Bir coding agent'ın kendi yazdığı kodu kendi başına onaylamasına izin verilmez; nihai karar bağımsız doğrulama ve Quality Gate tarafından verilir.

---

## 2. Ürün prensipleri

### 2.1 Deterministik doğrulama, AI destekli muhakeme

- Derleme, statik analiz, test, bağımlılık taraması ve benzeri kontroller mümkün olduğunda mevcut deterministik araçlarla yapılır.
- AI; bulguları bağlama göre sınıflandırır, ilişkili kodu bulur, kök nedeni açıklar, düzeltme stratejisi önerir ve coding agent'a uygulanabilir görevler üretir.
- AI tarafından yapılan bir açıklama veya “düzeldi” beyanı doğrulama sonucu olarak kabul edilmez.
- Her remediation adımından sonra bağımsız doğrulama yeniden çalıştırılır.

### 2.2 Platform bağımsızlığı

- Core, VS Code veya IntelliJ eklentisinin içine gömülmez.
- IDE eklentileri kullanıcı arayüzü, IDE olayları ve yerel entegrasyon görevleri için ince istemciler olarak kalır.
- Her coding agent için ayrı adapter yazılır; QualityAgent'ın karar mantığı bu adapter'ların içine kopyalanmaz.
- Desteklenen her platform için aynı seviyede enforcement varsayılmaz. Yetenekler keşfedilir ve güvence modu buna göre seçilir.

### 2.3 Güvenli varsayılanlar

- Analiz sonucu bilinmiyorsa “geçti” kabul edilmez.
- Araç bağlantısı yoksa, analiz yarıda kaldıysa veya değişen dosyaların tamamı doğrulanmadıysa Strict modda geçiş yapılmaz.
- Aday değişiklikler, onaylanana kadar izole edilir.
- Agent'ların yetkileri en az ayrıcalık prensibiyle sınırlandırılır.
- Yıkıcı komutlar, dış ağ erişimi, dosya erişimi ve sır/veri kullanımı politika ile kontrol edilir.

### 2.4 Eski borcu yeni değişiklikten ayırma

Varsayılan başarı ölçütü tüm repository'nin sıfır bulguya sahip olması değildir. Başarı ölçütü; tanımlı kapsamdaki değişikliklerin analiz edilmiş olması ve yeni/değişiklik kaynaklı engelleyici bulgu bırakılmamasıdır. Kurum isterse ayrıca tüm proje kalite kapısını zorunlu kılabilir.

### 2.5 Denetlenebilirlik

Her karar; hangi politika, hangi araç ve sürüm, hangi dosya snapshot'ı, hangi bulgu, hangi agent talimatı ve hangi doğrulama sonucu üzerinden verildiğiyle birlikte kaydedilir.

---

## 3. Nihai sistemin yüksek seviyeli mimarisi

```text
┌───────────────────────────────────────────────────────────────────────┐
│                          Developer Experience                         │
│  VS Code Extension | IntelliJ Plugin | CLI | Desktop/Web Console      │
└──────────────────────────────────┬────────────────────────────────────┘
                                   │
┌──────────────────────────────────▼────────────────────────────────────┐
│                      Integration & Control Adapters                   │
│ Claude Code | GitHub Copilot | ACP Agents | MCP Clients | Ollama       │
│ IDE Events | Git Hooks | CI/CD | Custom Coding Runtime                 │
└──────────────────────────────────┬────────────────────────────────────┘
                                   │ Normalized lifecycle events
┌──────────────────────────────────▼────────────────────────────────────┐
│                         QUALITYAGENT CORE                             │
│                                                                       │
│  Session Manager ─ Change Tracker ─ Project Profiler                  │
│         │                │                 │                           │
│  Policy Engine ─ Trigger Router ─ Orchestrator / Scheduler            │
│         │                │                 │                           │
│  Workspace Isolation ─ Agent Runtime ─ Tool Gateway                   │
│         │                │                 │                           │
│  Finding Normalizer ─ Context Builder ─ Remediation Coordinator       │
│         │                │                 │                           │
│  Independent Validator ─ Quality Gate ─ Promotion Controller          │
│                                                                       │
│  Audit / Telemetry / Secrets / Permissions / Budgets / Recovery        │
└──────────────────────────────────┬────────────────────────────────────┘
                                   │
┌──────────────────────────────────▼────────────────────────────────────┐
│                     AGENT & TOOL ECOSYSTEM                            │
│                                                                       │
│ Deterministic providers:                                               │
│ Sonar | Fortify | SCA | Secrets | Linters | Build | Tests | DAST       │
│                                                                       │
│ AI specialist agents:                                                  │
│ Architecture | Requirements | Security reasoning | RCA | Review        │
│ Test design | Data | Documentation | Reliability | Remediation         │
│                                                                       │
│ Enterprise systems:                                                    │
│ Git | CI/CD | Issue tracker | CMDB | Policy repository | SIEM           │
└───────────────────────────────────────────────────────────────────────┘
```

### 3.1 Control plane ve execution plane

**Control Plane** kararları ve yaşam döngüsünü yönetir: oturum, politika, agent seçimi, planlama, bütçe, bulgu korelasyonu, kalite kapısı ve audit.

**Execution Plane** gerçek işleri yürütür: analiz araçları, build/test komutları, AI agent görevleri ve izole çalışma alanındaki dosya değişiklikleri.

Bu iki düzlemin ayrılması; agent'ların birbiri üzerinde kontrol sahibi olmasını önler, güvenlik sınırlarını sadeleştirir ve aynı Core'un farklı deployment modellerinde kullanılmasını sağlar.

### 3.2 Nihai ürünün dağıtım biçimleri

1. **Local Developer Mode:** Core kullanıcının makinesinde çalışır. IDE eklentisi ve yerel coding agent ile haberleşir.
2. **Enterprise Managed Mode:** Politika, agent kataloğu, kimlik, audit ve raporlama merkezi yönetilir; analiz ve dosya işlemleri yine yerel runner üzerinde kalabilir.
3. **Hybrid Mode:** Yerel Core/runner kodu ve hassas veriyi kurum ağından çıkarmadan çalışır; merkezi sunucu politika, katalog, lisans, telemetri ve kurumsal yönetimi sağlar.
4. **CI/CD Mode:** Aynı politika ve validator kontratları pipeline'da tekrar kullanılır. IDE'deki başarılı sonuç, farklı bir commit veya snapshot için otomatik olarak geçerli sayılmaz.

---

## 4. Core modülleri ve sorumlulukları

| Modül | Ana sorumluluk | Kritik çıktı |
|---|---|---|
| Integration Gateway | IDE ve coding agent olaylarını normalize etmek | Normalized Event |
| Session Manager | Kullanıcı isteği ve coding-agent oturumunu takip etmek | Session State |
| Project Profiler | Dil, framework, build sistemi, modül ve teknoloji haritasını çıkarmak | Project Profile |
| Change Tracker | Değişen dosya, satır, sembol, diff ve snapshot tespiti | Change Set |
| Workspace Manager | Aday değişiklikleri izole etmek ve terfi/geri alma işlemleri | Candidate Workspace |
| Policy Engine | Hangi kontrollerin ne zaman ve hangi modda çalışacağını belirlemek | Policy Decision |
| Trigger Router | Olayı ilgili agent ve provider'lara yönlendirmek | Execution Plan |
| Agent Registry | Agent ve provider metadata, sürüm, yetenek ve izinlerini tutmak | Agent Manifest |
| Agent Runtime | Agent görevlerini yaşam döngüsü, timeout ve bütçeyle çalıştırmak | Agent Run |
| Tool Gateway | MCP, CLI, API ve özel araçları izin denetimiyle sunmak | Tool Result |
| Context Builder | Agent'a gereken en küçük, yeterli ve güvenli bağlamı hazırlamak | Context Package |
| Finding Normalizer | Farklı araç bulgularını ortak modele çevirmek | Finding |
| Finding Correlator | Aynı problemi farklı kaynaklardan gelen bulgularla birleştirmek | Correlated Finding |
| Remediation Coordinator | Bulguları gruplayıp uygun coding agent'a görev vermek | Remediation Task |
| Validation Engine | Düzeltmeyi bağımsız araçlarla yeniden doğrulamak | Validation Result |
| Quality Gate | Politika gereksinimleri karşılandı mı kararını vermek | Gate Decision |
| Promotion Controller | Onaylanan aday değişiklikleri hedef branch/workspace'e aktarmak | Promotion Result |
| Audit & Telemetry | İşlem geçmişi, metrik ve denetim kanıtı üretmek | Audit Event |
| Secrets & Identity | Kimlik bilgisi, token ve agent yetkilerini yönetmek | Credential / Grant |
| Recovery Manager | Kesinti, zaman aşımı, çökme ve yarım kalmış işlemleri yönetmek | Recovery State |

### 4.1 Integration Gateway

Her entegrasyon kendi platformunun olaylarını ortak event modeline çevirir. Örneğin `postToolUse`, `agentStop`, IDE dosya değişikliği ve MCP tool çağrısı farklı kaynaklardan gelse de Core bunları standart bir olay zarfı olarak alır.

Adapter şu bilgileri sağlamalıdır:

- platform ve sürüm;
- oturum/turn/tool çağrısı kimliği;
- olay türü ve zaman damgası;
- çalışma dizini ve repository kimliği;
- araç adı ve mümkünse argüman özeti;
- bloklama/izin verme yeteneği;
- stop/continuation kontrolü yeteneği;
- değişiklikleri izole alana yönlendirme yeteneği;
- timeout ve hata durumunda platformun davranışı.

### 4.2 Session Manager

Bir kullanıcının tek bir prompt'u birden çok agent turuna, araç çağrısına ve remediation döngüsüne dönüşebilir. Session Manager bunları tek bir izlenebilir işlem altında tutar.

Önerilen durumlar:

`CREATED → ACTIVE → VALIDATING → REMEDIATING → REVALIDATING → PASSED / BLOCKED / NEEDS_APPROVAL / FAILED / CANCELLED`

Bir oturumun kullanıcı tarafından iptal edilmesi ile kalite kapısının başarısız olması ayrı durumlar olmalıdır.

### 4.3 Project Profiler

Projeyi tekrar tekrar sıfırdan keşfetmek yerine cache'lenebilir bir profil çıkarır:

- diller ve sürümleri;
- framework ve runtime;
- build/test komutları;
- package/dependency manager;
- monorepo ve modül ilişkileri;
- test klasörleri ve test stratejisi;
- Sonar project key ve kalite profili;
- formatter/linter konfigürasyonları;
- veri tabanı ve migration yapısı;
- API sözleşmeleri;
- mimari sınırlar ve sahiplik bilgisi.

Profil güvenilir kaynaktan gelmeyen repo talimatlarını doğrudan güvenilir politika olarak kabul etmemelidir. Repository içindeki dosyalar bağlam verisidir; güvenlik politikası değildir.

### 4.4 Change Tracker

Değişikliklerin kapsamı yalnızca dosya adlarına göre belirlenmemelidir. İdeal olarak şu seviyeleri desteklemelidir:

1. Repository ve branch
2. Dosya
3. Diff hunk / satır aralığı
4. Sembol, fonksiyon veya sınıf
5. Bağımlı dosyalar ve etki alanı

Her analiz, değişmez bir `snapshot_id` veya içerik hash'i ile ilişkilendirilir. Analiz sırasında dosyalar yeniden değiştiyse eski analiz sonucu yeni dosya durumuna uygulanamaz.

### 4.5 Workspace Manager

Strict Enforcement için zorunlu altyapı bileşenidir. Tercih edilen yöntem Git Worktree veya eşdeğer izole candidate workspace kullanmaktır.

- Kullanıcı çalışma alanının başlangıç durumu kaydedilir.
- Coding agent değişiklikleri candidate workspace'e yönlendirilir.
- QualityAgent validator'ları aynı candidate snapshot üzerinde çalışır.
- Gate geçerse promotion controller değişiklikleri hedefe aktarır.
- Gate geçmezse aday değişiklikler korunur ancak onaylı workspace'e alınmaz.
- Çakışma veya kullanıcı tarafından paralel değişiklik yapılması halinde otomatik overwrite yapılmaz; conflict state oluşturulur.

Git Worktree kullanılamayan platformlarda staging overlay, patch queue veya kontrollü dosya kopyası uygulanabilir; bu yöntemlerin güvence seviyesi ayrıca belirtilmelidir.

---

## 5. Agent modeli: Agent, tool ve workflow ayrımı

QualityAgent içinde “agent” kelimesi her script veya komut için kullanılmamalıdır. Net sorumluluk ayrımı olmalıdır.

### 5.1 Dört çalışma türü

| Tür | Açıklama | Örnek |
|---|---|---|
| Deterministic Tool | Aynı girdide tekrarlanabilir kontrol veya işlem | Sonar Scanner, ESLint, Maven test |
| Analyzer Agent | Tool çalıştırır, bulguları toplar ve normalize eder | Sonar Quality Agent |
| Reasoning Agent | Bağlam üzerinde analiz ve karar desteği üretir | Architecture Review Agent |
| Remediation Agent | Kontrollü şekilde düzeltme yapar veya coding agent'a iş verir | Sonar Remediation Coordinator |

Bir agent birden fazla tool kullanabilir. Tool tek başına agent olmak zorunda değildir. Orchestrator ise uzman agent değildir; iş akışı ve policy kararlarının sahibidir.

### 5.2 Agent'ın standart yaşam döngüsü

1. Registry'den seçilir ve manifest doğrulanır.
2. Policy Engine yetki ve kapsam kontrolü yapar.
3. Agent'a görev ve sınırları tanımlayan context package verilir.
4. Agent çalışır; ilerleme ve tool kullanımları kaydedilir.
5. Çıktı ortak schema'ya çevrilir.
6. Sonuç bağımsız olarak doğrulanır.
7. Agent state ve kaynakları temizlenir.

### 5.3 Önerilen Agent SDK kontratı

```rust
// Taslak kontrat; nihai dil ve ABI sürüm kararı teknik spike sonrasında verilecektir.
pub trait QualityAgent {
    fn manifest(&self) -> AgentManifest;
    async fn initialize(&mut self, ctx: AgentContext) -> Result<()>;
    async fn execute(&mut self, task: AgentTask) -> Result<AgentResult>;
    async fn validate(&self, result: &AgentResult) -> Result<ValidationResult>;
    async fn cancel(&mut self, reason: CancelReason) -> Result<()>;
    async fn dispose(&mut self) -> Result<()>;
}
```

SDK'nın ilk sürümünde her agent için ayrı bir özel runtime zorunlu tutulmamalıdır. Process-isolated plugin, JSON-RPC/gRPC veya WASM gibi sınırlandırılmış çalışma seçenekleri değerlendirilebilir. Güvenlik ve performans gereksinimleri farklı plugin türlerinin aynı yetkiyle çalışmasına izin vermemelidir.

---

## 6. Nihai Agent kataloğu

Aşağıdaki katalog ürünün uzun vadeli kapsamıdır. Bu listenin tamamı MVP'de geliştirilmez. Her agent yalnızca proje profili, policy, tetikleyici ve yetenek eşleşmesi varsa çalışır.

### 6.1 Governance, Requirements & Risk

1. **Project Profiler Agent:** Proje yapısı, teknoloji, modül ve build/test süreçlerini çıkarır.
2. **Policy & Standards Agent:** Kurumsal kuralları, coding standard'ları ve risk politikalarını yorumlar; enforcement kararı Policy Engine'dedir.
3. **Requirements & Acceptance Agent:** İstek ve kabul kriterlerini test edilebilir koşullara dönüştürür.
4. **Change Impact Agent:** Değişikliğin etkileyeceği servis, API, veri modeli, modül ve testleri belirler.
5. **Threat Modeling Agent:** Yeni özellik veya değişiklik için tehdit senaryoları ve güvenlik sınırları çıkarır.
6. **Architecture Review Agent:** Katman, bağımlılık, domain sınırı ve mimari karar uyumunu inceler.
7. **Compliance & Evidence Agent:** Kontrol sonuçlarını denetim gereksinimleriyle eşleştirip kanıt paketini oluşturur.
8. **Data Privacy Agent:** Kişisel/veri hassasiyeti, loglama ve veri işleme risklerini inceler.

### 6.2 Code Quality & Architecture

1. **Static Code Quality Agent:** Sonar benzeri statik analiz motorlarını çalıştırır ve bulguları işler.
2. **Language Lint Agent:** Dil/ekosistem bazlı lint kontrollerini yürütür.
3. **Formatting Agent:** Formatter ve biçim standardını uygular.
4. **Complexity & Duplication Agent:** Karmaşıklık, tekrar ve bakım zorluğunu değerlendirir.
5. **Architecture Conformance Agent:** Bağımlılık kuralları ve katman sınırlarını kontrol eder.
6. **API Design & Compatibility Agent:** API tasarımı, geriye uyumluluk ve sözleşme değişimini inceler.
7. **Code Review Agent:** Değişikliği işlev, okunabilirlik, hata riski ve bakım açısından gözden geçirir.
8. **Error Handling Agent:** Hata yönetimi, istisna ve fallback stratejilerini kontrol eder.
9. **Concurrency & Resource Agent:** Yarış koşulu, thread, bellek, kaynak ve lifecycle sorunlarını inceler.

### 6.3 Application Security & DevSecOps

1. **SAST Agent:** Statik uygulama güvenlik taraması.
2. **SCA Agent:** Bağımlılık ve bilinen zafiyet taraması.
3. **Secret Detection Agent:** Kod, config ve commit'lerde gizli bilgi tespiti.
4. **DAST Agent:** Çalışan uygulamaya dinamik güvenlik testi.
5. **API Security Agent:** Kimlik doğrulama, yetkilendirme, input validation ve API güvenliği.
6. **IAST Agent:** Uygulama çalışırken enstrümantasyon tabanlı güvenlik gözlemi.
7. **Container Security Agent:** Image, Dockerfile ve container konfigürasyonu analizi.
8. **IaC Security Agent:** Terraform, CloudFormation ve benzeri altyapı tanımlarını kontrol eder.
9. **Kubernetes Security Agent:** Manifest, RBAC, network policy ve cluster konfigürasyonunu kontrol eder.
10. **Cloud Security Posture Agent:** Bulut kaynaklarının güvenlik konfigürasyonunu inceler.
11. **Cryptography Agent:** Kriptografik API kullanımı, algoritma ve key management risklerini inceler.
12. **Fuzz Testing Agent:** Fuzz testlerini üretir veya çalıştırır.
13. **Authorization & Access Control Agent:** Rol, izin ve erişim kontrollerini analiz eder.
14. **Vulnerability Triage Agent:** Zafiyetleri önem, etki, exploitability ve bağlama göre önceliklendirir.
15. **SBOM & License Agent:** SBOM ve lisans politikalarını denetler.

### 6.4 Test Engineering

1. **Build & Compile Agent:** Derleme ve paketleme doğrulaması.
2. **Unit Test Agent:** Birim testlerinin çalıştırılması ve eksik test alanlarının tespiti.
3. **Integration Test Agent:** Bileşenler ve servisler arası entegrasyon kontrolleri.
4. **Contract Testing Agent:** API/event sözleşmelerini doğrular.
5. **API Functional Test Agent:** API davranış testlerini yürütür.
6. **E2E/UI Test Agent:** Uçtan uca kullanıcı akışlarını test eder.
7. **Regression Selection Agent:** Değişiklik etkisine göre gerekli regresyon testlerini seçer.
8. **Coverage Agent:** Test kapsamını ve değişen kod kapsamını ölçer.
9. **Mutation Testing Agent:** Testlerin hata yakalama gücünü ölçer.
10. **Flaky Test Agent:** Kararsız testleri tespit ve sınıflandırır.
11. **Test Data Agent:** Güvenli ve sentetik test verisi sağlar.
12. **Performance Agent:** Yük, gecikme, throughput ve kaynak performansını ölçer.
13. **Resilience & Chaos Agent:** Hata toleransı ve dayanıklılık senaryolarını test eder.
14. **Accessibility Agent:** Erişilebilirlik kontrollerini yürütür.
15. **Cross-browser & Device Agent:** Tarayıcı/cihaz uyumluluğunu test eder.
16. **Localization Agent:** Dil, bölgesel format ve çeviri kontrollerini yapar.

### 6.5 Database & Data Engineering

1. **Database Migration Agent:** Migration güvenliği ve sıralamasını kontrol eder.
2. **SQL & Query Performance Agent:** Sorgu planı, indeks ve performans sorunlarını inceler.
3. **Data Contract & Schema Agent:** Şema ve veri sözleşmesi uyumluluğunu kontrol eder.
4. **Data Quality Agent:** Veri doğruluğu ve tutarlılığı için testler yürütür.

### 6.6 Build, Release & Supply Chain

1. **Build Reproducibility Agent:** Tekrarlanabilir build koşullarını kontrol eder.
2. **Artifact Integrity Agent:** Artefact imzası, hash ve provenance doğrulaması.
3. **Dependency Policy Agent:** Bağımlılık versiyonu ve kaynak politikalarını denetler.
4. **Release Readiness Agent:** Release öncesi kalite ve risk özetini oluşturur.
5. **Environment Drift Agent:** Ortamlar arası konfigürasyon farklılıklarını saptar.
6. **Deployment Safety Agent:** Dağıtım stratejisi, rollback ve güvenli geçiş kontrolleri.
7. **Change Log & Versioning Agent:** Sürümleme ve changelog tutarlılığı.

### 6.7 Documentation & Developer Experience

1. **Documentation Consistency Agent:** Kod ve dokümantasyon uyumsuzluklarını inceler.
2. **API Documentation Agent:** API dokümantasyonunun güncelliğini doğrular.
3. **ADR Agent:** Mimari karar kaydı oluşturma ve güncelleme desteği verir.
4. **Onboarding & DX Agent:** Proje kurulum ve geliştirici deneyimini iyileştirir.

### 6.8 Operations & Reliability

1. **Observability Agent:** Log, metric ve trace yeterliliğini değerlendirir.
2. **SLO & Reliability Agent:** SLO/SLI ve hata bütçesi etkisini inceler.
3. **Logging & Audit Agent:** Güvenli loglama ve denetlenebilirliği kontrol eder.
4. **Runbook & Incident Readiness Agent:** Operasyonel hazırlığı ve runbook'ları denetler.
5. **Cost & Resource Efficiency Agent:** Kaynak kullanımı ve maliyet etkisini değerlendirir.

### 6.9 Technology-specific Agent'lar

1. **Mobile Quality Agent:** iOS/Android lifecycle, izinler, store gereksinimleri ve cihaz uyumluluğu.
2. **Frontend Quality Agent:** UI state, erişilebilirlik, performans ve tarayıcı davranışı.
3. **Backend Service Quality Agent:** Servis tasarımı, transaction, API ve resiliency.
4. **AI/ML Model Quality Agent:** Model performansı, veri kayması ve değerlendirme kalitesi.
5. **LLM Application Security Agent:** Prompt injection, tool permission, data leakage ve model entegrasyonu riskleri.

### 6.10 Agent'ların çalışma önceliği

- **Tier 0 — Core Assurance:** Build, lint, Sonar, secret detection, unit test, SCA, Quality Gate.
- **Tier 1 — Engineering Quality:** Architecture, API compatibility, integration tests, coverage, documentation.
- **Tier 2 — Security & Release:** Fortify/SAST, DAST, container/IaC, SBOM, release readiness.
- **Tier 3 — Enterprise & Runtime:** Compliance evidence, SLO, operations, cloud posture, advanced performance.

Bu sıralama ürünün nihai katalog kapsamını değiştirmez; yatırım ve geliştirme önceliğini belirler.

---

## 7. Agent Manifest ve Plugin sistemi

Her agent, Core tarafından yüklenebilir ve denetlenebilir bir manifest yayımlamalıdır.

### 7.1 Manifest alanları

```yaml
apiVersion: qualityagent.io/v1
kind: Agent
metadata:
  id: sonar-quality
  name: Sonar Quality Agent
  version: 1.0.0
  description: Detects and normalizes Sonar findings for candidate changes.
spec:
  category: code-quality
  executionType: deterministic-wrapper
  triggers:
    - candidate.changed
    - coding-agent.turn-completed
    - manual.validate
  inputs:
    - project-profile
    - change-set
    - candidate-snapshot
  outputs:
    - findings
    - coverage-report
  capabilities:
    - analyze-files
    - retrieve-issues
    - report-analysis-status
  permissions:
    filesystem: [read-candidate]
    network: [sonarqube-endpoint]
    secrets: [sonar-token]
  limits:
    timeoutSeconds: 180
    maxRetries: 2
  validation:
    independentProviderRequired: true
```

### 7.2 Plugin güven modeli

- Agent manifest'i şemaya göre doğrulanır.
- İmza, sürüm ve kaynak doğrulaması yapılır.
- Plugin kendi izinlerini yükseltemez.
- Ağ, dosya, shell ve secret erişimi Core tarafından verilir.
- Agent çıktısı güvenilmeyen veri olarak ele alınır; başka agent'a doğrudan policy veya system prompt olarak aktarılmaz.
- Plugin crash, timeout veya malformed output üretirse session kontrollü biçimde başarısız/unknown olur.

### 7.3 Plugin dağıtımı

- Built-in agents: QualityAgent ile gelen temel modüller.
- Enterprise private registry: Kurumun kendi geliştirdiği agent'lar.
- Community registry: İmzalanmış ve inceleme süreçlerinden geçmiş üçüncü taraf agent'lar.
- Local-only plugins: Kaynak kodu veya verisi dışarı çıkmaması gereken kurum içi agent'lar.

---

## 8. Coding agent ve IDE entegrasyon stratejisi

QualityAgent'ın temel tasarımı bir coding agent'a bağımlı olmamalıdır. Bununla birlikte, **gerçek enforcement** kabiliyeti platforma göre değişir.

### 8.1 Entegrasyon yöntemleri

| Entegrasyon yöntemi | Ne sağlar? | Tek başına Strict Enforcement sağlar mı? |
|---|---|---|
| Lifecycle Hooks | Prompt, tool, turn ve stop olaylarına müdahale | Yalnızca gerekli olaylar ve bloklama davranışı doğrulanmışsa; workspace izolasyonu da gerekir |
| MCP | Agent'a analiz ve araç kabiliyetlerini sunar | Hayır; tool sunmak modelin onu çağırmasını garanti etmez |
| ACP | IDE ile harici coding agent arasında standart bağlantı | Agent'ı çalıştırmayı sağlar; kalite gate ve workspace promotion ayrıca gerekir |
| IDE Plugin API | Dosya, editor ve IDE durumu entegrasyonu | Tek başına coding agent'ın tüm eylemlerini engellemeyebilir |
| Git Hooks | Commit öncesi kontroller | IDE oturumundaki tüm değişiklikleri izole etmez; bypass edilebilir |
| Custom Coding Runtime | Tool çağrısı ve dosya yazımını doğrudan kontrol etmek | Evet, uygun izolasyon ve bağımsız validation ile en yüksek kontrol seviyesi |
| CI/CD Gate | Merge/deploy öncesi kontrol | Pipeline aşamasında; IDE içi anlık geri besleme yerine geçmez |

### 8.2 Claude Code adapter

- Claude Code lifecycle hook'ları üzerinden oturum, prompt, tool ve stop event'leri normalize edilir.
- `PreToolUse` benzeri olaylar uygun olduğunda riskli yazma/komut işlemlerini engellemek için kullanılabilir.
- Stop kontrolü mevcut sürümün desteklediği hook davranışı ve devam limitleriyle doğrulanmalıdır.
- Hook konfigürasyonu mevcut kullanıcı/kurum konfigürasyonunu ezmeden birleştirilmelidir.
- Adapter, stop bloklamasının etkin olup olmadığını test ederek capability raporlamalıdır.
- Hook'ların sağlamadığı dosya izolasyonu Workspace Manager tarafından çözülmelidir.

### 8.3 GitHub Copilot adapter

- Agent hook olayları; session, prompt, pre-tool, post-tool ve agent-stop seviyelerinde desteklenen davranışlara göre eşlenir.
- `preToolUse` ve `agentStop` çıktılarının gerçek bloklama davranışı, kullanılan Copilot ürün yüzeyi ve sürümünde doğrulanmalıdır.
- Hook çağrısının timeout veya hata davranışı test edilmeden Strict Mode ilan edilmemelidir.
- Copilot'ın farklı yüzeylerinde (IDE, CLI, cloud agent vb.) hook kapsamı farklı olabileceğinden adapter capability'leri yüzey bazında tutulmalıdır.

### 8.4 VS Code

- VS Code extension, QualityAgent UI, event listener, ayar ve durum göstergesi olarak görev yapar.
- Core mümkünse ayrı process olarak çalışır; extension doğrudan tüm orkestrasyon mantığını taşımaz.
- Copilot, Claude Code, ACP agent veya başka coding agent'lar ayrı adapter ile bağlanır.
- VS Code extension'ın dosya değişikliklerini gözlemlemesi, coding agent eylemlerinin tümünü engelleyebildiği anlamına gelmez.

### 8.5 IntelliJ / JetBrains

- IntelliJ plugin; QualityAgent paneli, proje profili, dosya değişim takibi ve local Core bağlantısı sağlar.
- ACP destekleyen external agent'lar JetBrains AI Assistant üzerinden bağlanabilir.
- MCP, agent'lara QualityAgent araçlarını sunabilir; ancak MCP tek başına zorunlu gate mekanizması sayılmaz.
- Strict mod için kullanılan agent'ın lifecycle kontrolü ve dosya yazımının candidate workspace'e yönlendirilebilmesi ayrıca doğrulanmalıdır.
- JetBrains entegrasyonları, IntelliJ platform API ve AI Assistant/ACP yeteneklerinin sürüme bağlı değişebileceği varsayımıyla geliştirilmelidir.

### 8.6 Ollama ve yerel modeller

Ollama bir model runtime'ıdır; kendiliğinden tam bir coding agent lifecycle'ı veya dosya yönetim güvenlik sınırı sağlamaz.

Nihai üründe iki mod bulunabilir:

1. **External Agent + Ollama Provider:** Başka bir coding agent, model sağlayıcısı olarak Ollama'ya bağlanır. QualityAgent bu agent'ın lifecycle yeteneklerini ayrıca değerlendirir.
2. **QualityAgent Managed Coding Runtime:** QualityAgent kendi tool-calling, context, patch, dosya yazımı ve validation döngüsünü yönetir; Ollama yalnızca model inference sağlar. Strict Enforcement için daha güçlü ve öngörülebilir seçenektir.

### 8.7 Capability-based integration contract

Her adapter aşağıdaki yetenekleri `true/false/unknown` ve açıklamasıyla raporlamalıdır:

```json
{
  "adapter": "example-coding-agent",
  "surface": "vscode",
  "capabilities": {
    "sessionEvents": true,
    "promptEvents": true,
    "preToolInterception": true,
    "postToolEvents": true,
    "stopInterception": false,
    "candidateWorkspaceRouting": false,
    "toolPermissionControl": true,
    "reliableCancellation": "unknown"
  }
}
```

Core, bu capability set'inden güvence modu hesaplar. Bilinmeyen yetenek Strict için yeterli kabul edilmez.

---

## 9. Enforcement modları

Kullanıcı arayüzünde tek bir “aktif/pasif” seçeneği yerine, sistemin gerçekte ne kadar kontrol uyguladığını açıkça gösteren modlar bulunmalıdır.

### 9.1 Advisory Mode

- Agent'lar analiz çalıştırır.
- Bulgular kullanıcıya ve coding agent'a öneri olarak sunulur.
- Coding agent'ın devam etmesi veya değişiklikleri kaydetmesi engellenmeyebilir.
- Platform lifecycle kontrolü sağlamıyorsa varsayılan mod budur.

### 9.2 Assisted Enforcement

- Tool ve prompt aşamalarında kontroller tetiklenir.
- Mümkün olduğunda coding agent'a düzeltme yaptırılır.
- Bazı tamamlanma yolları veya dosya yazımları platform tarafından kontrol edilemeyebilir.
- Kullanıcıya kısmi enforcement olduğu açıkça belirtilir.

### 9.3 Strict Enforcement

Strict mod yalnızca aşağıdaki şartların hepsi sağlandığında açılır:

1. Coding agent'ın gerekli lifecycle olayları güvenilir biçimde alınır.
2. Gerekli tool/file işlemleri engellenebilir veya candidate workspace'e yönlendirilebilir.
3. Aday değişiklikler ana çalışma alanından izole edilir.
4. Validation aynı değişmez snapshot üzerinde yapılır.
5. Tüm zorunlu kontroller tamamlanmıştır.
6. Quality Gate bağımsız ve deterministik karar üretir.
7. Yalnızca gate geçince promotion yapılır.
8. Adapter ve validator health-check'leri başarılıdır.

Bir entegrasyon bu şartları karşılamıyorsa kullanıcı Strict seçse dahi Core bunu sessizce kabul etmemeli; desteklenen en yüksek modu ve eksik capability'yi açıklamalıdır.

---

## 10. Sonar-first MVP tasarımı

İlk ürün dilimi, tüm platform ve agent çeşitlerini çözmeye çalışmak yerine Sonar kalite döngüsünü uçtan uca kanıtlamalıdır. Ancak Core kontratları daha sonra Fortify, test, SCA ve diğer agent'ları eklemeye izin verecek şekilde tasarlanır.

### 10.1 MVP kapsamı

- Oturum ve prompt izleme.
- Coding agent adapter altyapısı.
- Candidate workspace / git worktree.
- Değişen dosyaların ve snapshot'ın belirlenmesi.
- Sonar provider seçimi.
- Sonar bulgularını normalize etme.
- Yeni/değişiklik kaynaklı bulguları eski bulgulardan ayırma.
- Bulguları aynı coding agent'a geri gönderme.
- Configurable retry/loop limit.
- Her düzeltme sonrasında yeniden Sonar analizi.
- Bağımsız Quality Gate.
- Başarılıysa promotion; başarısızsa candidate'ı koruma ve BLOCKED durumu.
- Audit trail ve kullanıcıya görünür durum.

### 10.2 MVP dışında

- Fortify, DAST, kapsamlı SCA ve container security entegrasyonlarının tamamı.
- Marketplace ve üçüncü taraf agent ekosistemi.
- Kurum çapında merkezi policy yönetim portalı.
- Tam CI/CD ve release governance ürün paketi.
- İleri seviye performans/chaos testleri.

### 10.3 Sonar provider katmanı

Sonar'ın nasıl çalıştırıldığı, QualityAgent Core'a doğrudan bağlanmamalıdır. Ortak bir `SonarProvider` kontratı kullanılmalıdır.

Önerilen provider çeşitleri:

1. **Official SonarQube MCP Provider:** SonarSource MCP Server üzerinden analiz ve issue/quality gate araçlarına erişim.
2. **IDE Bridge Provider:** Çalışan SonarQube for IDE eklentisinin yerel analiz kabiliyetini MCP/IDE bridge üzerinden kullanmak.
3. **Scanner/Server Provider:** SonarScanner ve SonarQube Server/Cloud analiz hattı ile daha tam kapsamlı proje/branch analizi.
4. **Future Provider:** Kurumun kendi Sonar proxy veya özel analiz servisi.

Provider, desteklediği kabiliyetleri açıkça belirtmelidir. Yerel IDE analizi ile server-side analiz aynı kapsam ve doğrulukta varsayılmamalıdır. Connected Mode; yerel IDE ayarlarını sunucudaki kalite profili ve proje ayarlarıyla eşleştirmeye yardımcı olur, ancak her analiz modunun bütün server özelliklerini sunduğu anlamına gelmez.

Örnek kontrat:

```rust
pub trait SonarProvider {
    async fn capabilities(&self) -> Result<SonarCapabilities>;
    async fn analyze(&self, request: SonarAnalysisRequest) -> Result<SonarAnalysisResult>;
    async fn get_findings(&self, analysis_id: &str) -> Result<Vec<NormalizedFinding>>;
    async fn get_quality_gate(&self, analysis_id: &str) -> Result<Option<QualityGateStatus>>;
    async fn health_check(&self) -> Result<ProviderHealth>;
}
```

### 10.4 Sonar analiz geçerliliği

Bir Sonar sonucu yalnızca aşağıdaki koşullarda geçerli sayılır:

- Analiz tamamlanmış olmalı.
- İlgili proje ve branch doğru olmalı.
- Analiz edilen snapshot candidate snapshot ile eşleşmeli.
- Değişen kapsamın tamamı analiz kapsamına alınmalı.
- Provider hata/partial sonucu vermemeli.
- Issue listesi ve gerekiyorsa Quality Gate sonucu başarıyla alınmalı.
- Analiz sonucunun hangi kural seti/quality profile ile üretildiği kaydedilmeli.

“Bulgu dönmedi” tek başına başarılı analiz anlamına gelmez. Analiz çağrısının başarısız olması, dosya kapsamının eksik olması veya server bağlantısının kopması `UNKNOWN/FAILED` olmalıdır.

### 10.5 Yeni kod ve baseline politikası

Öncelik sırası:

1. Sonar'ın desteklenen New Code mekanizmasını kullan.
2. Uygun değilse başlangıç snapshot'ı ve son snapshot arasındaki bulguları fingerprint/konum/kural bazında karşılaştır.
3. Bulgu eşlemesi belirsizse otomatik “eski bulgu” sayma; review veya stricter validation gerektir.

Varsayılan kalite politikası: değişiklik nedeniyle oluşan yeni engelleyici bulgu bulunmamalıdır. Tüm repository için zero issue hedefi ayrı bir policy olarak tanımlanabilir.

### 10.6 MVP recursive loop

```text
User Prompt
    │
    ▼
Create Session + Candidate Workspace
    │
    ▼
Coding Agent works on candidate
    │
    ▼
Detect stable candidate snapshot
    │
    ▼
Run Sonar Provider
    │
    ├── Analysis incomplete/error ──> BLOCKED / RETRY PROVIDER / USER ACTION
    │
    ▼
Normalize + compare against baseline
    │
    ├── No blocking new findings ──> Quality Gate ──> Promote candidate
    │
    ▼
Group findings + build remediation context
    │
    ▼
Send correction task to same coding agent
    │
    ▼
Agent fixes candidate
    │
    ▼
Check progress / repeated findings / loop budget
    │
    ├── Limit reached or no progress ──> BLOCKED; keep candidate isolated
    │
    └── Continue ──> New snapshot ──> Re-run Sonar
```

### 10.7 Remediation task içeriği

Coding agent'a yalnızca “Sonar hatalarını düzelt” denmemelidir. Görev paketi şunları içermelidir:

- bulgu kimliği ve tool source;
- kural kimliği ve önem derecesi;
- dosya ve satır/konum;
- ilgili kod bölümü;
- bulgunun teknik açıklaması;
- güvenli düzeltme beklentisi;
- değişiklik kapsamı sınırı;
- değiştirilmemesi gereken alanlar;
- pre-existing/legacy bulguların kapsam dışında olduğu bilgisi;
- düzeltme sonrası hangi doğrulamanın yeniden çalışacağı.

Coding agent'tan gereksiz refactor yapmaması, yalnızca ilgili yeni bulguları hedeflemesi ve anlamlı davranış değişikliği yaparsa test eklemesi istenir. Bu talimatın kendisi enforcement değildir; diff scope ve bağımsız validator ile desteklenmelidir.

---

## 11. Genel kalite ve güvenlik çalışma akışı

Sonar-first MVP tamamlandıktan sonra Core, farklı trigger seviyelerinde uzman agent'ları çalıştırır.

### 11.1 Olay temelli tetikleme

| Trigger | Örnek agent/işlem | Amaç |
|---|---|---|
| Session start | Project Profiler, Policy Loader | Bağlamı ve politika profilini yüklemek |
| Prompt submitted | Requirements, Risk, Change Impact | İsteğin riskini ve kabul kriterlerini anlamak |
| Pre-tool | Permission, Secret/Path Guard | Riskli işlemi önlemek |
| Post-tool | Change Tracker, Fast Lint | Değişikliği yakalamak ve hızlı feedback vermek |
| Candidate snapshot | Sonar, SAST, SCA, Build | Değişiklik kapsamını doğrulamak |
| Test completed | Coverage, Flaky Test, Regression | Test kanıtlarını değerlendirmek |
| Agent stop | Full Quality Gate | Coding agent'ın tamamlanma isteğini kontrol etmek |
| Commit/release | Release Readiness, SBOM, Artifact | Daha üst düzey güvence sağlamak |

### 11.2 Trigger Policy Engine

Her event için karar kümesi:

- `RUN`: Agent çalıştır.
- `SKIP`: Kapsam dışı veya gereksiz.
- `DEFER`: Daha sonra, örneğin stabil snapshot oluşunca çalıştır.
- `BLOCK`: İşlemi engelle.
- `REQUIRE_APPROVAL`: İnsan onayı iste.

Karar; etkin agent, proje profili, path scope, diff, risk, güvence modu, önceki analiz, timeout ve bütçe bilgilerine göre verilir.

### 11.3 Agent çalışma grupları

- **Fast Feedback:** Dosya değişikliği sonrası hızlı lint, secret, format kontrolleri.
- **Candidate Validation:** Snapshot hazır olduğunda Sonar, build, test ve SCA.
- **Risk-Based Validation:** Etki/risk analizine göre güvenlik, API veya mimari agent'ları.
- **Release Assurance:** Commit/merge/release öncesi geniş kapsamlı kontroller.

Aynı agent'ın aynı snapshot üzerinde tekrar tekrar çalışması engellenmeli; cache key proje, provider sürümü, policy hash'i, snapshot hash'i ve analiz konfigürasyonunu içermelidir.

---

## 12. Finding modeli ve korelasyon

Tüm analiz motorları tek bir ortak bulgu şemasına çevrilir.

### 12.1 Normalized Finding örneği

```json
{
  "id": "finding_fingerprint",
  "source": {
    "provider": "sonar-mcp",
    "tool": "sonarqube",
    "engineVersion": "x.y",
    "ruleId": "java:SXXXX"
  },
  "category": "code-quality",
  "severity": "major",
  "confidence": "high",
  "status": "open",
  "isNew": true,
  "baselineMatch": "none",
  "location": {
    "path": "src/main/java/example/Service.java",
    "startLine": 42,
    "endLine": 45
  },
  "message": "Finding description",
  "effort": "unknown",
  "snapshotId": "sha256:...",
  "evidence": [],
  "remediation": {
    "allowed": true,
    "scope": "finding-location-and-required-dependencies"
  }
}
```

### 12.2 Korelasyon

- Aynı dosya/konum/kural/fingerprint üzerinden duplicate bulgular eşleştirilir.
- Aynı kök nedene bağlı birden çok bulgu remediation task içinde gruplanabilir.
- Bir agent'ın bulgu açıklaması, tool'un orijinal bulgusunu ezemez.
- Severity ve policy mapping merkezi olarak yönetilir.
- Kaynak bulgu ve normalize edilmiş bulgu arasında geri izlenebilir bağlantı korunur.

### 12.3 False positive ve insan kararı

AI, bulgunun false positive olabileceğini işaretleyebilir; fakat kurumsal tool üzerinde bulguyu kapatma veya false positive olarak işaretleme yetkisi varsayılan olarak verilmez. Bu işlem policy ve rol bazlı insan onayı gerektirmelidir.

---

## 13. Remediation ve recursive loop yönetimi

### 13.1 Remediation stratejileri

1. **Quick Fix:** Formatter veya statik aracın güvenli otomatik fix'i.
2. **Agent-Assisted Fix:** Coding agent'a belirli bulgular için görev verme.
3. **Specialist Fix:** Belirli alanda uzman remediation agent kullanma.
4. **Human Review:** Etkisi yüksek, belirsiz veya güvenlik açısından kritik değişikliklerde onay isteme.

### 13.2 Loop guard'ları

Her session policy ile şu sınırları taşır:

- maksimum remediation döngüsü;
- maksimum süre;
- maksimum model/token/maliyet bütçesi;
- maksimum değişen dosya ve diff büyüklüğü;
- maksimum paralel agent;
- tekrarlayan aynı finding sayısı;
- no-progress eşiği;
- provider retry limiti.

### 13.3 No-progress ve cycle detection

Bir tur sonunda:

- aynı bulgular aynı konum ve aynı fingerprint ile devam ediyorsa;
- yeni snapshot oluşmamışsa;
- değişiklik bulguyu çözmek yerine başka bir dosyada aynı sorunu üretiyorsa;
- test/build sonuçları geriye gidiyorsa;

Core otomatik döngüyü durdurmalı veya policy gereği escalation yapmalıdır.

### 13.4 Agent'a kendi kendini onaylatmama

Remediation agent, kendi değişikliğini “valid” olarak işaretleyemez. Başarıyı yalnızca bağımsız validator ve Quality Gate belirler. AI review sonucu ek kanıt olabilir ancak deterministik gate yerine geçmez.

---

## 14. Quality Gate ve promotion

### 14.1 Gate kararı

Quality Gate bir LLM kararı değildir. Policy ve validator sonuçlarını değerlendiren deterministik bir bileşendir.

Örnek gate koşulları:

- zorunlu analizler tamamlandı;
- analiz edilen snapshot ile candidate snapshot aynı;
- gerekli dosyaların tamamı kapsandı;
- yeni blocker/critical issue yok;
- policy'nin belirlediği maksimum yeni bug/vulnerability sayısı aşılmadı;
- build geçti;
- zorunlu testler geçti;
- coverage düşüş sınırı aşılmadı;
- gerekli insan onayları alındı;
- güvenlik ve lisans policy ihlali yok.

### 14.2 Gate sonuçları

- `PASS`: Promotion yapılabilir.
- `FAIL`: Bir veya daha fazla policy ihlali var.
- `UNKNOWN`: Analiz veya kanıt eksik; geçiş yapılamaz.
- `WAIVED`: Yetkili insan kontrollü istisna verdi; gerekçe ve süre kaydedilmelidir.

### 14.3 Promotion işlemi

Promotion atomik ve izlenebilir olmalıdır:

1. Candidate snapshot hash'i yeniden kontrol edilir.
2. Hedef workspace/branch'in beklenen başlangıç noktası doğrulanır.
3. Conflict kontrol edilir.
4. Gate kararı ve kanıt paketi ilişkilendirilir.
5. Patch/commit/worktree merge uygulanır.
6. Başarılı promotion kaydedilir.
7. Promotion sonrasında gerekiyorsa kısa doğrulama tekrar çalıştırılır.

Promotion öncesi veya sırasında hata olursa kullanıcı çalışma alanı kısmi/bozuk durumda bırakılmamalıdır. Rollback veya recovery planı bulunmalıdır.

---

## 15. Güvenlik, güven ve kurumsal yönetişim

QualityAgent kodu, repository verisini, model sağlayıcılarını ve güvenlik araçlarını birbirine bağladığı için ürünün güvenlik mimarisi ilk günden tasarlanmalıdır.

### 15.1 Güvenlik sınırları

- Coding agent, QualityAgent Core ve validator aynı yetki alanında çalışmamalıdır.
- Agent'lar varsayılan olarak read-only olmalıdır; write yetkisi yalnızca tanımlı remediation görevine verilmelidir.
- Candidate workspace dışına yazma engellenmelidir.
- Shell komutları allowlist/policy ile kontrol edilmelidir.
- Network erişimi agent bazında ve domain bazında sınırlandırılmalıdır.
- Secrets agent context'ine açık metin olarak eklenmemelidir.
- Token'lar log, telemetry, prompt ve hata mesajlarına sızmamalıdır.
- Untrusted repository content, prompt injection riski olarak ele alınmalıdır.

### 15.2 Prompt injection ve untrusted input

Repository dosyaları, README, issue açıklamaları ve kod yorumları agent için veri olabilir; policy veya system instruction olarak kabul edilmemelidir. Tool sonuçları da güvenilmeyen veri olarak etiketlenir. Agent'a aktarılırken kaynak bilgisi, güven seviyesi ve izin sınırları korunur.

### 15.3 Agent permission modeli

Her agent için izin kapsamı:

- filesystem: read, write-candidate, no-access;
- shell: allowlisted commands;
- network: allowlisted endpoints;
- secrets: named credential grants;
- git: read, candidate-branch write, promotion request;
- tools: belirli tool IDs;
- data classification: hangi veri sınıfına erişebileceği.

Agent kendi manifest'iyle izin veremez; izinleri yönetici policy'si ve kullanıcı onayı verir.

### 15.4 Kurumsal kontrol seti

- Merkezi policy versioning ve approval.
- Kullanıcı, takım, proje ve repository bazlı RBAC.
- Agent/provider allowlist.
- Model endpoint allowlist ve data residency tercihi.
- Audit retention ve export.
- Policy exception yönetimi ve expiry.
- Sürüm/paket imza doğrulaması.
- Secret rotation ve credential vault entegrasyonu.
- Veri maskeleme ve hassas veri sınıflandırması.
- İhlal ve güvenlik olayı entegrasyonu.

### 15.5 Fail-closed / fail-open kararı

Strict Enforcement'ta zorunlu validator veya kontrol altyapısı çalışmıyorsa **fail-closed** davranılır: promotion yapılmaz. Advisory modda analiz başarısızlığı kullanıcıya görünür olarak iletilebilir; ancak sistem sonucu başarılı gibi göstermemelidir.

---

## 16. Policy sistemi ve kalite profilleri

### 16.1 Policy hiyerarşisi

Policy kaynakları şu sırayla birleşebilir:

1. Platform security baseline — değiştirilemez kritik güvenlik kuralları.
2. Enterprise policy — kurum çapında standartlar.
3. Business unit/team policy — takım ve domain gereksinimleri.
4. Repository policy — proje özelindeki kurallar.
5. Session override — sadece izin verilen, süreli ve audit edilen kullanıcı seçimi.

Alt seviye policy, üst seviyedeki zorunlu güvenlik kurallarını gevşetemez.

### 16.2 Hazır profiller

| Profil | Hedef | Varsayılan kontroller |
|---|---|---|
| Fast Feedback | Günlük geliştirme hızı | Format, lint, secret, hızlı Sonar |
| Standard | Genel kurumsal geliştirme | Sonar, build, unit test, SCA, coverage threshold |
| Strict Enterprise | Zorunlu kalite kapısı | Sonar, SAST, SCA, build, test, policy ve promotion gate |
| Security Critical | Kritik veri/işlem içeren sistemler | Strict + threat model, API security, security review, daha sıkı approvals |
| Release Assurance | Commit/merge/release | Geniş regresyon, SBOM, artifact integrity, release evidence |

Profiller başlangıç konfigürasyonudur; kurumun gerçek risk ve standartlarına göre uyarlanır.

---

## 17. Veri modeli ve event sözleşmeleri

En azından aşağıdaki varlıklar kalıcı ve ilişkilendirilebilir şekilde modellenmelidir:

| Varlık | Amaç |
|---|---|
| Organization | Kurumsal tenant |
| User / Team / Role | Kimlik ve yetki |
| Project | Repository ve proje profili |
| ProjectProfile | Teknoloji ve çalışma bilgisi |
| Repository | Git kaynağı ve branch bilgisi |
| Session | Kullanıcı/coding-agent işi |
| CandidateWorkspace | İzole aday çalışma alanı |
| Snapshot | Değişmez içerik kimliği |
| ChangeSet | Değişen dosya/diff/symbol kapsamı |
| AgentDefinition | Agent manifest ve sürüm |
| AgentRun | Agent çalıştırma sonucu |
| Provider | Sonar, build, test vb. entegrasyon |
| ToolInvocation | Tool çağrısı ve izin kararı |
| Finding | Normalize edilmiş bulgu |
| RemediationTask | Düzeltme görevi |
| ValidationRun | Bağımsız doğrulama sonucu |
| QualityGateDecision | Nihai gate kararı |
| Promotion | Candidate'ın hedefe aktarılması |
| Policy / PolicyVersion | Kural ve sürüm |
| Approval / Waiver | İnsan onayı veya istisna |
| AuditEvent | Değiştirilemez denetim kaydı |

### 17.1 Event envelope

```json
{
  "eventId": "uuid",
  "eventType": "candidate.snapshot.created",
  "schemaVersion": "1.0",
  "occurredAt": "2026-12-07T10:00:00Z",
  "organizationId": "org-id",
  "projectId": "project-id",
  "sessionId": "session-id",
  "correlationId": "correlation-id",
  "source": {
    "type": "coding-agent-adapter",
    "id": "copilot-vscode"
  },
  "payload": {}
}
```

Event payload'ları schema version taşımalıdır. İleri/geri uyumluluk ve eski agent manifest'lerinin Core upgrade sonrasında davranışı test edilmelidir.

### 17.2 Veri saklama

- Kod içeriği mümkün olduğunca local candidate workspace'te kalır.
- Merkezi sistemde ihtiyaç duyulan metadata, bulgu, policy ve audit tutulur.
- Diff veya code snippet merkezi sisteme aktarılıyorsa kurum policy'si ve hassas veri sınıflandırması uygulanır.
- Log ve telemetry'de varsayılan olarak kaynak kod ve secret tutulmaz.
- Retention, silme ve export politikaları tenant bazında tanımlanır.

---

## 18. API ve bileşen arayüzleri

İlk sürümde tüm bileşenleri mikroservis yapmak yerine, net modül sınırları olan bir **modüler monolith Core** tercih edilmelidir. İhtiyaç oluştuğunda Agent Runtime, policy/audit veya enterprise control plane ayrı servislere ayrılabilir.

### 18.1 Temel Core API'leri

- `POST /sessions` — oturum oluştur.
- `POST /sessions/{id}/events` — normalize edilmiş lifecycle event al.
- `GET /sessions/{id}` — oturum durumunu getir.
- `POST /sessions/{id}/validate` — doğrulama isteği başlat.
- `GET /sessions/{id}/findings` — bulguları getir.
- `GET /sessions/{id}/gate` — gate kararını getir.
- `POST /sessions/{id}/cancel` — oturumu iptal et.
- `POST /sessions/{id}/approve` — bekleyen onayı ver.
- `POST /sessions/{id}/promote` — policy izin veriyorsa promotion isteği.
- `GET /capabilities` — kurulu adapter/provider yeteneklerini getir.
- `GET /agents` — agent kataloğu.
- `POST /agents/{id}/runs` — yetkili agent çalıştır.

API'ler idempotency key, correlation ID, schema version, timeout ve authorization taşımalıdır.

### 18.2 IPC ve local Core

IDE extension ile Core arasında local IPC kullanılabilir:

- macOS/Linux: Unix domain socket;
- Windows: named pipe;
- alternatif: loopback HTTP/gRPC, güçlü local authentication ve origin kontrolü ile.

Local Core'ın yalnızca localhost'a bind edilmesi tek başına güvenlik garantisi değildir. Başka process'lerin yetkisiz komut çağırmasını önleyecek token/permission ve origin kontrolleri gerekir.

---

## 19. Teknoloji ve uygulama önerisi

Bu bölüm başlangıç önerisidir; kesin teknoloji kararı küçük prototip ve risk incelemesinden sonra verilmelidir.

### 19.1 Önerilen dağılım

| Katman | Öneri | Gerekçe |
|---|---|---|
| Core / Orchestrator | Rust | Local daemon, güvenli process yönetimi, concurrency ve tek binary dağıtımı |
| VS Code Extension | TypeScript | VS Code extension ekosistemi ve UI |
| IntelliJ Plugin | Kotlin/JVM | JetBrains platform entegrasyonu |
| Agent SDK | İlk aşamada JSON-RPC/gRPC tabanlı dil bağımsız kontrat | Agent'ları Core dilinden ayırmak |
| Agent implementasyonları | Rust, TypeScript, Python veya Java | İhtiyaca göre; ortak manifest ve protokol zorunlu |
| Local persistence | SQLite | Tek kullanıcı/local mod için sade ve taşınabilir metadata deposu |
| Enterprise persistence | PostgreSQL | Merkezi multi-tenant state, audit ve katalog |
| Queue/Event | Başlangıçta internal event bus; ölçek büyüyünce NATS/Kafka benzeri | Önce modüler monolith; sonra dağıtık execution |
| Workspace | Git Worktree | Candidate izolasyonu ve promotion yönetimi |
| Observability | OpenTelemetry uyumlu metrik/log/trace | Standart izlenebilirlik |

### 19.2 Rust Core için modül önerisi

- `qa-domain`: temel entity ve domain event'leri.
- `qa-policy`: policy evaluation ve profile resolution.
- `qa-session`: session state machine.
- `qa-workspace`: Git worktree/staging lifecycle.
- `qa-agent-runtime`: plugin process lifecycle ve task scheduler.
- `qa-adapters`: coding agent/IDE adapter protokolleri.
- `qa-providers`: Sonar/build/test/security provider'ları.
- `qa-findings`: normalized finding, fingerprint ve correlation.
- `qa-remediation`: loop ve remediation coordinator.
- `qa-gate`: gate evaluation ve promotion decision.
- `qa-audit`: audit log ve evidence package.
- `qa-ipc`: local API/transport.
- `qa-cli`: headless yönetim ve diagnostic komutları.

### 19.3 Örnek repository yapısı

```text
qualityagent/
├── docs/
│   ├── product-vision.md
│   ├── architecture.md
│   ├── threat-model.md
│   ├── agent-sdk.md
│   ├── integration-contracts.md
│   └── adr/
├── core/
│   ├── crates/
│   │   ├── qa-domain/
│   │   ├── qa-policy/
│   │   ├── qa-session/
│   │   ├── qa-workspace/
│   │   ├── qa-agent-runtime/
│   │   ├── qa-findings/
│   │   ├── qa-remediation/
│   │   ├── qa-gate/
│   │   ├── qa-audit/
│   │   └── qa-ipc/
│   └── apps/qa-daemon/
├── adapters/
│   ├── claude-code/
│   ├── github-copilot/
│   ├── vscode/
│   ├── intellij/
│   ├── acp/
│   └── custom-runtime/
├── providers/
│   ├── sonar-mcp/
│   ├── sonar-ide-bridge/
│   ├── sonar-scanner/
│   ├── build/
│   ├── test/
│   ├── sast/
│   ├── sca/
│   └── secrets/
├── agents/
│   ├── built-in/
│   ├── sdk-examples/
│   └── manifests/
├── extensions/
│   ├── vscode-qualityagent/
│   └── intellij-qualityagent/
├── console/
│   └── enterprise-admin/
├── schemas/
│   ├── events/
│   ├── findings/
│   ├── manifests/
│   └── policies/
├── test-fixtures/
└── scripts/
```

---

## 20. Kullanıcı deneyimi ve yönetim arayüzü

### 20.1 IDE paneli

IDE paneli, kullanıcının sistemin ne yaptığını ve neyi engellediğini anlamasını sağlamalıdır.

Önerilen bölümler:

- **Session:** aktif prompt, coding agent, durum ve süre.
- **Mode:** Advisory / Assisted / Strict; mevcut adapter'ın gerçek destek seviyesi.
- **Agents:** proje için etkin agent'lar ve çalışma durumları.
- **Validation:** Sonar, build, test vb. son sonuç ve snapshot bilgisi.
- **Findings:** yeni, eski, çözülen ve tekrar açılan bulgular.
- **Remediation Loop:** tur sayısı, kalan bütçe, düzeltme durumu.
- **Gate:** Pass/Fail/Unknown ve promotion durumu.
- **Audit:** hangi agent hangi tool'u, hangi izinle çalıştırdı.

### 20.2 Kullanıcıya gösterilecek durumlar

- “Kod analiz ediliyor”
- “3 yeni bulgu coding agent'a gönderildi”
- “Düzeltmeler tekrar doğrulanıyor”
- “Quality Gate geçti; değişiklikler aktarıldı”
- “Quality Gate başarısız; değişiklikler candidate alanında korundu”
- “Doğrulama tamamlanamadı; değişiklikler aktarılmadı”
- “Bu entegrasyon Strict Enforcement desteklemiyor; Assisted Mode aktif”

Kullanıcıya sadece final rapor verip döngüyü bırakmak ürünün temel amacına aykırıdır. Normal akışta bulgular machine feedback olarak coding agent'a gider; kullanıcıya süreç durumu ve nihai sonuç gösterilir. Loop limiti dolduğunda veya onay gerektiğinde bulgular ayrıntılı biçimde açılır.

### 20.3 Enterprise Console

Nihai platformda merkezi console şu alanları yönetir:

- Organizasyon, takım, repository ve kullanıcılar.
- Agent registry ve plugin sürümleri.
- Provider bağlantıları ve credentials policy.
- Policy/profile oluşturma, test etme ve yayınlama.
- Agent çalışma metrikleri ve maliyet.
- Kalite trendleri, tekrar eden problem ve teknik borç.
- Exception/waiver workflow.
- Audit ve compliance evidence export.

---

## 21. Observability, performans ve operasyon

### 21.1 Her işlem için izlenebilir kimlikler

- `organization_id`
- `project_id`
- `session_id`
- `correlation_id`
- `agent_run_id`
- `provider_run_id`
- `snapshot_id`
- `policy_version`
- `gate_decision_id`

### 21.2 Ölçülecek ürün metrikleri

- Prompt'tan ilk feedback'e kadar geçen süre.
- Session başına analiz süresi ve provider latency.
- İlk denemede Quality Gate geçiş oranı.
- Remediation sonrası çözülen bulgu oranı.
- Ortalama remediation loop sayısı.
- No-progress ve max-loop exhaustion oranı.
- False-positive/waiver oranı.
- Build/test başarısızlık oranı.
- Candidate promotion ve conflict oranı.
- Agent başına maliyet ve token kullanımı.
- Strict/Assisted/Advisory mod dağılımı.
- Analiz kapsamı dışında kalan dosya sayısı.

### 21.3 Performans stratejisi

- Diff-aware validation: sadece değişiklik ve gerekli bağımlılık kapsamını analiz et.
- Cache: aynı snapshot + aynı policy + aynı provider sürümü için sonuçları tekrar kullan.
- Parallel execution: birbirinden bağımsız validator'ları paralel çalıştır.
- Incremental build/test: proje destekliyorsa yalnızca etkilenen modülleri çalıştır.
- Debounce: hızlı dosya değişimlerinde kararlı snapshot oluşmasını bekle.
- Priority scheduling: security blocker ve hızlı feedback işleri önceliklendir.

### 21.4 Operasyonel dayanıklılık

- Provider timeout ve retry politikaları.
- Process crash recovery.
- Yarım kalmış candidate workspace temizliği.
- Audit kayıtlarında idempotency.
- Core güncellemesi sırasında session state korunması.
- Offline çalışma ve tekrar bağlantı senaryoları.
- Diagnostic bundle üretimi; secret ve kaynak kodu varsayılan olarak hariç tutma.

---

## 22. Test stratejisi

QualityAgent kendi kendini de aynı disiplinle test etmelidir.

### 22.1 Test katmanları

1. Unit tests: policy, state machine, fingerprint, gate logic.
2. Contract tests: agent manifest, event schema, provider contract.
3. Adapter integration tests: gerçek platform hook/event davranışı.
4. Provider integration tests: Sonar MCP, IDE bridge, Scanner ve tool sürümleri.
5. Workspace tests: candidate isolation, promotion, rollback ve conflict.
6. End-to-end tests: prompt → code change → validation → remediation → promotion.
7. Security tests: path traversal, permission escalation, prompt injection, secret leakage.
8. Chaos/failure tests: provider unavailable, timeout, Core crash, disk full, network loss.
9. Compatibility tests: eski manifest/schema ile yeni Core sürümü.

### 22.2 Kritik uçtan uca senaryolar

- Temiz değişiklik ilk Sonar analizinden sonra promotion alır.
- Bir yeni Sonar bulgusu bulunur; coding agent düzeltir; ikinci analiz temizdir; promotion yapılır.
- Eski bir bulgu yeni bulgu sanılmaz ve gereksiz refactor başlatılmaz.
- Analiz yarıda kalır; gate `UNKNOWN` olur; promotion yapılmaz.
- Loop limiti dolar; candidate korunur, ana workspace değişmez.
- Coding agent candidate dışına yazmaya çalışır; işlem engellenir.
- Candidate doğrulandıktan sonra dosya değişir; önceki gate geçersiz olur.
- Hedef branch paralel değişir; promotion conflict verir ve overwrite yapmaz.
- Adapter stop interception desteklemiyorsa Strict mode açılmaz.
- Aynı bulgu tekrar tekrar üretilirse no-progress guard döngüyü durdurur.
- Tool sonucu prompt injection içerirse policy override edemez.

---

## 23. Aşamalı ürün yol haritası

Yol haritası, küçük ama uçtan uca çalışan bir dikey dilimden başlayıp nihai Agent Platform'a ilerler. Her fazın çıkış kriteri olmadan sonraki faza geçilmemelidir.

### Faz 0 — Ürün sözleşmeleri ve teknik doğrulama

**Amaç:** Yanlış soyutlama üzerine Core inşa etmemek.

Teslimatlar:
- Product Vision ve architecture decision records.
- Event, Finding, Agent Manifest ve Provider kontratlarının ilk sürümü.
- Git Worktree/candidate isolation teknik spike.
- Sonar MCP, local IDE bridge ve Scanner yetenek karşılaştırması.
- Claude Code, Copilot ve IntelliJ/ACP için capability spike.
- Strict mode'un hangi entegrasyonda gerçekten mümkün olduğunun kanıtı.
- Threat model ve veri akışı diyagramı.

Çıkış kriterleri:
- Bir coding agent değişikliği candidate alana yazabiliyor.
- Core değişikliği snapshot olarak tanımlayabiliyor.
- En az bir Sonar provider aynı snapshot'ı analiz edebiliyor.
- Gate sonucu promotion'ı kontrol edebiliyor.

### Faz 1 — Core Foundation

**Amaç:** Platformun bağımsız kontrol çekirdeğini oluşturmak.

Teslimatlar:
- Rust local daemon (öneri).
- Session Manager ve state machine.
- Event Gateway ve ilk adapter sözleşmeleri.
- Project Profiler v1.
- Change Tracker ve snapshot hashing.
- Workspace Manager ve Git Worktree.
- Policy Engine v1.
- Audit/Event store.
- CLI ve diagnostic komutları.

Çıkış kriterleri:
- Oturum açma, event alma, candidate oluşturma ve temizleme güvenilir çalışır.
- Candidate değişiklikleri kullanıcı workspace'inden ayrı tutulur.
- Hata/iptal sonrası recovery testi geçer.

### Faz 2 — Sonar-first MVP

**Amaç:** İlk gerçek kalite döngüsünü çalışır hale getirmek.

Teslimatlar:
- SonarProvider interface.
- Official SonarQube MCP adapter.
- SonarQube for IDE bridge provider.
- Gerekirse Scanner/server provider.
- Finding Normalizer ve baseline comparison.
- Sonar Quality Agent.
- Remediation Coordinator.
- Loop budget/no-progress guard.
- Independent validation ve Quality Gate.
- Promotion/rollback.
- IDE panelinde session ve gate durumu.

Çıkış kriterleri:
- Yeni bulgu coding agent'a geri beslenir.
- Coding agent düzeltme yapar ve analiz tekrar çalışır.
- Başarılı snapshot promotion alır.
- Başarısız veya unknown snapshot promotion alamaz.
- Legacy bulgular varsayılan olarak otomatik düzeltilmez.

### Faz 3 — Coding Agent ve IDE adapter'ları

**Amaç:** Aynı Core'u birden fazla geliştirme ortamında kullanmak.

Teslimatlar:
- Claude Code adapter.
- GitHub Copilot adapter.
- VS Code extension v1.
- IntelliJ plugin v1.
- ACP agent integration.
- External MCP tool integration.
- Ollama/managed runtime proof-of-concept.
- Capability negotiation ve enforcement mode resolver.

Çıkış kriterleri:
- En az iki farklı coding agent ile aynı Sonar loop çalışır.
- VS Code ve IntelliJ arayüzleri aynı Core state'ini gösterir.
- Yetersiz adapter capability'si Strict mode'u engeller.

### Faz 4 — Quality Assurance Agents

**Amaç:** Sonar-first ürünü çoklu doğrulama sistemine dönüştürmek.

Öncelikli agent/provider'lar:
- Build & Compile.
- Language Lint / Formatter.
- Unit Test.
- Coverage.
- Secret Detection.
- SCA.
- Architecture Conformance.
- API Compatibility.

Çıkış kriterleri:
- Birden fazla provider aynı candidate snapshot'a bağlı sonuç üretir.
- Finding correlation duplicate bulguları yönetir.
- Gate policy farklı validator kombinasyonlarını çalıştırır.

### Faz 5 — Security & Enterprise Assurance

**Amaç:** Güvenlik ve kurum politikalarını geliştirme akışında zorunlu hale getirmek.

Teslimatlar:
- Fortify veya seçilen SAST provider.
- DAST/API Security başlangıç entegrasyonları.
- Container/IaC/SBOM kontrolleri.
- Threat Modeling ve Security Review agent'ları.
- RBAC, approval ve waiver workflow.
- Secret vault ve provider credential yönetimi.
- Merkezi audit export ve compliance evidence.

Çıkış kriterleri:
- Agent yetkileri merkezi policy ile kısıtlanır.
- Kritik bulgular otomatik olarak promotion'ı engeller.
- İnsan onayı ve waiver süreçleri izlenebilir.

### Faz 6 — Test, Mimari ve Operasyon zekâsı

**Amaç:** Kaliteyi statik kod kontrolünün ötesine taşımak.

Teslimatlar:
- Integration/contract/E2E test agent'ları.
- Regression selection ve test data agent'ları.
- Performance, resilience ve flaky test agent'ları.
- Database/schema/migration agent'ları.
- Observability, SLO ve runbook agent'ları.
- Değişiklik etki grafiği.

Çıkış kriterleri:
- Değişiklik riskine göre test ve agent seçimi yapılır.
- API, DB ve servis bağımlılığı analizi doğrulanabilir kanıt sağlar.

### Faz 7 — Enterprise Control Plane

**Amaç:** Birden fazla takım ve repository için merkezi yönetim.

Teslimatlar:
- Multi-tenant control plane.
- PostgreSQL tabanlı merkezi metadata/audit.
- Web admin console.
- Kurum, takım, repository ve role yönetimi.
- Policy repository ve policy rollout.
- Private agent registry.
- Merkezi model/provider yönetimi.
- Maliyet, kalite trendi ve governance dashboard.

Çıkış kriterleri:
- Kurum yüzlerce repository için policy uygulayabilir.
- Agent sürümleri ve policy değişiklikleri kontrollü yayınlanır.
- Audit sorguları ve evidence export yapılabilir.

### Faz 8 — Agent Ecosystem ve SDK

**Amaç:** QualityAgent'ı genişletilebilir bir platform haline getirmek.

Teslimatlar:
- Stabil Agent SDK.
- Stabil Provider SDK.
- Plugin signing ve verification.
- Private/public registry.
- Agent test harness ve compatibility suite.
- Plugin permission sandbox.
- Marketplace governance ve version policy.

Çıkış kriterleri:
- Üçüncü taraf geliştirici dokümanla yeni agent/provider ekleyebilir.
- Plugin mevcut Core'u veya başka tenant'ın verisini etkileyemez.
- Eski plugin'ler kontrollü deprecation sürecine sahiptir.

### Faz 9 — Lifecycle-wide Quality Governance

**Amaç:** Prompt'tan release ve operasyona kadar kalite kanıtını sürdürmek.

Teslimatlar:
- CI/CD adapter'ları.
- Pull request/merge quality gate.
- Release readiness ve artifact provenance.
- Deployment safety ve rollback kontrolü.
- Production telemetry ile incident feedback.
- SLO ve runtime kalite geri beslemesi.
- Kurumsal compliance framework mapping.

Çıkış kriterleri:
- Aynı policy ve evidence modeli IDE, CI/CD ve release boyunca izlenebilir.
- Kod değişikliği ile release/deployment kanıtı correlation ID üzerinden bağlanır.

---

## 24. Nihai ürünün tamamlanmış sayılma kriterleri

QualityAgent aşağıdaki koşulları karşılamadan nihai platform seviyesine ulaşmış sayılmamalıdır.

### 24.1 Platform ve entegrasyon

- En az iki büyük coding agent ailesi adapter üzerinden kullanılabilir.
- VS Code ve IntelliJ aynı Core ile çalışır.
- ACP ve MCP desteklenen entegrasyon biçimleri olarak kullanılabilir; bunların enforcement sınırları belgelenir.
- Ollama veya başka local model runtime ile kurum içi coding workflow kurulabilir.
- Her adapter capability discovery yapar; güvence seviyesi gerçek kabiliyete göre belirlenir.

### 24.2 Kalite ve güvenlik

- Sonar, lint, build, test, SCA ve seçilmiş SAST kontrolleri ortak finding modelinde birleşir.
- Yeni bulgu ile legacy bulgu ayrımı yapılır.
- Agent remediation sonrası bağımsız doğrulama zorunludur.
- Analiz eksikliği veya provider hatası başarı sayılmaz.
- Strict mode'da gate geçmeden promotion yapılamaz.

### 24.3 Agent platformu

- Agent manifest ve SDK sürümlenmiştir.
- Registry ve plugin permission modeli vardır.
- Agent'lar timeout, cancellation, budget ve health kontrolüne tabidir.
- Kurum kendi agent'ını geliştirebilir ve kurumsal registry'de dağıtabilir.
- Agent sürümleri ve çıktıları denetlenebilir.

### 24.4 Enterprise readiness

- RBAC, audit, secrets management, policy hierarchy ve waiver vardır.
- Merkezi yönetim ve local execution birlikte çalışabilir.
- Veri residency ve retention politikaları uygulanır.
- Multi-tenant izolasyon test edilmiştir.
- Operasyonel recovery ve upgrade stratejisi vardır.

### 24.5 Ölçülebilir başarı

Ürün başarısı yalnızca kaç agent geliştirildiğiyle ölçülmemelidir. Temel KPI'lar:

- AI tarafından üretilen yeni kodda bulunan ve promotion öncesi giderilen issue oranı.
- Quality Gate'in yanlış geçiş (false pass) oranı.
- Gereksiz bloklama (false block) oranı.
- Ortalama prompt-to-clean-code süresi.
- İlk turda temiz sonuç oranı.
- Ortalama remediation loop sayısı.
- Legacy issue kaynaklı gereksiz değişiklik oranı.
- Developer override/waiver oranı.
- Strict mode capability coverage.
- Agent başına maliyet ve kalite kazanımı.

---

## 25. Kritik riskler ve önlemler

| Risk | Etki | Önlem |
|---|---|---|
| MCP'yi enforcement sanmak | Coding agent tool'u çağırmadan işi bitirebilir | Lifecycle hooks, controlled runtime ve candidate workspace ile destekle |
| Platformların hook davranışı değişir | Stop veya tool block beklenildiği gibi çalışmayabilir | Version/capability detection ve contract test |
| Candidate izolasyonu yok | AI doğrudan ana workspace'i değiştirir | Strict mode'u kapat; workspace routing zorunlu |
| Sonar local ve server analizi farklı | Eksik analiz yanlış pass üretebilir | Provider capability ve coverage report |
| Legacy bulgular yeni sanılır | Gereksiz refactor ve scope creep | Baseline/fingerprint ve new-code policy |
| AI remediation yeni hata üretir | Kalite geriye gidebilir | Her turda independent validation |
| Sonsuz remediation loop | Süre ve maliyet artar | Loop/time/token budget, no-progress ve cycle detection |
| Agent prompt injection | Yetkisiz tool veya veri erişimi | Untrusted input etiketleme, permission boundary ve tool validation |
| Çok fazla agent paralel çalışır | Maliyet ve çakışma | Scheduler, concurrency limit, task dependency graph |
| Platform entegrasyonu kırılır | Kullanıcı yanlış güvence algılar | Health-check; desteklenmeyen entegrasyonu Advisory/Assisted'e düşür |
| Promotion conflict | Kullanıcı değişikliği kaybolabilir | Expected base hash, conflict state, hiçbir zaman sessiz overwrite yapmama |
| Audit'te hassas veri | Veri sızıntısı | Redaction, sınıflandırma ve retention policy |

---

## 26. Tasarım kararları — başlangıçta sabitlenmesi gerekenler

1. **Core, IDE'den bağımsız olacak.** IDE extension yalnızca client/adapter rolünde.
2. **MVP Sonar-first olacak.** Diğer agent'lar için kontratlar şimdiden tanımlanacak, uygulamaları sonraki fazlara kalacak.
3. **Hybrid architecture kullanılacak.** Deterministik araçlar analiz/doğrulama yapacak; AI agent'lar yorumlama, planlama ve remediation sağlayacak.
4. **Strict Enforcement candidate workspace gerektirecek.** Doğrudan ana workspace'te çalışan bir entegrasyon Strict olarak pazarlanmayacak.
5. **Quality Gate deterministik olacak.** LLM karar verici değil, karar destekleyici olacak.
6. **Varsayılan policy new issues üzerine kurulacak.** Legacy codebase otomatik olarak refactor edilmeyecek.
7. **Agent SDK dil bağımsız olacak.** İlk Core Rust olabilir; agent'lar tek dile mahkûm edilmeyecek.
8. **İlk dağıtım modüler monolith olacak.** Erken mikroservis karmaşıklığına girilmeyecek.
9. **Entegrasyonlar capability-based olacak.** Her platforma aynı enforcement kabiliyeti atfedilmeyecek.
10. **Fail-closed Strict mode için zorunlu olacak.** Analiz unknown ise promotion yok.

---

## 27. İlk 90 gün için uygulanabilir başlangıç sırası

Bu bölüm nihai yol haritasının yerine geçmez; ilk çalışan ürüne ulaşmak için önerilen odak sırasıdır.

### Sprint grubu A — sözleşme ve izolasyon

- Event envelope, Agent Manifest, Finding ve Validation schema'larını sabitle.
- Rust Core skeleton ve local IPC ayağa kaldır.
- Git Worktree oluşturma, snapshot hashing, candidate cleanup yap.
- Policy Engine'in minimum `RUN/SKIP/BLOCK` kararlarını uygula.

### Sprint grubu B — Sonar provider ve gate

- Sonar MCP provider'ını bağla.
- IDE bridge ve Scanner kabiliyetlerini ayrı provider olarak modelle.
- Analysis completeness ve snapshot eşleşme kontrolü ekle.
- Finding normalization ve baseline comparison yap.
- Quality Gate ve promotion controller geliştir.

### Sprint grubu C — coding agent loop

- İlk coding agent adapter'ını seç ve lifecycle capability spike'ını tamamla.
- Bulguları aynı oturuma geri besle.
- Remediation loop, max loop, timeout ve no-progress kontrollerini uygula.
- Başarılı/başarısız candidate akışlarını E2E test et.

### Sprint grubu D — IDE deneyimi ve ikinci adapter

- VS Code veya IntelliJ'den birini ilk UI olarak seç; Core'u UI'den bağımsız tut.
- Session, findings, loop ve gate ekranlarını ekle.
- İkinci coding agent adapter'ını ekle.
- Strict, Assisted ve Advisory mod davranışlarını test ve dokümante et.

90 günlük hedef; tüm agent kataloğunu tamamlamak değil, iki farklı coding workflow üzerinde çalışan, Sonar bulgusunu gerçekten düzelttiren ve doğrulama geçmeden candidate'ı terfi ettirmeyen güvenilir dikey dilimdir.

---

## 28. Son mimari hedef: ürün nasıl görünmeli?

Nihai durumda geliştirici kullandığı IDE'yi, coding agent'ı veya modeli seçer. Kurum ise QualityAgent üzerinden hangi kalite ve güvenlik kurallarının zorunlu olduğunu tanımlar.

Kullanıcı bir prompt verdiğinde QualityAgent oturumu başlatır, projeyi tanır, policy'yi yükler ve mümkünse coding agent'ı izole candidate workspace'e yönlendirir. Coding agent kod üretirken Core değişiklikleri takip eder. Değişiklik uygun bir noktaya geldiğinde Risk/Change Impact katmanı hangi kalite agent'larının çalışacağını belirler. Deterministik provider'lar kodu analiz eder; AI uzman agent'lar bulguları bağlama göre yorumlar ve düzeltme görevlerini hazırlar. Coding agent aynı oturumda düzeltmeleri uygular. Core yeni snapshot oluşturur ve tüm zorunlu kontrolleri tekrar çalıştırır.

Bu döngü, kalite kapısı geçene veya tanımlı sınır/insan onayı gereksinimi oluşana kadar sürer. Başarılı durumda Quality Gate kanıt üretir ve Promotion Controller aday değişiklikleri hedef branch/workspace'e aktarır. Başarısız veya belirsiz durumda değişiklikler izole alanda kalır; sistem başarısızlığı başarı gibi göstermez.

Kurumsal ölçekte merkezi Control Plane agent kataloğunu, policy'leri, model/provider izinlerini, audit'i ve kalite trendlerini yönetir. Yerel runner kodu ve hassas proje verisini kurumun kontrolünde tutabilir. Aynı policy ve evidence modeli daha sonra CI/CD, merge, release ve deployment aşamalarında da kullanılır.

**Sonuç olarak QualityAgent bir “Sonar eklentisi” veya “AI code reviewer” olarak kalmamalıdır. Nihai ürün, farklı coding agent'ların ürettiği yazılım değişiklikleri için bağımsız kalite kontrolü, düzeltme orkestrasyonu, güvenli promotion ve kurumsal yönetişim sağlayan genişletilebilir bir Agent Development & Quality Enforcement Platform olmalıdır.**

---

## 29. Teknik referanslar ve doğrulama notları

Aşağıdaki resmi dokümanlar entegrasyon tasarımında başlangıç referansı olarak kullanılmalıdır. Platformların özellikleri sürüm ve ürün yüzeyine göre değişebileceği için implementation sırasında ilgili dokümanların güncel sürümü ve gerçek davranışı yeniden doğrulanmalıdır.

- [SonarQube MCP Server — resmi dokümantasyon](https://docs.sonarsource.com/sonarqube-mcp-server)
- [SonarSource sonarqube-mcp-server — repository ve entegrasyon ayrıntıları](https://github.com/SonarSource/sonarqube-mcp-server)
- [SonarQube for IDE — Connected Mode](https://docs.sonarsource.com/sonarqube-server/user-guide/connected-mode)
- [GitHub Copilot — Hooks](https://docs.github.com/en/copilot/concepts/customizations/hooks)
- [GitHub Copilot — Hooks Reference](https://docs.github.com/en/copilot/reference/hooks-reference)
- [JetBrains AI Assistant — Agent Client Protocol](https://www.jetbrains.com/help/ai-assistant/acp.html)
- [JetBrains — Activate agents and add ACP agents](https://www.jetbrains.com/help/ai-assistant/activate-agents.html)
- [Agent Client Protocol](https://www.jetbrains.com/acp/)
- [VS Code — Agent Hooks](https://github.com/microsoft/vscode-docs/blob/main/docs/agent-customization/hooks.md)

### Referanslardan çıkarılan önemli teknik notlar

- SonarSource'un resmi MCP Server'ı SonarQube Server/Cloud bağlantısı ve analiz araçları sağlar. MCP server'ın IDE bridge modu, çalışan SonarQube for IDE örneğine bağlanabilen `SONARQUBE_IDE_PORT` yapılandırmasını ve `analyze_file_list` aracını içerir. Bu, IDE-local analiz ile server/Vortex/Scanner analizinin aynı şey olduğu anlamına gelmez; provider capability'leri ayrı tutulmalıdır.
- SonarQube for IDE Connected Mode, yerel geliştirme ortamını SonarQube Server/Cloud proje ayarları ve kalite profilleriyle eşleştirmeye yardımcı olur. Desteklenen dil ve kural kapsamı IDE, server sürümü ve analiz moduna göre değişebilir.
- GitHub Copilot hooks, agent lifecycle ve tool öncesi/sonrası olaylara kod çalıştırma imkânı sunar; dokümantasyonda `preToolUse` ve bazı yüzeylerde `agentStop` bloklama kabiliyeti açıklanır. Gerçek hata/timeout davranışı ve ürün yüzeyi capability testiyle doğrulanmalıdır.
- JetBrains AI Assistant, harici ACP uyumlu agent'ları AI Chat'e bağlamayı destekler. ACP bir agent bağlantı protokolüdür; QualityAgent'ın kalite gate ve promotion sisteminin yerine geçmez.
- VS Code hook davranışları da ürün ve sürüm bazında değişebilir. Adapter, capability keşfi ve failure-mode testleri olmadan Strict Enforcement garantisi vermemelidir.

---

## 30. Nihai karar özeti

QualityAgent'ın hedefi; **her şeyi yapan tek bir dev AI agent** üretmek değil, uzmanlaşmış agent'ların, deterministik araçların ve coding agent'ların güvenilir bir Core tarafından orkestre edildiği bir sistem kurmaktır.

Öncelik sırası nettir:

1. Güvenilir Core ve candidate workspace.
2. Sonar-first recursive remediation ve bağımsız Quality Gate.
3. Birden fazla coding agent ve IDE adapter'ı.
4. Build, test, lint, SCA ve security agent'ları.
5. Kurumsal policy, RBAC, audit ve enterprise control plane.
6. SDK, plugin registry ve üçüncü taraf agent ekosistemi.
7. CI/CD, release ve operasyon yaşam döngüsü boyunca uçtan uca quality governance.

**Ürünün nihai başarı tanımı:** Kullanıcı hangi coding agent'ı veya modeli seçerse seçsin, kurumun tanımladığı zorunlu kalite ve güvenlik kontrollerinden geçmemiş kod, desteklenen Strict Enforcement akışında onaylı çalışma alanına ilerleyemez; tespit edilen problemler mümkün olduğunda otomatik düzeltilir, her düzeltme bağımsız biçimde yeniden doğrulanır ve tüm kararlar denetlenebilir kanıtla saklanır.
