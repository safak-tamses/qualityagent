# Phase 0 sonuçları (MVP §17)

| Adım | Durum | Kanıt / not |
|---|---|---|
| 1. Sonar IDE bridge + candidate worktree (go/no-go) | **Bekliyor: hedef ortam** | VS Code + SonarQube for IDE + `SONARQUBE_TOKEN` gerekli. Araç hazır: `qa-spike ports / tools / worktree-matrix / buffer-test / auto-analysis`. Sonuç, `spike-out/*.raw.json` dosyalarına ve bu tabloya işlenir. |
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
