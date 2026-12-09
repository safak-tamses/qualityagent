# Phase 0 sonuçları (MVP §17)

| Adım | Durum | Kanıt / not |
|---|---|---|
| 1a. Gerçek SonarQube MCP Server ↔ QualityAgent (MCP istemcisi, araç keşfi, normalizer, gate) | **Doğrulandı (2026-12-08)** | Resmi `sonarqube-mcp-server-1.34.0.5518.jar` (Java 21) ile. Ayrıntılar aşağıda. |
| 1b. Gerçek SonarQube for IDE, candidate worktree dosyalarını analiz ediyor mu? (go/no-go) | **GO, koşullu (2026-12-08)** | VS Code 1.143 + SonarQube for IDE 6.5.0 + MCP Server 1.34. Koşullar ve bulunan üç fail-open açığının düzeltmeleri aşağıda (Adım 1b). `buffer-test` de yapıldı: köprü **buffer'ı** okuyor (Adım 1c). |
| 2. Claude Code `Stop` → gate → `block`/`reason` → düzeltme → PASS | **Doğrulandı (2026-12-08), gerçek Sonar ile de** | Pattern provider ile (Adım 2) ve tamamen gerçek araçlarla (Adım 1b sonu). |
| 3. Copilot (VS Code agent hooks) | **Doğrulandı (2026-12-08), gerçek Copilot + gerçek Sonar** | Ayrıntılar aşağıda (Adım 3). |
| 4. LLM Gateway, iki gerçek istemci | **Doğrulandı: Continue CLI 1.5.47 + Cline CLI 3.0.76 (2026-12-08); Continue VS Code 2.0.0 ve Cline VS Code 4.1.28 eklentileri uçtan uca FAIL → düzeltme → PASS (2026-12-09)** | Upstream senaryolu sahte LLM idi. Şirket LLM'iyle deneme şirket ortamında yapılacak. Ayrıntılar: Adım 4, 4b, 7, 8. |
| 6. Connected mode (SonarQube Server bağlı IDE) | **Doğrulandı (2026-12-09)** | Sunucuda kapatılan kural gate'te engellemedi, yalnızca sunucuda açık kural engelledi. Bu test buffer/disk yarışını ortaya çıkardı ve düzeltildi. Ayrıntılar: Adım 6. |
| 5b. IntelliJ + SonarQube for IDE | **Doğrulandı (2026-12-09)** | Ayrıntılar aşağıda (Adım 5). |
| 5. Lazy baseline fingerprint karşılaştırması | **Doğrulandı (otomatik test)** | `qa-findings` ve `qa-orchestrator` AT-09/AT-10 (önceden var olan bulgu engellemez; satır kayması "yeni" sayılmaz). |

## Adım 2: Gerçek Claude Code ile hook döngüsü

Ortam:
- Claude Code CLI, headless (`claude -p`)
- `qa-hook install claude-code`
- `qualityagent serve --provider pattern`. Sonar yerine deterministik pattern provider kullanıldı;
  `qa:no-eval` kuralı Sonar S1523 gibi `eval(` ve `Function(` çağrılarını yakalıyor.
- Oturum `WORKTREE` izolasyonunda, Strict modda açıldı.

| Senaryo | Sonuç |
|---|---|
| İstem `eval`'i zorunlu kılıyor | Hook iki turda bloklayıp bulguyu aynı oturuma iletti. Claude yalnızca girdi doğrulaması ekledi ve bulgu değişmedi. "İlerleme yok" kuralı oturumu `BLOCKED` yaptı. Ana repo değişmedi; candidate korundu. |
| İstem `eval`'e izin veriyor ama zorunlu kılmıyor | İlk taslak `Function(...)` kullandı. Hook bloklayıp `qa:no-eval` bulgusunu iletti. Claude aynı oturumda recursive-descent parser yazdı ve gate PASS verdi. Kod ana repoya aktarıldı, oturum `PROMOTED` oldu (repairs 1/5). |

Gözlem: Gate'i kandırmak mümkün olmadı. Demo kuralının ilk sürümü yalnızca `eval(` yakaladığı
için `Function(...)` kullanımı ilk denemede gözden kaçmıştı; kural genişletildi. Gerçek Sonar
kural seti bu durumu zaten kapsıyor.

## Adım 1a: Gerçek SonarQube MCP Server ile hat

Kurulum:
- Resmi jar: `binaries.sonarsource.com/Distribution/sonarqube-mcp-server/sonarqube-mcp-server-1.34.0.5518.jar`, Java 21 ile çalıştırıldı.
- SonarQube for IDE yerine `tools/qa-spike/fake-ide-bridge.py` kullanıldı. Bu sahte köprünün
  sözleşmesi, jar içindeki sonarlint-core `AnalyzeFileListRequestHandler` kayıtlarından çıkarıldı.

Bulgular (koda işlendi):
- Jar modunda `STORAGE_PATH` zorunlu. Ayarlanmamışsa provider bunu
  `~/.qualityagent/sonar-mcp-storage` olarak verir.
- SonarQube Cloud'da token organizasyon listesini okuyamıyorsa `SONARQUBE_ORG` gerekir.
  Değer `sonar.mcpServer.env` ile verilir.
- Sunucu açılışta `GET /sonarlint/api/status` ile köprüyü yoklar. Köprü yoksa
  `analyze_file_list` ve `toggle_automatic_analysis` araçları **listelenmez**. Bu durumda
  `qa-spike tools` NO-GO der; provider sağlıksız sayılır ve gate UNKNOWN verir.
- Köprü çağrısı: `POST /sonarlint/api/analysis/files {"fileAbsolutePaths":[...]}` →
  `{"findings":[{ruleKey,message,severity,filePath,textRange}]}`. MCP aracı bunu metin içinde
  `{"findings":[...],"findingsCount":N}` olarak döndürür. Normalizer testi:
  `providers/sonar-ide-bridge/tests/fixtures/analyze_file_list-1.34.0.json`.
- Köprü `findings` alanı olmadan cevap verirse sunucu `isError: true` döner. QualityAgent bunu
  "analiz tamamlanmadı" sayar; gate UNKNOWN verir (fail-closed).

Uçtan uca sonuç: `qualityagent serve --provider sonar` → Claude Code `Stop` hook'u.
- Candidate'daki `old.js` dosyasında baseline'da zaten var olan `eval` vardı. Lazy baseline,
  base sürümü ayrı bir dizinde analiz etti ve bu bulgu engellemedi.
- Yeni `new.js` dosyasındaki `eval` → `javascript:S1523`. Sonuç `decision: block` ve aynı
  oturuma feedback (1/5).
- Düzeltmeden sonra PASS alındı ve iki dosya ana repoya aktarıldı.
- Köprüye gönderilen yollar candidate worktree'nin mutlak yollarıydı. Gerçek IDE'nin bu
  yolları kabul edip etmediği 1b'de doğrulanacak.

## Adım 4: Resmi `openai` Python SDK (3.66) ile LLM Gateway

Kurulum:
- `tools/qa-spike/gateway-e2e/sdk_agent.py`: Continue/Cline'ın yaptığı gibi tool döngüsü yürüten
  minimal bir istemci. Resmi SDK'yı streaming ve non-streaming modda kullanır.
- `scripted_llm.py`: senaryolu OpenAI-compatible upstream.
- Provider: `pattern`.

| Senaryo | Sonuç |
|---|---|
| stream / non-stream / stream, art arda üç konuşma | Model önce `eval` yazdı ve final cevap verdi. Gateway final cevabı tuttu, feedback'i enjekte etti, model düzeltmeyi tool çağrısı olarak gönderdi, istemci uyguladı ve PASS alındı. Her çalıştırma ayrı oturumda `PROMOTED` oldu. SDK, keep-alive yorumlarını ve chunk'lanmış `tool_calls`'ı sorunsuz işledi. |
| Model düzeltmiyor | Bulgu turlar arasında değişmedi, "ilerleme yok" kuralıyla oturum `BLOCKED` oldu. AI'ın yazdığı `calc.js` geri alındı ve `candidate.patch` olarak saklandı. Kullanıcının oturumdan önce oluşturduğu `notes.txt` korundu. |

Bu deneyde bulunup düzeltilen hata:
- Konuşma kimliği sistem mesajı ile ilk kullanıcı mesajının hash'inden üretiliyor. Aynı başlangıca
  sahip ikinci bir konuşma, önceki (bitmiş) konuşmayla eşleşti. Bu yüzden oturum dosya yazıldıktan
  **sonra** açıldı, snapshot AI değişikliğini "kullanıcının değişikliği" saydı ve revert hiçbir
  şeyi geri almadı.
- Düzeltme: istemci geçmişi `user` ile bitiyorsa (yeni istem) gateway araçlar çalışmadan önce
  `PromptSubmitted` gönderir. Geriye sarılmış geçmişte eski enjeksiyonlar atılır.
- Regresyon testi: `new_prompt_with_same_prefix_reopens_session_and_drops_stale_injections`.

## Adım 1b: Gerçek SonarQube for IDE (VS Code), 2026-12-08

Ortam:
- macOS, VS Code 1.143, SonarQube for IDE 6.5.0 (standalone, connected mode yok), SonarQube MCP
  Server 1.34 (jar, Java 21).
- Üç VS Code penceresi açıktı (port 64120–64122).
- MCP sunucusu için `SONARQUBE_ORG` ve geçici bir token verildi. IDE köprüsü için geçerli bir token
  gerekmiyor.

`qa-spike worktree-matrix . tools/qa-spike/fake-ide-bridge.py` (port 64121):

| Konum | Sonuç |
|---|---|
| (a) ana workspace | 3 bulgu (python:S3776, S1186, S5332) |
| (b) workspace içindeki candidate worktree (`.qualityagent/...`, `info/exclude`) | **3 bulgu: GO** |
| (c) workspace dışı worktree | köprü 500 ("No files belong to any configured scope"). MCP `isError`, gate UNKNOWN (fail-closed). |

Gerçek ortamda bulunan ve düzeltilen sorunlar:

1. **`.gitignore`'lu dosyalar sessizce "0 bulgu" döner (fail-open).**
   - Köprü bu dosyaları indekslemez (`inputFiles: []`), ama başarılı ve boş bir sonuç döner.
   - Bu repoda `.gitignore` içinde `.qualityagent/` vardı; bu yüzden candidate hiç analiz
     edilmeden temiz görünüyordu.
   - `.git/info/exclude` köprü tarafından dikkate **alınmıyor**. QualityAgent kendi klasörünü bu
     yolla gizlediği için tasarım geçerli.
   - Düzeltme: provider analizden önce `.gitignore` kurallarını kontrol eder (`ide_ignored`). Yok
     sayılan dosya analiz edilmemiş sayılır ve gate UNKNOWN verir.
   - Kullanıcıya not: `.qualityagent/` dizinini `.gitignore`'a **eklemeyin**.
2. **Yeni JS/TS/Java dosyaları editörde açılana kadar tanınmaz.**
   - SonarQube for IDE (VS Code) diskte yeni oluşan dosyaları yalnızca `**/*.py` ve
     yaml/txt/toml/tpl için izler.
   - Candidate worktree'deki tüm dosyalar ve agent'ın yazdığı yeni dosyalar bu yüzden
     "No files were found to be indexed" hatası alır. Var olan `.ts` dosyası ana workspace'te
     analiz edilirken candidate'taki aynı dosya edilmedi.
   - Düzeltme:
     - Provider tanımadığı dosyayı `/v1/ide/open-requests` listesine ekler ve tekrar dener
       (8 × 2 sn).
     - QualityAgent VS Code eklentisi bu listeyi saniyede bir okur. Kendi workspace'indeki
       dosyaları arka planda açar (`openTextDocument`; editör sekmesi açılmaz).
     - Ayar: `qualityagent.announceFilesToSonar`.
3. **Çoklu dosya isteğinde tanınmayan dosya sessizce atlanır (fail-open).**
   - Bilinen ve bilinmeyen birer dosya istendiğinde yalnızca bilinenin bulguları döndü ve hata
     verilmedi.
   - Düzeltme: provider her dosyayı ayrı istekle analiz eder. Tanınmayan dosya hata döner; tüm
     denemelerden sonra hâlâ tanınmıyorsa analiz edilmemiş sayılır.
4. **Port keşfi:**
   - Gerçek köprünün `/sonarlint/api/status` cevabındaki `description` alanı **boş** geliyor.
     Birden fazla pencere açıkken workspace adıyla eşleştirme yapılamıyordu.
   - Düzeltme: belirsizlikte her porta tek dosyalık bir istek gönderilir; dosyayı kendi
     workspace'inde tanıyan pencere seçilir ve sonuç önbelleğe alınır. Pencere bulunamazsa önce
     IDE eklentisinden dosyayı açması istenir.
   - Birden fazla pencere artık provider'ı "sağlıksız" yapmaz.

Tamamen gerçek araçlarla uçtan uca (düzeltmelerden sonra):
- Akış: gerçek Claude Code (`claude -p`, hook'lar `--settings` ile), `qualityagent serve
  --provider sonar`, gerçek MCP Server ve gerçek SonarQube for IDE. Üç pencere açıktı; port
  otomatik seçildi.
- Görev: Claude `tools/qa-spike/e2e-sample/calc.js` dosyasını `eval` ile yazdı.
- Gate FAIL, 2 engelleyici bulgu: `javascript:S1523` (satır 10) ve `javascript:S7786`
  (satır 12). `decision: block` ile aynı oturuma feedback gönderildi (1/5).
- Claude parser'a geçti; gate PASS verdi ve dosya ana repoya aktarıldı (`PROMOTED`).
- Düzeltmelerden önceki deneme gate UNKNOWN verdi (dosya tanınmadı). Fail-closed çalıştı; ana
  repo değişmedi.

Şirket ortamında yapılacaklar:
- Connected mode: Adım 6'da yerel SonarQube Server ile doğrulandı; şirket sunucusuyla tekrarlanacak.
- IntelliJ: Adım 5'te doğrulandı.

## Adım 3: Gerçek GitHub Copilot (VS Code agent mode), 2026-12-08

Ortam:
- VS Code 1.143, GitHub Copilot Chat 0.71 (free plan), SonarQube for IDE 6.5.0.
- `qa-hook install copilot` ile `.github/hooks/qualityagent.json` kuruldu; komut mutlak yolla
  verildi.
- Ajan `code chat -m agent "…eval…"` ile başlatıldı. Daemon `--provider sonar` ile çalışıyordu.

Gözlenen hook akışı (VS Code payload'ları, snake_case, Claude Code ile uyumlu):

```text
UserPromptSubmit → SessionStart → PreToolUse(Edit) → PostToolUse(Edit) → Stop(stop_hook_active=false)
  → gate FAIL: javascript:S1523 (calc.js:2) → {"decision":"block","reason":…}
UserPromptSubmit (VS Code, reason'ı aynı oturumda yeni istem olarak iletiyor) → PreToolUse(Edit) → PostToolUse(Edit)
  → Stop(stop_hook_active=true) → gate PASS → PROMOTED (Assisted, snapshot-revert)
```

Sonuç: Copilot aynı sohbette `eval`'i bir recursive-descent parser ile değiştirdi. Payload
alanları: `hook_event_name`, `session_id`, `cwd`, `tool_name`, `tool_input`, `tool_result`,
`stop_hook_active`, `stop_reason`, `transcript_path`.

## Adım 4b: Gerçek Continue CLI ve Cline CLI ile LLM Gateway, 2026-12-08

Kurulum:
- `tools/qa-spike/gateway-e2e/scripted_client_llm.py`: senaryolu OpenAI-compatible upstream.
  İstemcinin yazma aracını adına göre seçer. `stubborn` argümanıyla hiç düzeltmez.
- İstemciler gateway'e `baseURL = http://127.0.0.1:18787/v1` ile bağlandı. Provider: `pattern`.

| İstemci | Araçlar | Final sinyali | PASS yolu | Düzeltmeyen model |
|---|---|---|---|---|
| Continue CLI 1.5.47 (`cn -p --auto --config`) | `Read, Write, Edit, Bash, …` | tool çağrısız cevap (`auto` → no-tool-calls) | eval → feedback (user mesajı) → `Write` ile düzeltme → PASS → PROMOTED | no-progress → BLOCKED, revert; kullanıcının `notes.txt`'si korundu |
| Cline CLI 3.0.76 (`cline "…" --config --data-dir`) | `read_files, run_commands, editor, submit_and_exit` | **`submit_and_exit`** | eval → `submit_and_exit` tutuldu → feedback bu çağrının **tool sonucu** olarak → `editor` ile düzeltme → PASS → PROMOTED | no-progress → BLOCKED, revert; `notes.txt` korundu |

Bu deneylerde bulunup düzeltilen hatalar:
- **Cline CLI tamamlanma aracı:** Cline CLI 3.x işi `attempt_completion` ile değil
  `submit_and_exit` ile bitiriyor. Gateway her ara metin cevabını final sayıp gate çalıştırıyordu.
  Artık iki araç da tamamlanma sinyali sayılıyor (`COMPLETION_TOOLS`); test:
  `cline_cli_submit_and_exit_is_the_final_signal`.
- **Kod değiştirmeyen tur:** Zorunlu provider tanımlıyken, dosya değişmeyen bir tur "provider
  yok" diye UNKNOWN veriyor ve geri alma mesajı gösteriyordu. Artık PASS + "no changes";
  test: `no_changes_with_required_provider_passes`.

## Adım 1c: Buffer mı disk mi? (`qa-spike buffer-test`), 2026-12-08

Yöntem: Editörde değişiklik yapmak için geçici bir test eklentisi kullanıldı (repoda değil).
Eklenti bir komut dosyasını izleyip `buf.js`'i açar ve **kaydetmeden** sonuna
`const injected = eval(process.argv[2]);` ekler.

| Durum | Disk | Buffer | Köprü sonucu |
|---|---|---|---|
| Pozitif kontrol: satır diske yazıldı | eval var | (eşit) | `javascript:S1523` |
| Temiz | temiz | temiz | 0 bulgu |
| **Kaydedilmemiş değişiklik** | **temiz** | eval var | **`javascript:S1523` (buf.js:5) + S2814** |

Sonuç: SonarQube for IDE **açık editör buffer'ını** analiz ediyor, diski değil.

Bunun sonuçları:
- Provider `reads_disk_content: False` bildirir. Kaydedilmemiş buffer engeli (AT-22) zorunludur
  ve açık kalır.
- Disk değişmiş ama açık belge henüz yeniden yüklenmemişse buffer eski kalır. VS Code eklentisi
  bu tür belgeleri de "kirli" raporlar (`stale`), gate UNKNOWN verir ve tekrar dener.
- Yarış: Agent'ın yazdığı dosya editörde açıksa, VS Code'un yeniden yüklemesi ile analiz arasında
  bir pencere kalıyordu. Adım 6'da gerçekten görüldü ve buffer ↔ disk el sıkışmasıyla kapatıldı.

Not: `eval("1+1")` gibi sabit argümanlı çağrıyı S1523 raporlamıyor. Testlerde değişken argüman
kullanılmalı.

## Adım 5: IntelliJ IDEA + SonarQube for IDE, 2026-12-09

Ortam:
- IntelliJ IDEA 2025.3.2 (build 253), kullanıcı profilinden izole config/system/plugins
  dizinleriyle çalıştırıldı.
- SonarQube for IDE eklentisi (`installPlugins org.sonarlint.idea`) ve
  `intellij-qualityagent-0.1.0.zip` kuruldu.
- Köprü 64124 portunda açıldı (`ideName: "IntelliJ IDEA"`, `description` boş).

| Deney | Sonuç |
|---|---|
| Ana projede commit'li dosya (`src/old.js`) | `javascript:S1523` |
| `qa-spike worktree-matrix` (daemon yok, açılacak dosyalar listesi devrede değil) | (a) 1 bulgu; (b) workspace içi worktree **tanınmıyor**; (c) workspace dışı tanınmıyor. Hepsi fail-closed. |
| Ürün yolu: daemon + QualityAgent IntelliJ eklentisi | Candidate'taki yeni `src/new.js` için provider `open-requests`'e yazdı. Eklenti dosyayı VFS'e yükledi; analiz yaklaşık 5 sn içinde S1523 ile **engelledi**. |
| Düzeltme turu | İlk "düzeltme" (`(c) => Number(c)`) gerçek Sonar'da yeni bulgu verdi (`javascript:S7770`) ve yine engellendi. İkinci düzeltme PASS aldı → PROMOTED. |

Sonuç: IntelliJ'de de candidate worktree dosyaları ancak QualityAgent eklentisi dosyaları IDE'ye
tanıttığında analiz ediliyor. Bu mekanizma IntelliJ için de zorunlu ve çalışıyor.

## Adım 6: Bağlı mod (connected mode), 2026-12-09

Ortam: Yerel SonarQube Community Build 26.12, VS Code 1.143 + SonarQube for IDE 6.5.0, SonarQube MCP
Server 1.34 (jar, Java 21), `qualityagent serve --provider sonar`, LLM Gateway + senaryolu sahte LLM +
`sdk_agent.py` (openai SDK ile minimal agent döngüsü).

Sunucu hazırlığı: "Sonar way core" kopyalanıp `QA connected` profili oluşturuldu. Bu profilde
`javascript:S1523` (eval) **kapalı**, `javascript:S1442` (alert, hiçbir varsayılan profilde yok)
**açık**. Profil `qa-connected` projesine atandı.

Bağlantının kurulması (arayüzsüz):
- Bağlantı formu webview olduğu için token formdan girilemedi (ilk deneme). Bunun yerine
  SonarQube for IDE'nin **otomatik bağlantı kurulumu** kullanıldı: IDE'nin yerel sunucusuna
  "Open in IDE" isteği (`GET /sonarlint/api/issues/show?server=…&project=…&issue=…&tokenName=…&tokenValue=…`,
  `Origin: http://localhost:9000`) gönderildi.
- IDE yerel (native) bir onay penceresi gösterdi ("Do you trust this SonarQube Server instance?").
  "Connect to this SonarQube Server instance" düğmesine tıklandı. Bağlantı kaydedildi; token
  IDE'nin SecretStorage'ına yazıldı.
- Workspace `.vscode/settings.json` içinde `sonarlint.connectedMode.project` ile projeye bağlandı.

Köprü sonuçları (aynı dosya: `alert(s)` ve `eval(s)` içeriyor):

| Mod | Bulgular |
|---|---|
| Standalone (bağlantı öncesi) | `javascript:S1523` (eval) |
| Connected (`QA connected` profili) | `javascript:S1442` (alert). S1523 yok |

Uçtan uca gate (`minimumAssurance: IDE_CONNECTED`, Assisted, snapshot-revert):
1. Agent `alert` + `eval` içeren `calc.js` yazdı → gate **FAIL**, yalnızca `javascript:S1442`.
2. Feedback aynı konuşmaya eklendi; agent `alert`'i `console.log` ile değiştirdi, `eval` kaldı →
   gate **PASS** ("Connected IDE checks"). Sunucuda kapalı kural gate'i engellemedi.

**Bu testte bulunan hata: IDE buffer'ı ile disk arasındaki yarış.**
- İlk çalıştırmada 2. adımda gate yine FAIL verdi. Bulgu (`S1442`, satır 2) artık `alert` içermeyen
  snapshot'a aitti. Analiz, yazmadan ~130 ms sonra yapılmıştı. VS Code arka planda açık belgeyi
  henüz diskten yeniden yüklememişti ve köprü eski buffer'ı analiz etti. Üçüncü deneme PASS verdi.
- Bu durumda hata yanlış FAIL olarak görüldü. Tersi yanlış PASS olurdu (fail-open): buffer temiz,
  disk kötü. Eklentinin mevcut "stale" bildirimi bu durumu yakalamıyordu, çünkü yalnızca belge
  değiştikten sonra (yani yeniden yüklemeden sonra) tetikleniyordu.
- Düzeltme: buffer ↔ disk el sıkışması (`providers/sonar-ide-bridge/src/buffer_sync.rs`,
  `/v1/ide/sync`, `/v1/ide/sync-acks`; VS Code ve IntelliJ eklentileri). Provider her dosyadan önce
  disk sha256'sını yayınlar. Dosyanın sahibi olan eklenti, açık belge diskle aynı olduğunda onay
  verir. Onay gelmezse dosya analiz edilmemiş sayılır (UNKNOWN). Eklentisi olmayan kurulumlarda
  davranış değişmez.
- Düzeltmeden sonra VS Code'da üç çalıştırma: her biri FAIL → tek düzeltme → PASS. El sıkışması
  100–300 ms sürdü (`IDE buffer sync … outcome=InSync`).
- IntelliJ IDEA 2025.3.2 (izole profil, SonarQube for IDE + yeni QualityAgent eklentisi, Claude Code
  hook akışı, worktree candidate): `eval` → FAIL (`javascript:S1523`); `(c) => Number(c)` → FAIL
  (`javascript:S7770`, içeriğe uygun, eski buffer'dan değil); `Number` → PASS → PROMOTED. Üç
  analizin her birinde el sıkışması `InSync` (200–300 ms).

Not: Provider komutu (`sonar.mcpServer`) yalnızca kullanıcı düzeyindeki
`~/.qualityagent/config.yaml` dosyasından okunur. Repo config'i daemon'un hangi komutu
çalıştıracağını belirleyemez. Repo config'indeki `minimumAssurance` ise oturum politikasına
uygulanır.

Şirket makinesinde: aynı adımlar şirketin SonarQube Server/Cloud'u ile yapılır. Bağlantı normal
yoldan (formdan token ya da "Generate token") kurulabilir.

## Adım 7: Continue VS Code eklentisi (2.0.0) ve gateway, 2026-12-09

Kurulum: Continue `config.yaml` içinde `provider: openai`, `apiBase: http://127.0.0.1:18787/v1`.
Upstream olarak senaryolu sahte LLM (`scripted_client_llm.py`, `QA_FILE=parse.js`) kullanıldı;
şirket LLM'i yerine geçiyor.

| Adım | Sonuç |
|---|---|
| Agent modu isteği | Gateway'den geçti. Continue'nun araç listesi: `create_new_file`, `single_find_and_replace`, `edit_existing_file`, ... |
| `create_new_file` (eval içeren dosya) | Kullanıcı onayından sonra dosya yazıldı |
| Final cevap | Gateway cevabı tuttu, gate **FAIL** verdi (eval). Feedback aynı konuşmaya eklendi, upstream yeniden çağrıldı |
| Düzeltme (`single_find_and_replace`) | Onaydan sonra Continue dosyada bir diff açıyor; diff kabul edilince (`continue.acceptDiff`) düzeltme uygulandı |
| İkinci final | Gate **PASS** (blocking=0) |

Gözlemler:
- Continue, yolunda `private/` geçen dosyaları "security concern" diyerek reddediyor. macOS'ta
  `/private/tmp` altındaki repolar bu yüzden çalışmaz.
- Continue'nun yazma araçları varsayılan olarak kullanıcı onayı ister (`allowedWithPermission`).
- Aynı makinedeki başka bir kaydetme-anı düzeltici eklenti (ör. AIGW Sonar Guard) dosyayı
  kendisi değiştirebilir. Testte devre dışı bırakılmalı.
- `single_find_and_replace` iki onay ister: önce araç çağrısı (⌘⏎), sonra editördeki diff
  ("Accept all", ⌘⇧⏎). Diff kabul edilmeden araç `calling` durumunda kalır ve sohbet ilerlemez.
  2026-12-09 ilk denemede bu ikinci onay verilmediği için PASS görülmemişti; ikinci denemede
  (onaylar küçük bir test eklentisi ve klavye kısayoluyla verildi) gate PASS verdi.
- Continue yeni istekte, açık kalan eski sohbetin geçmişini de gönderir. Test için önce
  `Continue: New Session` çalıştırın.
- **Şirket makinesinde yapılacak:** Aynı akışı şirket LLM'iyle çalıştırın.

## Adım 8: Cline VS Code eklentisi (4.1.28) ve gateway, 2026-12-09

Kurulum: Cline ayarları `~/.cline/data/globalState.json` içinde: `actModeApiProvider: openai`,
`openAiBaseUrl: http://127.0.0.1:18787/v1`, model `qa-scripted`, `mode: act`,
`yoloModeToggled: true` (araç onaylarını otomatik verir). API anahtarı `~/.cline/data/secrets.json`
(`openAiApiKey`). Upstream senaryolu sahte LLM (`scripted_client_llm.py`, `QA_FILE=calc.js`).
Görev, Cline'ın dışa açtığı eklenti API'si (`startNewTask`) üzerinden küçük bir test eklentisiyle
başlatıldı; sohbet webview'ine dokunulmadı.

| Adım | Sonuç |
|---|---|
| Görev isteği | Gateway'den geçti. Cline 4.1'in araç listesi: `read_files`, `search_codebase`, `fetch_web_content`, `editor`, `ask_question`, `run_commands` (Cline CLI 3.x ile aynı `editor` aracı; `attempt_completion` yok) |
| `editor` (eval içeren `calc.js`) | Dosya oluşturuldu |
| Final cevap (düz metin) | Gateway cevabı tuttu, gate **FAIL** (blocking=1). Feedback kullanıcı mesajı olarak eklendi, upstream yeniden çağrıldı |
| Düzeltme (`editor`, `old_text`/`new_text`) | Cline uyguladı: `eval(s)` → `Number(s)` |
| İkinci final | Gate **PASS** (blocking=0) |

Gözlemler:
- Cline'ın `editor` aracı, var olan bir dosyaya `old_text` olmadan yazmayı reddediyor. Test
  reposunda önceki denemeden kalan dosya varsa akış ilk adımda takılır; temiz repo kullanın.
- `yoloModeToggled: true` olmadan her yazma için onay ister. Şirket testinde onay elle verilebilir.
- Test sonrası Cline ayarları yedekten geri yüklendi, `secrets.json` ve test eklentisi kaldırıldı.
- **Şirket makinesinde yapılacak:** Aynı kurulumu şirket LLM'iyle (gerçek model adı ve anahtar)
  çalıştırın.
