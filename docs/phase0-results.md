# Phase 0 sonuçları (MVP §17)

| Adım | Durum | Kanıt / not |
|---|---|---|
| 1a. Gerçek SonarQube MCP Server ↔ QualityAgent (MCP istemcisi, araç keşfi, normalizer, gate) | **Doğrulandı (2026-12-08)** | Resmi `sonarqube-mcp-server-1.34.0.5518.jar` (Java 21) ile. Ayrıntılar aşağıda. |
| 1b. Gerçek SonarQube for IDE, candidate worktree dosyalarını analiz ediyor mu? (go/no-go) | **Bekliyor: hedef ortam** | VS Code + SonarQube for IDE + geçerli `SONARQUBE_TOKEN` gerekli. Komut: `qa-spike worktree-matrix . <bulgulu-dosya>` ve `qa-spike buffer-test <dosya>`. |
| 2. Claude Code `Stop` → gate → `block`/`reason` → düzeltme → PASS | **Doğrulandı (2026-12-08)** | Ayrıntılar aşağıda. |
| 3. Copilot (VS Code agent hooks) | **Bekliyor: hedef ortam** | `qa-hook install copilot` → `.github/hooks/qualityagent.json`. `Stop` sonrası `stop_hook_active=true` gözlendiğinde Core adapter'ı otomatik olarak "doğrulandı" işaretler. |
| 4. LLM Gateway, iki gerçek istemci | **Kısmen** | Gateway gerçek daemon üzerinden doğrulandı. Sahte OpenAI-compatible upstream ile final tutma, enjeksiyon, yeniden ekleme, SSE keep-alive, limit/BLOCK/revert çalıştı. Continue ve Cline ile deneme hedef ortamda yapılmalı; istemci başına final sinyali profili buraya kaydedilmeli. |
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
