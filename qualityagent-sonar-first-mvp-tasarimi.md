# QualityAgent — Sonar-First MVP Teknik Tasarımı

**Belge türü:** Ürün kapsamı, mimari tasarım ve uygulama planı  
**Sürüm:** 1.2  
**Tarih:** 8 Aralık 2026  
**Hedef IDE'ler:** VS Code (MVP ilk hedef) ve IntelliJ IDEA (Phase 5)  
**Hedef coding agent'lar:** Claude Code, GitHub Copilot (VS Code agent mode) ve şirket içi OpenAI-compatible LLM'i kullanan herhangi bir istemci (Continue, Cline, Roo Code, Aider vb.)  
**Core dili:** Rust  
**MVP odağı:** Prompt ile üretilen/değiştirilen kod için Sonar doğrulaması ve recursive remediation

### Revizyon notu — v1.1

| Konu | v1.0 | v1.1 |
|---|---|---|
| Yerel LLM entegrasyonu | QualityAgent managed runtime (Ollama) | İstemciden bağımsız **OpenAI-compatible LLM Gateway** (şirket LLM'i önünde proxy) + **Managed Runtime**; Continue yalnızca gateway'i kullanan istemcilerden biri (§9.3) |
| Enforcement tabanı | Agent lifecycle (hook) | **Promotion seviyesinde gate** tüm adapter'lar için ortak taban; hook'lar Strict Mode'u ekler (§9.0) |
| Candidate izolasyonu | Tek strateji: agent worktree'de çalışır | İki strateji: `WORKTREE` ve `SNAPSHOT_REVERT` (§6.2) |
| Copilot event isimleri | `agentStop` vb. (Copilot CLI) | VS Code hooks: `Stop`, `PostToolUse` vb. (§9.2) |
| Core | Rust veya TS | **Rust** kesin; loopback HTTP + token; `rmcp` (§14) |
| Baseline | Onboarding'de tüm ağaç | Lazy, dokunulan dosya bazlı (§7.3) |
| Phase 0 | Sıralı olmayan liste | Go/no-go sıralaması (§17) |
| Tutarsızlıklar | — | Policy isimleri, varsayılanlar, eksik event'ler düzeltildi |
| **v1.2:** `SNAPSHOT_REVERT` modu | Copilot / Gateway için "Strict (doğrulanırsa)" | Ana workspace'e yazan entegrasyonlar en fazla **Assisted** olur (ana ürün planı Karar 4: Strict için candidate workspace zorunlu). Feedback döngüsü aynen çalışır; fark, değişikliğin doğrulanana kadar ana workspace'te geçici olarak bulunmasıdır (§9.6) |

---

## 1. Yönetici özeti

QualityAgent, uzun vadede kurumsal yazılım geliştirme yaşam döngüsündeki kalite ve güvence alanlarını kapsayacak bağımsız bir Agent Platform olacaktır. Ancak ilk sürümde bütün kurumsal ajanlar geliştirilmeyecektir.

**MVP'nin tek amacı:** Kullanıcının verdiği prompt sonucunda bir coding agent tarafından üretilen kodu Sonar ile analiz etmek; yeni Sonar issue'ları varsa bunları aynı coding-agent oturumuna geri göndermek; kullanıcı tarafından belirlenen maksimum düzeltme sayısı boyunca analiz–düzeltme döngüsünü tekrarlamak; doğrulama başarılı olmadan AI değişikliklerini ana çalışma alanına aktarmamaktır.

İlk sürümde yalnızca `Sonar Quality Agent` bulunur. Fortify, ESLint, test, coverage, architecture, SCA ve diğer kurumsal ajanlar sonraki fazlarda eklenecektir. Bununla birlikte ortak Agent SDK ve provider mimarisi bu ajanları eklemeye uygun tasarlanır.

### MVP başarı tanımı

Bir prompt oturumu için aşağıdaki koşulların tamamı sağlanmadan kod `PROMOTED` durumuna geçemez:

1. Prompt'un hangi coding-agent oturumuna ait olduğu bilinmelidir.
2. Coding agent'ın oluşturduğu/değiştirdiği dosyalar kesin olarak tespit edilmelidir.
3. Seçili Sonar provider, bu dosyaları seçili Quality Profile ve aktif kurallar kapsamında analiz edebilmelidir.
4. AI değişikliğine atfedilen yeni Sonar issue sayısı sıfır olmalıdır.
5. Sonar bağlantısı, analiz sonucu veya gerekli kanıt alınamıyorsa sistem başarı varsaymamalıdır.
6. Bir veya daha fazla issue bulunursa bulgular aynı coding-agent oturumuna geri gönderilmelidir.
7. Kullanıcı limitindeki düzeltme döngüleri tükenmeden veya doğrulama başarılı olmadan kod ana workspace'e aktarılmamalıdır.

> **Önemli:** "Issue'suz kod" ifadesi MVP'de varsayılan olarak "prompt'un oluşturduğu/değiştirdiği yeni kodda yeni Sonar issue bulunmaması" şeklinde tanımlanır. Tüm repository'deki önceden var olan issue'ların sıfırlanması MVP'nin varsayılan kapsamı değildir. İstenirse daha katı `ZERO_ISSUES_IN_TOUCHED_FILES` modu açılabilir.

---

## 2. Ürün kapsamı

### 2.1 MVP'de olacaklar

- Tek ortak QualityAgent Core.
- VS Code Extension ve IntelliJ Plugin istemcileri.
- Platform bağımsız Sonar Provider arayüzü.
- Kullanıcı tercihiyle Sonar MCP bağlantısı veya yerel SonarQube for IDE entegrasyonu.
- Claude Code ve VS Code Copilot için hook adaptörleri.
- Şirket içi OpenAI-compatible LLM için istemciden bağımsız QualityAgent LLM Gateway ve Managed Runtime.
- Prompt/session ilişkilendirme.
- Git diff ve değişen dosya takibi.
- Sonar issue normalizasyonu.
- Baseline/yeni issue karşılaştırması.
- Aynı coding-agent oturumuna feedback gönderme.
- Kullanıcı tanımlı maksimum repair loop.
- Strict Quality Gate ve kontrollü değişiklik aktarımı.
- Sonuç ve audit geçmişi.

### 2.2 MVP dışında kalacaklar

- Fortify, ESLint, Checkstyle, PMD, SCA, DAST ve diğer analiz ajanları.
- Unit/integration/E2E test ajanları.
- Genel amaçlı agent marketplace.
- Çok kullanıcılı merkezi yönetim sunucusu.
- Compliance, deployment, observability ve release ajanları.
- Sonar'ın kendi analiz motorunu yeniden yazmak.
- SonarQube for IDE'nin özel/internal API'lerini tersine mühendislikle kullanmak.

MVP'de yalnızca Sonar entegrasyonu yapılır; ileride yeni analiz araçları aynı `AnalyzerProvider` sözleşmesiyle eklenir.

---

## 3. Temel ürün mimarisi

```text
                    VS CODE EXTENSION               INTELLIJ PLUGIN
                 (TypeScript + Webview)            (Kotlin + UI DSL)
                           |                               |
                           +---------------+---------------+
                                           |
                                 Local Core API / IPC
                                           |
                         +-----------------v-----------------+
                         |          QUALITYAGENT CORE         |
                         |                                    |
                         |  Session Manager                   |
                         |  Coding Agent Integration Manager  |
                         |  Trigger & Policy Engine           |
                         |  Git Change Tracker                |
                         |  Sonar Orchestrator                |
                         |  Finding Normalizer                |
                         |  Baseline / New-Issue Comparator   |
                         |  Recursive Feedback Engine         |
                         |  Quality Gate / Promotion Manager  |
                         |  Audit & Session Store             |
                         +-----------------+------------------+
                                           |
                         +-----------------v------------------+
                         |          SONAR PROVIDER LAYER        |
                         |                                     |
                         |  MCP Provider                       |
                         |  Local IDE Bridge Provider          |
                         |  (Optional later: Scanner Provider)  |
                         +-----------------+------------------+
                                           |
                      +--------------------+--------------------+
                      |                                         |
            SonarQube MCP Server                     SonarQube for IDE
            (local stdio / HTTP)                    (VS Code / IntelliJ)
                      |                                         |
                      +--------------------+--------------------+
                                           |
                                  Sonar analysis results

       CODING AGENT ADAPTERS (separate integration boundary)
       ------------------------------------------------------
       Claude Code Hooks | Copilot (VS Code) Hooks | LLM Gateway (OpenAI API)
                                                   | Managed Runtime
       ------------------------------------------------------
                    | same session / prompt / feedback |
                    +---------------+-----------------+
                                    |
                          Isolated candidate workspace
                                    |
                           Quality Gate: PASS / BLOCK
                                    |
                         Promote changes on PASS only
```

### 3.1 Mimari prensipler

1. **IDE bağımsız Core:** VS Code ve IntelliJ aynı session, Sonar, feedback ve Quality Gate mantığını kullanır.
2. **Coding-agent bağımsızlığı:** Claude Code, Copilot ve OpenAI-compatible LLM Gateway için ayrı adapter bulunur; Sonar Core bu platformların iç detaylarını bilmez.
3. **Sonar provider bağımsızlığı:** Core yalnızca normalize edilmiş Sonar finding ve analysis result görür.
4. **Strict mode fail-closed:** Analiz yapılamazsa veya kanıt eksikse PASS verilmez.
5. **Same-session remediation:** Bulgu mümkün olduğunca kodu ilk üreten aynı agent session'a gönderilir.
6. **Bounded recursion:** Kullanıcı loop sayısını belirler; sonsuz döngü yoktur.
7. **Baseline-aware:** Önceden var olan issue'lar yeni issue gibi sayılmamalıdır.
8. **Isolated changes:** Başarısız candidate değişiklikleri ana workspace'e aktarılmaz.
9. **No private API dependency:** SonarQube for IDE'nin belgelenmemiş iç API'lerine bağımlılık kurulmaz.
10. **Evidence-first:** PASS kararı gerçek analiz sonuçlarına dayanır; LLM'nin kendi "düzelttim" demesi kanıt değildir.

---

## 4. Sonar entegrasyon seçenekleri

Kullanıcı extension ekranında iki ana seçenek görür. Core açısından ikisi de aynı `SonarProvider` interface'ini uygular.

### 4.1 Mod A — Sonar MCP

Kullanıcı mevcut SonarQube MCP Server bağlantısını tanıtır veya QualityAgent'ın resmi SonarSource MCP Server'ı yerel olarak başlatmasına izin verir.

Bağlantı seçenekleri:

- **STDIO:** MCP server yerel subprocess olarak çalışır. Local-first geliştirme için tercih edilir.
- **Streamable HTTP:** Kurumsal veya uzak Sonar MCP sunucusuna bağlanılır.

MCP provider yetenekleri:

- Yerel IDE bridge üzerinden dosya analizi (`analyze_file_list`).
- Yetki/ürün desteği varsa advanced analysis (bkz. §4.4).
- Issue ve rule bilgisi.
- Proje/branch bilgisi.
- Uygun server analizi mevcutsa Quality Gate durumunu sorgulama.

**Dikkat:** MCP yalnızca bir araç/protokol entegrasyonudur. `get_project_quality_gate_status` mevcut bir server analizinin sonucunu okur; tek başına yeni kaynak kod analizi başlatıldığı anlamına gelmez. Server-side Quality Gate gerekiyorsa ayrıca ilgili SonarScanner/build analysis çalıştırılmalı ve doğru branch/analysis ID sonucu sorgulanmalıdır.

### 4.2 Mod B — Local SonarQube for IDE

Kullanıcı VS Code veya IntelliJ üzerinde SonarQube for IDE eklentisini kullanır. QualityAgent kullanıcının IDE'sinde çalışan yerel analiz servisini kullanır.

MVP için önerilen güvenilir entegrasyon yolu:

1. IDE'de SonarQube for IDE'nin kurulu ve çalışır olduğunu kontrol et.
2. SonarQube for IDE'nin embedded service port bilgisini keşfet veya kullanıcıdan doğrula.
3. SonarSource'un resmi SonarQube MCP Server bridge'ini başlat.
4. `SONARQUBE_IDE_PORT` ile IDE bridge'ini yapılandır.
5. `analyze_file_list` aracılığıyla candidate workspace içindeki mutlak dosya yollarını analiz et.
6. Sonuçları ortak finding formatına dönüştür.

Bu yaklaşım, SonarQube for IDE'nin internal API'sine doğrudan erişmekten daha sürdürülebilirdir. Resmî MCP Server dokümanı `SONARQUBE_IDE_PORT` değişkenini ve `analyze_file_list` aracını tanımlar. Linux'ta Docker container kullanılıyorsa container'ın host'taki IDE servis portuna erişim gereksinimi ayrıca ele alınmalıdır.

### 4.3 Yerel analiz ile server analizi arasındaki güvence farkı

Local SonarQube for IDE analizi ile tam SonarQube Server/Cloud analizi aynı kapsamda kabul edilmemelidir.

Yerel analizde bazı proje seviyesi, architecture, injection/taint ve ileri seviye bug kuralları çalışmayabilir. Connected Mode, sunucudaki Quality Profile ve bazı gelişmiş bulguları IDE deneyimine taşır; ancak Connected Mode tek başına her yerel taramanın tam server analysis olduğu anlamına gelmez.

Bu nedenle QualityAgent her analiz sonucuyla bir **assurance level** saklamalıdır:

| Assurance level | Açıklama | Kullanıcıya gösterilecek sonuç |
|---|---|---|
| `IDE_LOCAL` | Yerel SonarQube for IDE'nin o dil/proje için çalıştırabildiği kurallar | Local Sonar checks passed |
| `IDE_CONNECTED` | Connected Mode profil ve senkronizasyonu ile yerel analiz | Connected IDE checks passed |
| `SERVER_ANALYSIS` | Server-side project/branch analysis ve Quality Gate | Sonar server analysis passed |

Strict gate, kullanıcının seçtiği assurance level'a göre çalışır. `IDE_LOCAL` sonucunu `SERVER_ANALYSIS` gibi sunmak yasaktır.

### 4.4 Deprecated araç kullanımı

SonarSource MCP Server dokümanında `analyze_code_snippet` eski/terk edilmek üzere olan yol olarak işaretlenmiştir; yeni tasarımda birincil entegrasyon buna dayandırılmamalıdır. Öncelik:

1. SonarQube for IDE bridge + `analyze_file_list`.
2. Gerekli entitlement varsa advanced analysis (v1.0'da "Vortex" olarak anılan özellik; güncel ürün adı, tool adı ve lisans gereksinimi Phase 0'da MCP server'ın `tools/list` çıktısından doğrulanmalıdır).
3. İleride, full server validation için SonarScanner adapter.

`analyze_code_snippet` yalnızca geçici uyumluluk/fallback seçeneği olarak ele alınmalı; ana MVP sözleşmesi olmamalıdır.

---

## 5. Sonar Provider sözleşmesi

Core, MCP veya IDE eklentisi ayrıntısını bilmez.

Örnek TypeScript sözleşmesi:

```typescript
export type SonarAssuranceLevel =
  | "IDE_LOCAL"
  | "IDE_CONNECTED"
  | "SERVER_ANALYSIS";

export interface SonarCapabilities {
  fileAnalysis: boolean;
  projectAnalysis: boolean;
  issueDetails: boolean;
  qualityGate: boolean;
  qualityProfile: boolean;
  connectedMode: boolean;
  supportedLanguages: string[];
  assuranceLevel: SonarAssuranceLevel;
}

export interface SonarProvider {
  id: string;
  displayName: string;

  connect(config: SonarConnectionConfig): Promise<void>;
  healthCheck(): Promise<SonarHealth>;
  getCapabilities(): Promise<SonarCapabilities>;
  getProjectContext(): Promise<SonarProjectContext>;
  analyzeFiles(request: SonarAnalysisRequest): Promise<SonarAnalysisResult>;
  getRuleDetails?(ruleKeys: string[]): Promise<SonarRule[]>;
  getQualityGate?(request: QualityGateRequest): Promise<QualityGateResult>;
  disconnect(): Promise<void>;
}
```

MVP implementasyonları:

```text
SonarProvider
  ├── SonarMcpProvider
  │     ├── Existing MCP endpoint
  │     └── Managed official SonarSource MCP process
  │
  └── SonarIdeBridgeProvider
        ├── VS Code SonarQube for IDE bridge
        └── IntelliJ SonarQube for IDE bridge

Future:
  └── SonarScannerProvider
        └── Full project/branch analysis against SonarQube Server/Cloud
```

### 5.1 Provider yetenek keşfi

Bağlantı kurulduğunda Core şu kontrolleri yapar:

- MCP server veya IDE bridge erişilebilir mi?
- Sonar analyzer dosyanın dilini destekliyor mu?
- Aktif Quality Profile/rule set bilgisi alınabiliyor mu?
- Dosya yolu provider tarafından analiz edilebiliyor mu?
- Result kapsamı ve assurance level nedir?
- Analiz sonucu güncel candidate workspace'e mi ait?
- Server-side Quality Gate gerekiyorsa branch ve analysis ID eşleşiyor mu?

Bunlardan zorunlu birinin başarısız olması halinde Strict Mode `READY` durumuna geçmez.

### 5.2 IDE bridge port keşfi

SonarQube for IDE embedded servisi `64120–64130` aralığındaki bir portu dinler. Birden fazla VS Code penceresi açıkken birden fazla port aktif olabilir. Port eşleştirmesi:

1. Aralıktaki portları tara; yanıt veren her port için bridge'in bildirdiği workspace/proje bilgisini al.
2. Candidate worktree yolunu (veya multi-root workspace'teki folder'ı) kapsayan instance'ı seç.
3. Eşleşme tekil değilse veya bulunamazsa kullanıcıdan seçim iste; Strict Mode'da tahmin yapılmaz.
4. Seçilen port session kaydına yazılır; session boyunca port değişirse provider `UNHEALTHY` olur.

Bridge'in workspace bilgisi döndürüp döndürmediği Phase 0'da doğrulanmalıdır; döndürmüyorsa port seçimi için kullanıcı onayı zorunludur.

---

## 6. Prompt-to-Code Quality Enforcement akışı

### 6.1 Oturum başlangıcı

Kullanıcı VS Code veya IntelliJ'de QualityAgent panelinden bir coding-agent oturumu başlatır veya desteklenen agent hook'u bir prompt olayı bildirir.

Core bir `QualitySession` açar ve şu verileri kaydeder:

- Session ID.
- IDE ve workspace kimliği.
- Coding agent adapter ve agent session ID.
- Kullanıcı prompt referansı/hash'i.
- Git branch ve başlangıç commit'i.
- Sonar provider ve assurance level.
- Maksimum repair loop.
- Quality policy.
- Candidate workspace/worktree yolu.

Ham prompt şirket politikasına göre saklanabilir veya yalnızca hash/metadata tutulabilir.

### 6.2 İzole candidate workspace

Tercih edilen yöntem Git Worktree kullanmaktır.

```text
repository/
  main-workspace/            # Kullanıcının mevcut çalışma alanı
  .qualityagent/
    sessions/<session-id>/
      candidate-worktree/    # Coding agent burada çalışır
      baseline.json
      session.json
      findings/
      logs/
```

Kurallar:

- AI değişiklikleri candidate worktree üzerinde yapılır.
- Kullanıcının önceden var olan staged/unstaged değişiklikleri candidate diff'ine karışmaz.
- Başarısız candidate kodu ana workspace'e kopyalanmaz.
- PASS olunca yalnızca session'a ait doğrulanmış diff promote edilir.
- Promote sırasında ana branch/workspace değişmişse otomatik overwrite yapılmaz; conflict çözümü gerekir.

IDE entegrasyonunun candidate worktree'yi analiz edebilmesi için ilgili IDE penceresi veya Sonar IDE bridge'in candidate proje kökünü görebilmesi gerekir. POC aşamasında VS Code ve IntelliJ için `analyze_file_list` ile worktree mutlak yollarının analiz edilebildiği doğrulanmalıdır. Bu teknik doğrulanamazsa local plugin modu için candidate worktree ayrı IDE penceresinde açılır veya server/scanner provider kullanılır.

**Risk (go/no-go):** `analyze_file_list`, SonarQube for IDE'nin gördüğü workspace bağlamında çalışır. Worktree workspace dışındaysa görülmeyebilir. Workspace içindeyse (`.qualityagent/...`) `.gitignore` veya exclusion ayarları yüzünden analiz dışı kalabilir. Önerilen çözüm sırası:

1. VS Code **multi-root workspace**: candidate worktree, session süresince workspace'e geçici folder olarak eklenir.
2. Worktree'nin ayrı bir VS Code penceresinde açılması.
3. Hiçbiri çalışmıyorsa provider ilgili dosyalar için `SKIPPED` döner ve Strict Mode `BLOCK` eder. Candidate dosyalar analiz için ana workspace'e kopyalanmaz, çünkü bu izolasyonu bozar.

### 6.2.1 İzolasyon stratejileri

Her coding agent seçilen dizinde çalıştırılamaz. VS Code içindeki Copilot ve VS Code'a gömülü OpenAI-compatible istemciler (Continue, Cline vb.) açık workspace'e yazar. Bu yüzden adapter başına iki strateji tanımlanır:

| Strateji | Nasıl çalışır | Kullanılan yer |
|---|---|---|
| `WORKTREE` | Agent doğrudan candidate worktree'de çalışır; ana workspace'e hiç dokunulmaz. | Claude Code (CLI/`cwd`), Managed Runtime, worktree'de açılmış ayrı VS Code penceresi |
| `SNAPSHOT_REVERT` | Session başında ana workspace'in durumu kaydedilir (base commit + mevcut staged/unstaged değişiklikler için snapshot, ör. `git stash create` ref'i). Agent ana workspace'e yazar. Session diff'i snapshot'a göre hesaplanır. PASS yoksa session diff'i geri alınır ve candidate olarak ayrı bir branch/patch'te saklanır. | Copilot, LLM Gateway istemcileri |

`SNAPSHOT_REVERT`, v1.0'daki "ana workspace'e asla dokunulmaz" ilkesini zayıflatır. Bu bilinçli bir ödünleşimdir ve şu kurallarla sınırlanır:

- Session süresince kullanıcının aynı dosyalarda yaptığı elle düzenlemeler session diff'inden ayrılamaz. Bu yüzden session açıkken ilgili dosyalarda kullanıcı düzenlemesi tespit edilirse (IDE document change, kaynağı agent değil) session `CONFLICTED` olur ve otomatik revert yapılmaz.
- Revert her zaman geri alınabilir olmalıdır: geri alınan diff silinmez, `.qualityagent/sessions/<id>/candidate.patch` olarak saklanır.
- UI, `SNAPSHOT_REVERT` modunda "değişiklikler doğrulanana kadar geçicidir" uyarısını gösterir.

### 6.3 Dosya değişikliği takibi

Coding agent `Write`, `Edit`, IDE document change veya dosya sistemi olayı ürettiğinde:

1. Session'a ait dosya yolu kaydedilir.
2. Dosyanın candidate content hash'i hesaplanır.
3. Git diff hunks ve changed lines belirlenir.
4. Silinen/yeniden adlandırılan dosyalar ayrı ele alınır.
5. Test/source ayrımı ve Sonar scope belirlenir.
6. Aynı content hash için yinelenen analiz engellenir.

Her dosya kaydında tam proje taraması yapılmaz. İsteğe bağlı hızlı yerel analiz yapılabilir; zorunlu final kontrol Agent Stop/Task Completion noktasında çalışır.

Hook veya olay kaçırılmış olabilir. Bu yüzden final kontrolden önce değişen dosya listesi her zaman `git diff` (base commit/snapshot → mevcut durum, untracked dosyalar dahil) ile yeniden hesaplanır. Hook'lardan gelen liste yalnızca ipucudur; gerçek kaynak Git'tir.

Silinen ve yeniden adlandırılan dosyalar:

- **Silinen dosya:** Analiz edilmez. Baseline'daki issue'ları "kapanmış" sayılır ve blocker üretmez. Silme işlemi promotion diff'inde yer alır.
- **Yeniden adlandırılan dosya:** Git rename tespiti (similarity ≥ %50) ile eski yol baseline'a eşlenir. Fingerprint karşılaştırması eski yolun baseline'ı ile yapılır. Eşleme kurulamazsa dosya yeni dosya sayılır.

### 6.4 Dosya içeriği ile IDE buffer'ı

SonarQube for IDE, kaydedilmemiş editor buffer'ını analiz edebilir. Agent dosyayı diske yazıp IDE henüz yeniden yüklemediyse sonuç diskle eşleşmeyebilir. Kural şudur: analizden **önce** ve **sonra** her dosyanın disk content hash'i alınır. İkisi farklıysa veya ilgili dosya IDE'de kaydedilmemiş (dirty) durumdaysa sonuç geçersiz sayılır ve analiz tekrarlanır. Phase 0'da `analyze_file_list`'in disk mi buffer mı okuduğu doğrulanmalıdır.

SonarQube for IDE'nin otomatik analizi (`toggle_automatic_analysis`) agent yazarken paralel analiz başlatabilir. Phase 0'da bunun `analyze_file_list` sonuçlarını etkileyip etkilemediği test edilir. Etkiliyorsa session süresince otomatik analiz kapatılır ve session bitince eski haline getirilir.

---

## 7. Yeni issue ve baseline politikası

Bu bölüm yanlış pozitifleri ve eski teknik borcun yeni AI değişikliğini sürekli engellemesini önler.

### 7.1 Varsayılan policy: `ZERO_NEW_ISSUES`

Başarı koşulu, prompt oturumunun oluşturduğu veya değiştirdiği yeni kod alanına atfedilen Sonar issue sayısının sıfır olmasıdır.

- Önceden var olan ve değişiklikten etkilenmeyen issue'lar blocker değildir.
- Candidate değişiklikte yeni ortaya çıkan issue blocker'dır.
- Mevcut issue'nun AI değişikliğiyle daha da kötüleşmesi veya değişmiş kod bölgesinde devam etmesi policy'ye göre blocker sayılır.
- Sonar rule/severity/classification bilgisi normalize edilerek saklanır.

### 7.2 Alternatif strict policy: `ZERO_ISSUES_IN_TOUCHED_FILES`

Kullanıcı daha katı bir ayar seçerse, AI'nın değiştirdiği dosyalarda bulunan bütün açık Sonar issue'ları blocker olur. Bu mod, legacy projelerde önceden var olan sorunların da düzeltilmesini gerektirebilir.

### 7.3 Baseline üretimi

MVP baseline stratejisi **lazy ve dosya bazlıdır**. Onboarding sırasında tüm çalışma ağacını IDE bridge ile taramak büyük repolarda pratik değildir.

1. Session başladığında base commit/snapshot kaydedilir.
2. Final kontrolde değişen her dosya için baseline cache'e bakılır. Anahtar, dosyanın **başlangıç sürümünün** content hash'idir.
3. Cache'te yoksa dosyanın başlangıç sürümü, kısa ömürlü bir baseline worktree'de (base commit + snapshot) aynı provider ve aynı Quality Profile ile analiz edilir. Sonuç content hash ile cache'lenir.
4. Yeni oluşturulan dosyaların baseline'ı boş kümedir.
5. Candidate sonuçları baseline ile finding fingerprint üzerinden karşılaştırılır.
6. Quality Profile veya analyzer sürümü değişirse cache geçersiz sayılır.

Finding fingerprint algoritması:

```text
fingerprint = sha256(
    ruleKey
  + normalized relative file path        # rename eşlemesi uygulanmış
  + normalized message                   # sayılar/identifier'lar maskelenir
  + lineContentHash                      # birincil satırın whitespace'i normalize edilmiş içeriği
  + contextHash                          # birincil satırın ±2 satırının normalize edilmiş içeriği
)
```

Eşleştirme iki aşamalıdır:

1. **Tam eşleşme:** Fingerprint aynıysa issue baseline'dandır.
2. **Gevşek eşleşme:** `ruleKey + path + lineContentHash` aynı, `contextHash` farklıysa issue baseline'dan sayılır. Ancak issue AI diff'inin değiştirdiği satır aralığına (hunk) düşüyorsa `ZERO_NEW_ISSUES` altında da blocker sayılır ("değişmiş kod bölgesinde devam eden issue", §7.1).

Sadece satır numarasına güvenilmez; AI kod eklediğinde satırlar kayar. IDE bridge sonucunda Sonar issue key bulunmayabilir. Bulunursa ek sinyal olarak kullanılır, ama tek başına kimlik sayılmaz.

### 7.4 Baseline doğrulanamıyorsa

Strict Mode'da karşılaştırma için gereken baseline yoksa QualityAgent sessizce "sıfır yeni issue" varsayamaz. İki davranış seçeneği sunulur:

- `BLOCK_UNTIL_BASELINE` (varsayılan): Baseline üretilemezse session'ı doğrulanmamış say ve promote etme.
- `FALLBACK_TO_TOUCHED_FILES`: Baseline üretilemeyen dosyalar için `ZERO_ISSUES_IN_TOUCHED_FILES` policy'sini uygula; yani o dosyadaki tüm açık issue'lar blocker olur. Kullanıcı bunu açıkça seçmelidir.

Bu ayar `sonar.baselineUnavailable` konfigürasyon anahtarıyla yönetilir (§15).

---

## 8. Recursive remediation loop

### 8.1 Loop sayısının anlamı

`maxRepairLoops = N`, ilk analizden sonra coding agent'a verilebilecek maksimum düzeltme turu sayısıdır.

- İlk analiz: 1
- Maksimum düzeltme denemesi: N
- En fazla analiz sayısı: N + 1

Örnek: `maxRepairLoops = 5` ise ilk tarama dahil en fazla 6 doğrulama yapılır.

### 8.2 Akış

```text
PROMPT_RECEIVED
      |
      v
CREATE_QUALITY_SESSION
      |
      v
CREATE_CANDIDATE_WORKTREE
      |
      v
CODING_AGENT_GENERATES_CODE
      |
      v
DETECT_CHANGED_FILES
      |
      v
RUN_SONAR_ANALYSIS
      |
      v
NORMALIZE_AND_COMPARE_FINDINGS
      |
      +----------------------------+
      |                            |
      v                            v
  ZERO NEW ISSUES              ISSUES FOUND
      |                            |
      v                            v
  FINAL QUALITY PASS        repairCount < maxRepairLoops?
      |                            |
      v                      +-----+------+
  PROMOTE DIFF              |            |
      |                    YES           NO
      v                     |             |
  SESSION COMPLETE         v             v
                     FEEDBACK SAME     BLOCK / KEEP
                     CODING SESSION   CANDIDATE ISOLATED
                           |
                           v
                    CODING AGENT FIXES
                           |
                           +----> RUN_SONAR_ANALYSIS
```

### 8.3 Feedback payload

Bulgular coding agent'a makine tarafından işlenebilir ve kısa, uygulanabilir bir paket olarak iletilmelidir.

```json
{
  "qualitySessionId": "qa_01J...",
  "iteration": 2,
  "maxRepairLoops": 5,
  "decision": "BLOCK_AND_REPAIR",
  "provider": "sonarqube-ide-bridge",
  "assuranceLevel": "IDE_CONNECTED",
  "findings": [
    {
      "ruleKey": "java:S2259",
      "severity": "MAJOR",
      "type": "BUG",
      "file": "src/main/java/example/UserService.java",
      "line": 42,
      "message": "A null pointer dereference is possible.",
      "remediation": "Validate the nullable value before dereferencing it.",
      "introducedByCurrentSession": true
    }
  ],
  "constraints": [
    "Fix all findings introduced by this session.",
    "Do not suppress, deactivate, or mark findings as false positive.",
    "Do not modify unrelated files.",
    "Do not weaken tests or quality rules.",
    "Preserve existing behavior and public contracts."
  ]
}
```

Feedback aynı coding-agent session'a iletilir. Yeni ve bağlamsız bir agent başlatmak varsayılan davranış değildir.

### 8.4 Feedback kuralları

- AI'ya yalnızca issue sayısı değil, rule key, location, message, severity ve ilgili kod bağlamı verilir.
- AI'nın Sonar rule'larını kapatmasına veya issue'yu false positive olarak işaretlemesine izin verilmez.
- AI yalnızca candidate worktree içinde değişiklik yapabilir.
- Önceki düzeltme denemeleri ve yeniden ortaya çıkan issue'lar session memory'de tutulur.
- Aynı patch'in tekrar tekrar üretilmesi tespit edilir; tekrar eden başarısızlık loop'u tüketir.
- AI'nın kendi "resolved" beyanı kabul edilmez; Sonar yeniden analiz eder.

---

## 9. Coding Agent entegrasyonları ve enforcement kabiliyeti

QualityAgent her coding agent için bir adapter kullanır. Adapter başlatılırken yeteneklerini bildirir.

### 9.0 İki katmanlı enforcement

1. **Promotion gate (taban, tüm adapter'lar):** Kod hangi agent veya istemci tarafından üretilmiş olursa olsun, Sonar PASS olmadan candidate'tan kalıcı duruma geçmez (`WORKTREE`: ana workspace'e aktarılmaz; `SNAPSHOT_REVERT`: geri alınır). Bu katman agent'ın iş birliğine ihtiyaç duymaz.
2. **Lifecycle enforcement (Strict Mode):** Agent tamamlanmayı engelleyebiliyor ve aynı session'a feedback alabiliyorsa repair loop otomatik çalışır. Strict Mode ayrıca candidate workspace izolasyonu (`WORKTREE`) gerektirir. Bu iki koşuldan biri eksikse sistem `ASSISTED` moddadır: gate yine korur; agent lifecycle mevcutsa (Copilot, Gateway) repair loop otomatik çalışır ama değişiklik doğrulanana kadar ana workspace'te geçicidir (`SNAPSHOT_REVERT`), lifecycle yoksa düzeltme döngüsü kullanıcı veya agent tarafından tetiklenir (v1.2).

Bu ayrım sayesinde yeni bir istemci desteklenmese bile ürün güvencesini kaybetmez; yalnızca otomatik düzeltme özelliğini kaybeder.

```typescript
export interface CodingAgentCapabilities {
  capturePrompt: boolean;
  identifySession: boolean;
  observeFileChanges: boolean;
  runInCandidateWorkspace: boolean;
  injectFeedbackSameSession: boolean;
  blockCompletion: boolean;
  resumeAfterBlock: boolean;
}

export interface CodingAgentAdapter {
  id: string;
  detect(): Promise<boolean>;
  getCapabilities(): Promise<CodingAgentCapabilities>;
  startOrAttachSession(context: QualitySessionContext): Promise<AgentSessionRef>;
  injectFeedback(session: AgentSessionRef, feedback: QualityFeedback): Promise<void>;
  blockOrContinue?(session: AgentSessionRef, reason: string): Promise<void>;
  closeSession(session: AgentSessionRef): Promise<void>;
}
```

### 9.1 Claude Code

- Session/prompt lifecycle ve dosya araç event'leri hook'larla izlenir.
- `PostToolUse`/ilgili olaylarda candidate dosya değişiklikleri kaydedilir.
- `Stop` aşamasında QualityAgent final Sonar kontrolünü çalıştırır.
- Issue varsa Stop hook block kararı ve sebebiyle coding agent'ın devam etmesini sağlar.
- Claude aynı session'da düzeltme yapar; sonraki Stop'ta Sonar tekrar çalışır.
- Claude Code'un kendi Stop hook devam/tekrar sınırları QualityAgent loop sayısıyla birlikte yönetilir. QualityAgent limiti daha düşükse önce o uygulanır; platform limiti daha düşükse Strict Mode bu sınırın üzerine çıkamaz.

### 9.1.1 Hook ortak sözleşmesi (Claude Code ve VS Code Copilot)

Claude Code ve VS Code agent hooks aynı temel formatı kullanır: stdin'den JSON (`session_id`, `cwd`, `hook_event_name`, `stop_hook_active` ...) okunur, stdout'a JSON yazılır. `Stop` olayında `{"decision": "block", "reason": "..."}` döndürmek agent'ı yeni bir tura zorlar ve `reason` o turun prompt'u olur. Bu nedenle MVP'de **tek bir hook binary'si** (`qa-hook`, Rust) iki agent için kullanılır. Hangi agent'ın çağırdığı, payload alanlarından ve kurulum sırasında verilen `--agent` argümanından anlaşılır.

Kurallar:

- `qa-hook` **durumsuzdur.** `session_id` ile Core'a sorar; `repairCount`, policy ve karar Core'dadır.
- `stop_hook_active=true` geldiğinde hook kısa devre yapmaz; karar yine Core'a sorulur. Sonsuz döngüyü Core'un `maxRepairLoops` sayacı önler.
- Limit dolduğunda hook agent'ın durmasına izin verir, ancak Core session'ı `BLOCKED` olarak işaretler ve promotion gerçekleşmez. Bunun nedeni şudur: agent'ı süresiz bloklamak yerine kodu izole tutmak daha güvenlidir.
- **Core'a ulaşılamıyorsa** hook agent'ı bloklamaz (aksi halde agent sonsuz döngüye girer). Kalıcı bir "doğrulanmadı" işareti yazar (`.qualityagent/sessions/pending/<session_id>`). Core açıldığında bu session `INTERRUPTED` olur ve promotion yapılmaz. Fail-closed garantisi promotion katmanında sağlanır.
- **Timeout:** Hook, Sonar analizini senkron bekler. Hook timeout'u kurulumda platform üst sınırına yakın ayarlanır (öneri: 300 sn). Analiz bu süreyi aşarsa hook `block` döndürür ve reason olarak "analiz sürüyor, bekleyip tekrar durmayı dene" mesajını verir. Analiz Core'da arka planda tamamlanır ve sonraki Stop'ta sonuç hazırdır. Bu tur repair loop sayacını artırmaz.

### 9.2 GitHub Copilot (VS Code agent mode)

- VS Code agent hooks (Preview) kullanılır. Olaylar: `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`. (v1.0'daki `agentStop`/`userPromptSubmitted` isimleri Copilot CLI'a aittir; Copilot CLI desteği ileride aynı adapter'a eklenebilir.)
- `Stop` olayında §9.1.1 sözleşmesi uygulanır.
- İzolasyon stratejisi: `SNAPSHOT_REVERT` (§6.2.1). Copilot açık workspace'e yazar.
- Hook özelliği Preview olduğundan sürüm farkları capability negotiation ile doğrulanır: `Stop` → `block` → yeni tur zinciri (`stop_hook_active=true`) gözlendiğinde adapter "doğrulandı" olarak işaretlenir. `SNAPSHOT_REVERT` ile çalıştığı için varsayılan mod **Assisted**'dır (§9.6, v1.2 kararı).
- Hook bulunmayan sürümde sistem `ASSISTED` moda düşer (§9.0); MCP tool eklemek Strict Mode için yeterli sayılmaz.

### 9.3 Şirket içi OpenAI-compatible LLM (istemciden bağımsız)

**Gereksinim:** Şirketin yerel LLM'i OpenAI-compatible API sunar (`/v1/chat/completions`). Bu LLM'i kullanan **herhangi bir** istemcide (Continue, Cline, Roo Code, Aider, Copilot BYOK, şirket içi araçlar...) QualityAgent çalışmalıdır. Tek bir istemcinin hook API'sine bağımlı olunmaz.

İki entegrasyon yolu sunulur:

#### 9.3.1 QualityAgent LLM Gateway (varsayılan)

QualityAgent Core, şirket LLM'inin önünde yerel bir **OpenAI-compatible proxy** çalıştırır (ör. `http://127.0.0.1:<port>/v1`). İstemci, LLM endpoint'i olarak şirket LLM'i yerine bu adresi kullanır. Başka bir istemci değişikliği gerekmez.

```text
Herhangi bir istemci ──OpenAI API──> QualityAgent Gateway ──OpenAI API──> Şirket LLM'i
   (Continue, Cline, ...)               │
                                        └── Session tespiti, final cevap tespiti, Sonar gate
```

Çalışma prensibi:

1. **Session tespiti:** OpenAI API'de session kimliği yoktur. Gateway, konuşmayı mesaj dizisinin önekinin (system + ilk user mesajı) hash'i ile tanımlar. İstemci destekliyorsa `X-QualityAgent-Session` header'ı da kullanılır. Workspace, gateway'in hangi workspace için başlatıldığına göre belirlenir: gateway her workspace için ayrı porttan veya `X-QualityAgent-Workspace` header'ı ile çalışır.
2. **Final cevap tespiti:** Agentic istemcilerde modelin `tool_calls` içermeyen bir cevap üretmesi, agent'ın turu bitirmek üzere olduğu anlamına gelir. Bu an, Claude Code'daki `Stop` olayının karşılığıdır.
3. **Gate:** Gateway final cevabı istemciye göndermeden önce bekletir, Core'a final kontrolü yaptırır (`git diff` → değişen dosyalar → Sonar).
   - **PASS:** Bekletilen cevap istemciye aynen iletilir.
   - **Issue var ve limit dolmadı:** Gateway feedback payload'ını (§8.3) konuşmaya bir `user` mesajı olarak ekler ve şirket LLM'ini **kendisi tekrar çağırır.** Model, istemcinin tanımladığı araçlarla düzeltme `tool_calls` üretir. Gateway bu cevabı istemciye iletir. İstemci araçları kendi yürütür ve döngü doğal olarak devam eder. Araç isimleri istemcinin kendi `tools` tanımından geldiği için gateway araç uydurmaz.
   - **Limit doldu:** Final cevap, başına QualityAgent'ın BLOCK özeti eklenerek iletilir. Session `BLOCKED` olur ve promotion gerçekleşmez.
4. **Feedback'in kalıcılığı:** İstemcinin geçmişinde gateway'in eklediği feedback mesajı yoktur. Gateway, sonraki isteklerde aynı session için eklediği mesajları doğru konuma yeniden yerleştirir. Böylece model tutarlı bir bağlam görür ("same-session").
5. **Streaming:** `stream=true` isteklerde gateway cevabı tamponlar. `tool_calls` içeren cevaplar akış halinde hemen iletilir. Yalnızca final (tool_call içermeyen) cevap gate süresince bekletilir. Uzun analizlerde istemci timeout'unu önlemek için SSE yorum satırı (`: keep-alive`) gönderilir.
6. **Tool-call desteklemeyen istemciler** (yalnızca sohbet veya autocomplete): Final cevap tespiti anlamlı değildir. Bu istemciler için gateway sadece geçirgen davranır ve yalnızca promotion gate (§9.0) uygulanır.

Yetenekler: `identifySession` (heuristik), `observeFileChanges` (Git üzerinden), `blockCompletion` (final cevabı bekleterek), `injectFeedbackSameSession` (mesaj enjeksiyonu). İzolasyon stratejisi `SNAPSHOT_REVERT`'tür, çünkü istemciler açık workspace'e yazar.

Bilinen sınırlar (Phase 0'da istemci başına doğrulanacak):

- Bazı istemciler final cevaptan sonra kendi "attempt_completion" benzeri aracını çağırır (ör. Cline/Roo). Bu istemcilerde final sinyali, tool_call içermeyen cevap değil bu araç çağrısıdır. Gateway, istemciye özel **final sinyali profilleri** ile yapılandırılır; varsayılan profil "tool_calls yok"tur.
- Session heuristiği konuşma özetleme (context compaction) yapan istemcilerde kopabilir. Kopma tespit edilirse yeni session açılır ve eski session `INTERRUPTED` olur. Promotion gate bu durumda da korur.
- Gateway, şirket LLM'ine erişim için gereken kimlik bilgilerini OS credential store'dan alır; istemciye yerel ve kısa ömürlü bir token verilir.

#### 9.3.2 QualityAgent Managed Runtime (opsiyonel, tam Strict)

İstemci kullanmak istemeyen veya `WORKTREE` izolasyonu zorunlu olan kurumlar için QualityAgent kendi agent döngüsünü çalıştırır: prompt VS Code panelinden alınır, şirket LLM'i (veya Ollama) OpenAI-compatible API ile çağrılır, dosya araçları yalnızca candidate worktree'ye yazabilir. Lifecycle ve loop kontrolü tamamen Core'dadır. MVP'de basit bir araç seti (read/write/edit/list/search) ile sınırlıdır ve Phase 3'te gateway'den sonra gelir.

### 9.4 IntelliJ / diğer coding assistant'lar

IntelliJ Plugin Core'a bağlanır; Sonar IDE provider IntelliJ'deki yerel SonarQube for IDE servisiyle çalışır.

Ancak IntelliJ içindeki herhangi bir üçüncü taraf coding assistant'ın tamamlanma event'ini engelleme ve aynı session'a feedback enjekte etme yeteneği varsayılamaz. Strict Mode yalnızca:

1. ilgili assistant için desteklenen lifecycle adapter mevcutsa veya
2. kod üretimi QualityAgent tarafından yönetilen agent session üzerinden yapılıyorsa veya
3. assistant şirket LLM'ine QualityAgent LLM Gateway üzerinden bağlanıyorsa (§9.3.1; gateway IDE'den bağımsızdır)

aktif olmalıdır.

Sadece MCP araçlarını tanıtmak, AI'ın bu araçları her seferinde çağıracağını garanti etmez.

### 9.5 Strict Mode için minimum adapter kabiliyetleri

Aşağıdaki koşullar olmadan "enforce" modu aktif edilmez:

- `identifySession = true`
- `runInCandidateWorkspace = true`
- `injectFeedbackSameSession = true` veya QualityAgent managed runtime
- `blockCompletion = true` veya QualityAgent managed runtime
- `observeFileChanges = true`

Bu koşullar yoksa ürün `MONITOR/ASSISTED` moduna düşer ve kullanıcıya "zorunlu enforcement sağlanmıyor" bilgisini açıkça gösterir.

`runInCandidateWorkspace` v1.1'de "`WORKTREE` veya `SNAPSHOT_REVERT` stratejilerinden biri uygulanabiliyor" anlamına gelir (§6.2.1).

### 9.6 MVP adapter yetenek matrisi

| Yetenek | Claude Code | VS Code Copilot | LLM Gateway (herhangi bir OpenAI-compatible istemci) | Managed Runtime |
|---|---|---|---|---|
| `identifySession` | ✅ `session_id` | ✅ `session_id` | ⚠️ Heuristik (mesaj öneki hash'i / header) | ✅ |
| `observeFileChanges` | ✅ `PostToolUse` + Git | ✅ `PostToolUse` + Git | ✅ Git | ✅ |
| İzolasyon | `WORKTREE` | `SNAPSHOT_REVERT` | `SNAPSHOT_REVERT` | `WORKTREE` |
| `blockCompletion` | ✅ `Stop` hook | ✅ `Stop` hook (Preview) | ✅ Final cevabı bekletme | ✅ |
| `injectFeedbackSameSession` | ✅ `reason` | ✅ `reason` | ✅ Mesaj enjeksiyonu | ✅ |
| Varsayılan mod | Strict | **Assisted** (`SNAPSHOT_REVERT`) | **Assisted** (`SNAPSHOT_REVERT`); tool-call kullanmayan istemciler yalnızca promotion gate | Strict |

**v1.2 kararı:** Ana ürün planının 4. kararı gereği Strict Mode, değişikliklerin bir candidate workspace'te izole edilmesini şart koşar. `SNAPSHOT_REVERT` ile çalışan entegrasyonlar (Copilot, LLM Gateway istemcileri) bu nedenle **en fazla Assisted** olur. Assisted modda da Stop/final-cevap engelleme, aynı oturuma feedback ve döngü limiti aynen uygulanır; BLOCK sonunda değişiklik geri alınır ve `candidate.patch` olarak saklanır. Kullanıcı Copilot ile Strict istiyorsa Copilot'ı candidate worktree'de açılmış ayrı bir VS Code penceresinde (veya multi-root klasör olarak) çalıştırır; bu durumda oturum `WORKTREE` stratejisiyle açılır. Mod çözümlemesi `qa-policy::resolve_mode` içindedir ve eksik koşullar `missingForStrict` alanında kullanıcıya gösterilir.

---

## 10. Quality Gate karar modeli

### 10.1 PASS koşulları

```text
PASS only if:
  provider_health == HEALTHY
  AND analysis_completed == true
  AND hash_before_analysis == hash_after_analysis == current_candidate_hash
  AND no_dirty_ide_buffers_for_changed_files
  AND assurance_level >= configured_minimum_assurance
  AND baseline_is_valid == true
  AND blocking_new_issue_count == 0
  AND no_unanalyzed_changed_files
```

Kullanıcı `ZERO_ISSUES_IN_TOUCHED_FILES` seçtiyse `blocking_new_issue_count` yerine touched file'larda bulunan tüm açık issue'lar değerlendirilir.

### 10.2 BLOCK koşulları

- Bir veya daha fazla yeni blocking Sonar issue.
- Analiz tamamlanmadı veya timeout oldu.
- Provider bağlantısı kesildi.
- Değişen dosyalardan biri analiz kapsamı dışında kaldı.
- Analyzer dil desteği yok.
- Baseline güvenilir değil.
- Sonuç candidate content hash ile eşleşmiyor.
- Maksimum repair loop tükendi.
- Coding agent aynı session'a feedback alamıyor.

`BLOCK` durumunda candidate worktree korunur fakat ana workspace'e promote edilmez. `SNAPSHOT_REVERT` stratejisinde session diff'i `candidate.patch` olarak saklanır ve ana workspace session başlangıcındaki durumuna geri döndürülür. Kullanıcı isterse "doğrulanmamış olarak uygula" seçeneğiyle patch'i bilinçli olarak geri getirebilir. Bu eylem audit'e `OVERRIDE` olarak yazılır ve kurumsal policy ile kapatılabilir.

### 10.3 Kod aktarımı

PASS sonrasında Promotion Manager:

1. Başlangıç commit'ini ve güncel ana workspace durumunu karşılaştırır.
2. Sadece QualityAgent session diff'ini çıkarır.
3. Kullanıcının bağımsız değişikliklerine dokunmaz.
4. Conflict varsa otomatik üzerine yazmak yerine aktarımı durdurur.
5. Promote edilen diff'in hash'ini ve Sonar analysis ID/hash'ini audit kaydına yazar.

`SNAPSHOT_REVERT` stratejisinde değişiklikler zaten ana workspace'tedir. Bu durumda PASS'te promotion, session'ın `PROMOTED` olarak işaretlenmesi ve snapshot'ın serbest bırakılmasından ibarettir. İsteğe bağlı olarak session diff'i ayrı bir commit olarak da hazırlanabilir.

---

## 11. Extension kullanıcı arayüzü

### 11.1 Ana ekran

```text
┌──────────────────────────────────────────┐
│ QualityAgent                              │
│ Sonar Quality Enforcement                 │
├──────────────────────────────────────────┤
│ Enforcement             [ ON ]            │
│ Coding Agent             Claude Code      │
│ Sonar Provider           Local IDE        │
│ Assurance Level          IDE_CONNECTED    │
├──────────────────────────────────────────┤
│ Sonar Integration                         │
│ ( ) Sonar MCP Server                       │
│ (•) Local SonarQube for IDE                 │
│                                          │
│ Connection Status         Connected        │
│ Project / Quality Profile  Detected        │
├──────────────────────────────────────────┤
│ Quality Policy                             │
│ (•) Zero new issues                        │
│ ( ) Zero issues in touched files           │
│ Maximum repair loops       [ 5 ]           │
│ Minimum assurance          [ IDE_LOCAL ]   │
├──────────────────────────────────────────┤
│ Current Session                            │
│ Prompt received                            │
│ Candidate workspace ready                  │
│ Sonar analysis                             │
│ Repair iteration 0 / 5                     │
│ Status: WAITING_FOR_AGENT                  │
└──────────────────────────────────────────┘
```

### 11.2 Kullanıcı ayarları

| Ayar | Varsayılan | Açıklama |
|---|---|---|
| Enforcement | ON | Quality Gate zorunlu mu? |
| Sonar provider | Auto detect | MCP veya local IDE seçimi |
| Policy | `ZERO_NEW_ISSUES` | Yeni issue sıfır olmalı |
| Max repair loops | 5 | İlk analizden sonraki maksimum düzeltme sayısı |
| Minimum assurance | `IDE_LOCAL` | Kabul edilen en düşük analiz kapsamı |
| Candidate isolation | Adapter'a göre | `WORKTREE` veya `SNAPSHOT_REVERT` (§6.2.1) |
| Re-run unchanged files | OFF | Aynı hash'li dosyaları tekrar analiz etme |
| Show intermediate findings | OFF | Ara bulguların tam detayını gösterme (iterasyon sayacı ve rule key listesi her zaman görünür) |
| Keep failed candidate | ON | Loop bittiğinde candidate worktree'yi koruma |

Ara döngülerde kullanıcıya tam hata raporu sunulmaz. `Analyzing`, `Fixing`, `Re-validating` gibi durum bilgileri ile iterasyon sayacı ve bulunan rule key'leri (ör. `java:S2259 ×2`) gösterilir. Böylece kullanıcı neden beklediğini görür. Loop limiti tükenirse nihai BLOCK ve çözülemeyen issue'lar gösterilir.

---

## 12. Event modeli

MVP'de ihtiyaç duyulan event'ler:

| Event | Kaynak | Core davranışı |
|---|---|---|
| `PROJECT_OPENED` | IDE client | Project profile ve provider discovery |
| `QUALITY_SESSION_CREATED` | Extension/Core | Session, policy ve candidate workspace oluştur |
| `PROMPT_SUBMITTED` | Agent adapter | Prompt/session ilişkilendir |
| `AGENT_TOOL_PRE` | Agent adapter | Gerekli izin kontrolü |
| `FILE_CHANGED` | Hook/IDE/file tracker | Candidate diff ve content hash güncelle |
| `AGENT_STOP_REQUESTED` | Agent adapter | Final Sonar validation başlat |
| `SONAR_ANALYSIS_STARTED` | Sonar Orchestrator | Analiz kaydı oluştur |
| `SONAR_ANALYSIS_COMPLETED` | Sonar Provider | Findings normalize et |
| `QUALITY_GATE_BLOCKED` | Gate | Feedback oluştur |
| `AGENT_FEEDBACK_SENT` | Agent adapter | Repair loop sayacını ilerlet |
| `QUALITY_GATE_PASSED` | Gate | Promotion başlat |
| `CANDIDATE_PROMOTED` | Promotion Manager | Session tamamla |
| `REPAIR_LIMIT_REACHED` | Loop Engine | Candidate'i koru, promote etme |
| `SESSION_INTERRUPTED` | Core / hook pending marker | Core kapandı veya hook Core'a ulaşamadı; promote etme |
| `SESSION_CONFLICTED` | File tracker | `SNAPSHOT_REVERT` modunda kullanıcı aynı dosyayı düzenledi; otomatik revert yapma |
| `USER_CANCELLED` | IDE client | Candidate'i koru, promote etme |
| `PROMOTION_OVERRIDDEN` | IDE client | Kullanıcı doğrulanmamış patch'i bilinçli uyguladı; audit'e yaz |

Event'ler idempotent işlem kimliği ve `qualitySessionId` taşımalıdır. Aynı `AGENT_STOP_REQUESTED` event'inin tekrar teslim edilmesi ikinci bir eşzamanlı Sonar taraması başlatmamalıdır.

---

## 13. Veri modelleri

### 13.1 QualitySession

```typescript
interface QualitySession {
  id: string;
  workspaceId: string;
  ide: "vscode" | "intellij";
  codingAgentId: string;
  codingAgentSessionId: string;
  promptHash?: string;
  baseCommit?: string;
  candidatePath: string;
  isolation: "WORKTREE" | "SNAPSHOT_REVERT";
  snapshotRef?: string;           // SNAPSHOT_REVERT için başlangıç durumu
  enforcementMode: "STRICT" | "ASSISTED";
  sonarProviderId: string;
  assuranceLevel: SonarAssuranceLevel;
  policy: "ZERO_NEW_ISSUES" | "ZERO_ISSUES_IN_TOUCHED_FILES";
  maxRepairLoops: number;
  repairCount: number;
  status: QualitySessionStatus;
  createdAt: string;
  updatedAt: string;
}
```

### 13.2 SonarFinding

```typescript
interface SonarFinding {
  providerIssueId?: string;
  fingerprint: string;
  ruleKey: string;
  severity?: string;
  type?: string;
  softwareQuality?: string;
  relativePath: string;
  message: string;
  startLine?: number;
  endLine?: number;
  status?: string;
  introducedBySession?: boolean;
  baselineMatch?: boolean;
  rawProviderData?: unknown;
}
```

### 13.3 AnalysisResult

```typescript
interface SonarAnalysisResult {
  analysisId: string;
  qualitySessionId: string;
  providerId: string;
  assuranceLevel: SonarAssuranceLevel;
  candidateContentHash: string;
  analyzedFiles: string[];
  skippedFiles: string[];
  findings: SonarFinding[];
  completed: boolean;
  startedAt: string;
  finishedAt: string;
}
```

---

## 14. Önerilen teknoloji yığını

| Katman | MVP teknolojisi | Sorumluluk |
|---|---|---|
| VS Code client | TypeScript Extension API | UI, hooks/commands, workspace, diff |
| IntelliJ client | Kotlin + IntelliJ Platform SDK | UI, project/workspace, actions, IPC |
| Shared Core | Rust local daemon (`tokio`, `axum`) | Session, event, policy, loop, Sonar orchestration, gate |
| Core API | Loopback HTTP (`127.0.0.1`) + WebSocket (UI event'leri); her istekte yerel auth token | IDE extension, `qa-hook` ve gateway ile iletişim |
| Hook istemcisi | Rust `qa-hook` binary'si | Claude Code ve VS Code Copilot hook'ları (§9.1.1) |
| LLM Gateway | Core içinde OpenAI-compatible proxy (`axum` + `reqwest`, SSE) | Şirket LLM'i önünde gate (§9.3.1) |
| Sonar integration | Official SonarQube MCP Server; Rust tarafında MCP istemcisi `rmcp` | MCP ve IDE bridge |
| Git | `git` CLI (allowlist ile); ileride `gix` | Worktree, snapshot, diff, rename tespiti |
| Candidate isolation | Git Worktree | AI değişiklik izolasyonu |
| State storage | SQLite | Session, findings, baseline, audit |
| Config | YAML/JSON | Project policy ve provider ayarları |
| Logs | Structured JSON | Debug ve audit |

Core Rust ile yazılır. Bu, Core'un VS Code ve IntelliJ'den bağımsız tek bir yerel binary olarak dağıtılmasını sağlar. İki ayrı IDE için iki ayrı business logic oluşturulmaz.

Kesinleşen kararlar:

- **Daemon yaşam döngüsü:** Core'u VS Code extension başlatır. Extension yoksa `qa-hook` ilk çağrıda Core'u başlatabilir. Port ve token `~/.qualityagent/runtime.json` dosyasına yazılır; dosya izinleri yalnızca kullanıcıya açıktır (`0600`). Tek instance, kullanıcı başına bir lock dosyası ile garanti edilir.
- **Bağımlılıklar:** Resmi SonarQube MCP Server Java tabanlıdır. Bu yüzden bir Java runtime (veya Docker) gerektirir. Kurulum sihirbazı bunu kontrol eder. Linux'ta Docker kullanılıyorsa IDE portuna erişim için host network gerekir.
- **Uzun analizler:** Analiz istekleri Core'da kuyruğa alınır ve session başına tek eşzamanlı analiz çalışır (§16/9).

---

## 15. Örnek proje konfigürasyonu

```yaml
qualityagent:
  version: 1
  enforcement:
    enabled: true
    mode: strict
    policy: ZERO_NEW_ISSUES
    maxRepairLoops: 5
    candidateIsolation: auto # auto | worktree | snapshot-revert
    promoteOnlyOnPass: true
    allowUnverifiedOverride: false # kurumsal policy ile kapatılabilir

  sonar:
    provider: auto # auto | mcp | ide-local
    minimumAssurance: IDE_LOCAL
    failOnUnavailable: true
    analyzeChangedFilesOnly: true
    requireCompleteFileAnalysis: true
    useServerQualityGateWhenAvailable: true
    baselineUnavailable: BLOCK_UNTIL_BASELINE # BLOCK_UNTIL_BASELINE | FALLBACK_TO_TOUCHED_FILES
    ideBridgePort: auto # auto | 64120-64130

  codingAgents:
    preferred: auto
    requireSameSessionFeedback: true
    requireCompletionBlocking: true
    requireCandidateWorkspace: true

  llmGateway:
    enabled: true
    listen: 127.0.0.1:0          # 0 = otomatik port
    upstream: https://llm.sirket.local/v1   # şirket OpenAI-compatible endpoint'i
    upstreamCredential: os-keychain:qualityagent/company-llm
    finalSignalProfile: auto     # auto | no-tool-calls | attempt-completion
    gateTimeoutSeconds: 300

  reporting:
    showIntermediateFindings: false
    showFinalBlockedFindings: true
    keepFailedCandidate: true

  exclusions:
    paths:
      - "**/generated/**"
      - "**/build/**"
      - "**/dist/**"
```

Bu konfigürasyon örnektir. Kurumsal policy ile gelen zorunlu ayarlar kullanıcı tarafından gevşetilememelidir.

---

## 16. Güvenlik ve dayanıklılık

1. Sonar token'ları plaintext project config içine yazılmaz; OS credential store veya secret manager kullanılır.
2. MCP command line argümanlarına token konulmaz; environment/credential store tercih edilir.
3. Candidate worktree dışında dosya yazma izni verilmez.
4. Sonar issue status değiştirme veya false-positive işaretleme araçları MVP'de expose edilmez.
5. MCP tool erişimi mümkün olduğunda read-only ve gerekli en düşük toolset ile sınırlandırılır.
6. Shell/CLI yürütme gerekiyorsa allowlist ve timeout uygulanır.
7. LLM'ye gönderilen source context kurum politikasına göre sınırlandırılır; local LLM tercih edilebilir.
8. Her analysis sonucu candidate content hash ile bağlanır; kod değiştikten sonra eski analiz sonucu kullanılamaz.
9. Aynı session için tek bir final gate çalışır; concurrency lock uygulanır.
10. Core kapanırsa session `INTERRUPTED` kalır; PASS varsayılmaz.
11. Kullanıcı iptal ederse candidate otomatik promote edilmez.
12. Loop tükenirse candidate korunur, ana workspace değişmeden kalır (`SNAPSHOT_REVERT` modunda başlangıç durumuna geri döner).
13. LLM Gateway yalnızca `127.0.0.1` üzerinde dinler ve yerel token ister. Şirket LLM'inin kimlik bilgisi istemcilere hiç verilmez.
14. Gateway, prompt ve cevap içeriklerini varsayılan olarak saklamaz; audit'e yalnızca hash ve metadata yazar (§6.1 politikasıyla uyumlu).
15. Gateway'in enjekte ettiği feedback mesajları yalnızca QualityAgent'ın ürettiği yapılandırılmış payload'dır (§8.3); dosya içeriği veya Sonar dışından gelen metin enjekte edilmez.

---

## 17. MVP geliştirme fazları

### Phase 0 — Teknik doğrulama / POC

Amaç: En riskli entegrasyon varsayımlarını kod yazımından önce doğrulamak. MVP hedefi VS Code'dur; IntelliJ doğrulamaları Phase 5'e kaydırılmıştır.

Sıralı adımlar (her biri bir sonrakinin ön koşuludur):

1. **[Go/no-go] Sonar IDE bridge + candidate dosyaları:** VS Code + SonarQube for IDE + resmi MCP Server (`SONARQUBE_IDE_PORT`) ile:
   - (a) Ana workspace dosyaları,
   - (b) multi-root olarak eklenmiş worktree dosyaları,
   - (c) workspace dışı worktree dosyaları

   için `analyze_file_list` sonuçlarını karşılaştır. Disk mi buffer mı okunduğunu, otomatik analizin etkisini ve port keşfini doğrula. (a) çalışıp (b) çalışmıyorsa `SNAPSHOT_REVERT` tüm adapter'lar için varsayılan olur.
2. **Hook döngüsü:** Rust `qa-hook` + minimal Core ile Claude Code `Stop` → Sonar → `block`/`reason` → düzeltme → PASS zinciri.
3. **Copilot:** Aynı `qa-hook`'un VS Code agent hooks (`Stop`) ile çalıştığını, `block` kararının yeni bir tur başlattığını ve `session_id`'nin turlar arasında sabit kaldığını doğrula.
4. **LLM Gateway:** Şirket LLM'i önünde minimal proxy ile en az iki farklı istemcide (ör. Continue ve Cline) şunları doğrula:
   - final cevap tespiti,
   - feedback enjeksiyonu sonrası modelin istemci araçlarıyla düzeltme yapması,
   - sonraki isteklerde enjekte mesajların yeniden yerleştirilmesi,
   - streaming ve keep-alive davranışı.

   İstemci başına final sinyali profilini kaydet.
5. **Baseline:** Lazy baseline worktree'si ile aynı dosyanın base ve candidate sürümlerinin fingerprint karşılaştırması.

**Çıkış kriteri:** Adım 1 go kararı aldı ve en az Claude Code ile LLM Gateway (bir istemci) için baştan sona recursive döngü çalışıyor.

### Phase 1 — Sonar Core

- SonarProvider interface.
- MCP process/endpoint manager.
- IDE bridge provider.
- Health/capability discovery.
- Finding normalizer.
- Content hash ve analysis result modeli.
- SQLite schema.

**Çıkış kriteri:** Kullanıcı seçtiği provider ile dosya analiz edebiliyor; normalized issue listesi alınabiliyor.

### Phase 2 — Quality Session ve Git isolation

- Prompt/session modeli.
- Git worktree create/cleanup ve `SNAPSHOT_REVERT` (snapshot, revert, `candidate.patch`, conflict tespiti).
- Base commit ve candidate diff (rename tespiti dahil).
- File watcher ve content hashing.
- Baseline kaydı ve finding comparator.

**Çıkış kriteri:** Bir prompt oturumunun tüm değişiklikleri ayrıştırılabiliyor; ana workspace korunuyor.

### Phase 3 — Recursive Feedback Engine

- Coding Agent Adapter sözleşmesi.
- `qa-hook`: Claude Code ve VS Code Copilot hooks.
- OpenAI-compatible LLM Gateway ve istemci final sinyali profilleri.
- Managed Runtime (opsiyonel, gateway'den sonra).
- Same-session feedback.
- Max repair loops ve loop history.

**Çıkış kriteri:** Sonar issue bulunduğunda aynı agent düzeltme yapıyor ve yeni analiz otomatik çalışıyor.

### Phase 4 — Quality Gate ve promotion

- Strict capability check.
- PASS/BLOCK state machine.
- Candidate hash doğrulaması.
- Promote diff.
- Conflict detection.
- Failed candidate preservation.
- Audit history.

**Çıkış kriteri:** Sonar PASS yoksa ana workspace'e değişiklik aktarılamıyor.

### Phase 5 — VS Code ve IntelliJ ürünleştirme

- VS Code sidebar/settings/status UI.
- IntelliJ tool window/settings/status UI.
- Provider setup wizard.
- Agent setup wizard.
- Per-project policy.
- Installation/update/diagnostics.

**Çıkış kriteri:** İki IDE aynı Core ve aynı session/gate davranışını sunuyor.

---

## 18. Kabul testleri

| ID | Senaryo | Beklenen sonuç |
|---|---|---|
| AT-01 | Sonar MCP bağlantısı başarılı | MCP provider READY |
| AT-02 | Local Sonar IDE bridge mevcut | `analyze_file_list` ile dosya analizi başarılı |
| AT-03 | Sonar bağlantısı yok | Strict session BLOCKED; PASS verilmez |
| AT-04 | Prompt temiz kod üretir | Sonar issue yok; candidate promote edilir |
| AT-05 | Prompt bir Sonar issue üretir | Coding agent'a feedback gider |
| AT-06 | İlk düzeltme issue'yu giderir | Yeniden analiz PASS; candidate promote edilir |
| AT-07 | Düzeltme başka issue üretir | Yeni issue feedback'e eklenir; loop devam eder |
| AT-08 | Loop limiti 2 ve issue devam ediyor | En fazla iki repair yapılır; candidate promote edilmez |
| AT-09 | Önceden var olan, değişiklik dışı issue | `ZERO_NEW_ISSUES` altında blocker olmaz |
| AT-10 | `ZERO_ISSUES_IN_TOUCHED_FILES` seçili ve dosyada eski issue var | BLOCK |
| AT-11 | Coding agent session feedback alamıyor | Strict Mode hazır olmaz veya BLOCK eder |
| AT-12 | Candidate analizinden sonra dosya değişiyor | Önceki analiz geçersiz; yeniden analiz gerekir |
| AT-13 | Ana workspace prompt sırasında değiştirildi | Sadece candidate diff promote edilir; conflict varsa durur |
| AT-14 | Local IDE analyzer dil/rule kapsamı yetersiz | Assurance uyarısı; minimum seviye karşılanmıyorsa BLOCK |
| AT-15 | Core beklenmedik kapanır | Session INTERRUPTED; candidate promote edilmez |
| AT-16 | Hook çalışırken Core'a ulaşılamıyor | Agent durur; pending marker yazılır; Core açılınca session INTERRUPTED, promote yok |
| AT-17 | Copilot (`SNAPSHOT_REVERT`) ve loop limiti doluyor | Ana workspace başlangıç durumuna döner; `candidate.patch` saklanır |
| AT-18 | `SNAPSHOT_REVERT` sırasında kullanıcı aynı dosyayı elle düzenliyor | Session CONFLICTED; otomatik revert yapılmaz |
| AT-19 | Gateway üzerinden tool-call destekleyen bir istemci issue üretiyor | Final cevap bekletilir; feedback enjekte edilir; istemci düzeltme araçlarını yürütür; PASS sonrası final cevap iletilir |
| AT-20 | Gateway istemcisi sonraki istekte geçmişi enjekte mesaj olmadan gönderiyor | Gateway enjekte mesajları yeniden yerleştirir; model bağlamı tutarlı |
| AT-21 | Gateway'e tool-call desteklemeyen (sohbet) istemci bağlanıyor | Geçirgen çalışır; yalnızca promotion gate uygulanır; mod ASSISTED gösterilir |
| AT-22 | Analiz sırasında dosya IDE'de kaydedilmemiş (dirty) | Sonuç geçersiz; yeniden analiz |
| AT-23 | Analiz hook timeout'unu aşıyor | Hook "analiz sürüyor" ile block eder; loop sayacı artmaz |

---

## 19. MVP'den sonraki genişleme yolu

Sonar MVP başarıyla tamamlandıktan sonra QualityAgent'ın geniş kurumsal ajan kataloğu aynı altyapı üzerine eklenir.

Önerilen sıra:

1. ESLint / Checkstyle / PMD Analyzer Provider.
2. Build, Unit Test ve Coverage Execution Agents.
3. Fortify/SAST, SCA ve Secret Detection.
4. Architecture Conformance ve API Compatibility.
5. Database Migration ve SQL Performance.
6. DAST, Container ve IaC Security.
7. SBOM, License, Release ve Compliance.
8. Observability ve Reliability.

Bu ajanların her biri aynı event, finding, permission, policy ve gate sözleşmesini kullanır. Sonar'a özgü kod diğer ajanların içine kopyalanmaz.

---

## 20. Kritik ürün kararları

### Karar 1 — Sonar MCP ve local plugin ayrı core'lar değildir

İkisi tek Sonar Provider katmanının iki bağlantı şeklidir. Local IDE modu mümkün olduğunda resmi Sonar MCP–IDE bridge'i kullanır. Belgelenmemiş plugin API'lerine bağlanılmaz.

### Karar 2 — Sonar MCP var diye enforcement var sayılmaz

MCP, analiz araçlarına erişim sağlar; coding agent'ın bunları doğru zamanda çağıracağını veya başarısızlıkta durmayacağını garanti etmez. Enforcement, coding-agent lifecycle adapter ve candidate isolation ile sağlanır.

### Karar 3 — Strict Mode yetenek pazarlığı yapar

Bir coding agent aynı session'a feedback alamıyor veya tamamlanmayı bloklayamıyorsa UI'da Strict Mode aktif görünemez. Bu durumda Monitor/Assisted mode kullanılabilir.

### Karar 4 — Local Sonar sonucu full server result değildir

Yerel analizde desteklenmeyen rule family'ler olabilir. UI ve audit kayıtları gerçek assurance level'ı göstermelidir. Full server assurance isteyen kurum için ileride SonarScanner/server analysis provider eklenir.

### Karar 5 — Başarı kodun kendisiyle ilişkilendirilir

PASS, yalnızca analiz edilen candidate content hash için geçerlidir. Kodda tek bir değişiklik daha yapılırsa eski PASS geçersiz olur.

### Karar 6 — Taban güvence promotion seviyesindedir

Lifecycle hook'ları otomatik düzeltme döngüsünü sağlar, ama güvencenin kaynağı değildir. Bir agent hook'u desteklemese, hook çalışmasa veya Core'a ulaşılamasa bile doğrulanmamış kod kalıcı hale gelmez.

### Karar 7 — Yerel LLM desteği istemciye değil API'ye bağlanır

Şirketin OpenAI-compatible LLM'i hangi istemciden kullanılırsa kullanılsın, QualityAgent LLM Gateway üzerinden çalışır. Belirli bir istemcinin (Continue vb.) hook API'si olması gerekmez. İstemciye özel tek ayar, final sinyali profilidir.

---

## 21. Resmî teknik referanslar

Aşağıdaki dokümanlar teknik tasarım hazırlanırken kontrol edilmiştir (6 Aralık 2026):

1. SonarSource — Official SonarQube MCP Server: https://github.com/SonarSource/sonarqube-mcp-server
2. SonarSource — MCP Server integration with SonarQube for IDE (`SONARQUBE_IDE_PORT`): https://github.com/SonarSource/sonarqube-mcp-server
3. SonarSource — MCP tools (`analyze_file_list`, `toggle_automatic_analysis`, Quality Gate): https://github.com/SonarSource/sonarqube-mcp-server
4. SonarQube for VS Code — Connected Mode: https://docs.sonarsource.com/sonarqube-for-vs-code/connect-your-ide/connected-mode
5. SonarQube for IntelliJ — Rules, unsupported rules and Connected Mode: https://docs.sonarsource.com/sonarqube-for-intellij/using/rules
6. SonarQube MCP Server — Integrate with SonarQube for IDE: https://docs.sonarsource.com/sonarqube-mcp-server/setup/integrate-with-sonarqube-for-ide
7. VS Code — Agent hooks (Preview): https://code.visualstudio.com/docs/copilot/customization/hooks
8. GitHub Copilot CLI — Hooks reference: https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-hooks-reference
9. Claude Code — Hooks: https://code.claude.com/docs/en/hooks

---

## 22. Nihai öneri

QualityAgent'ın uzun vadeli vizyonu kurumsal yazılım kalitesinin tamamını kapsayan bir ajan platformu olarak korunmalıdır. Ancak MVP, yalnızca **Sonar Quality Enforcement** modülünü uçtan uca tamamlamalıdır.

İlk teslimatın başarı ölçütü kaç ajan eklediğimiz değil, şu senaryonun güvenilir biçimde çalışmasıdır:

> Kullanıcı prompt verir → coding agent candidate workspace'te kod üretir → QualityAgent değişiklikleri tespit eder → seçili Sonar provider kodu analiz eder → issue varsa aynı coding agent'a geri gönderir → kullanıcı loop limiti boyunca süreç tekrar eder → Sonar doğrulaması başarılıysa kod aktarılır; değilse candidate izole kalır.

Bu akış VS Code ve IntelliJ'de aynı Core ile çalıştığında QualityAgent'ın ilk gerçek ürün temeli tamamlanmış olur.

---

## 23. Açık riskler (v1.1)

| # | Risk | Etki | Doğrulama / Azaltma |
|---|---|---|---|
| R1 | `analyze_file_list` candidate worktree dosyalarını analiz edemiyor | `WORKTREE` stratejisi IDE bridge ile kullanılamaz | Phase 0 adım 1 (go/no-go); `SNAPSHOT_REVERT` veya ayrı pencere |
| R2 | VS Code agent hooks Preview; davranış sürümler arasında değişebilir | Copilot feedback döngüsü kırılabilir | Capability doğrulaması (`stop_hook_active` gözlemi); hook yoksa promotion gate + elle doğrulama |
| R3 | Gateway session heuristiği context compaction ile kopuyor | Repair loop yarıda kalır | Session INTERRUPTED; promotion gate korur; `X-QualityAgent-Session` header'ı destekleyen istemcileri tercih et |
| R4 | İstemciye özel final sinyalleri (`attempt_completion` vb.) | Gateway turu yanlış anda kesebilir veya hiç kesmeyebilir | İstemci başına final sinyali profili; Phase 0'da en az iki istemci |
| R5 | `SNAPSHOT_REVERT` sırasında kullanıcı düzenlemeleri | Yanlış revert, veri kaybı | Conflict tespiti, `candidate.patch` saklama, otomatik revert yerine CONFLICTED |
| R6 | IDE bridge buffer/disk tutarsızlığı | Yanlış PASS | Analiz öncesi/sonrası hash, dirty buffer kontrolü |
| R7 | Sonar analizinin hook timeout'unu aşması | Agent takılır | Async analiz + "analiz sürüyor" block'u; loop sayacını artırmaz |
| R8 | Java runtime / Docker bağımlılığı | Kurulum sürtünmesi | Kurulum sihirbazı kontrolü; Linux'ta host network |
| R9 | Yerel analiz kapsamının (IDE_LOCAL) server analizinden dar olması | Kurumun beklediği güvenceyi vermeyebilir | Assurance level'ın UI ve audit'te açıkça gösterilmesi; ileride SonarScanner provider |
