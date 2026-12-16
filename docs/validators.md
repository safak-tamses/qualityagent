# Doğrulayıcılar ve provider SDK'sı

QualityAgent'ın gate kararı bir dizi **doğrulayıcının** (provider) kanıtına dayanır. Hepsi aynı
sözleşmeyi uygular: değişen dosyaları alır, normalize bulgular ve analiz kapsamı döner. Gate,
zorunlu doğrulayıcılardan biri çalışmazsa ya da bir dosyayı analiz etmezse `UNKNOWN` verir
(fail-closed).

| Kimlik | Tür | Kaynak | Ne yakalar |
|---|---|---|---|
| `sonarqube-ide` | Statik analiz | SonarQube for IDE (resmi MCP Server) | Sonar kural seti: hatalar, güvenlik açıkları, kod kokuları |
| `secrets` | Secret taraması | Yerleşik | Bilinen token biçimleri, özel anahtarlar, sabit kimlik bilgileri |
| `sast` | SAST | OpenGrep / Semgrep + QualityAgent kural paketi | SQL/komut/kod enjeksiyonu, zayıf hash, TLS, deserialization |
| `sca` | Bağımlılık açıkları | [OSV-Scanner](https://github.com/google/osv-scanner) | Değişen lockfile'lardaki bilinen açıklar (GHSA, CVE, RUSTSEC…) |
| *depo tanımlı* | Build, test, harici | `.qualityagent/config.yaml` → `validators` | Derleme ve test hataları, kurum içi araçların bulguları |

## 1. Depo doğrulayıcıları

```yaml
qualityagent:
  validators:
    - id: build
      command: [npm, run, build]       # kabuk yok: program + argümanlar
      whenChanged: [ts, tsx]           # yalnızca bu uzantılar değiştiğinde (boş = her zaman)
    - id: unit-tests
      command: [npm, test, --, --run]
      category: test
      severity: blocker
    - id: acme-lint
      protocol: qualityagent-v1        # harici doğrulayıcı sözleşmesi (bölüm 2)
      command: [./tools/acme-lint, --qualityagent]
      env: { ACME_PROFILE: strict }
```

| Alan | Varsayılan | Açıklama |
|---|---|---|
| `id` | — | Provider kimliği; `requiredProviders` içinde kullanılır. Yerleşik kimlikler (`secrets`, `sast`, `sonarqube-ide`) ezilemez |
| `command` | — | Program ve argümanları. Göreli yollar (`./tools/x`) analiz edilen köke göre çözülür |
| `protocol` | `exit-code` | `exit-code` ya da `qualityagent-v1` |
| `severity` | `blocker` | `exit-code` bulgusunun önem derecesi |
| `category` | `bug` | `exit-code` bulgusunun kategorisi |
| `whenChanged` | `[]` | Uzantı listesi; eşleşen değişiklik yoksa doğrulayıcı "kapsam dışı" bildirir |
| `env` | `{}` | Ek ortam değişkenleri |
| `name` | `id` | Görünen ad |

- Komut, analiz edilen kökte çalışır: Strict modda candidate worktree, CI'da checkout.
  Süre sınırını orchestrator uygular ve zaman aşımında süreç öldürülür.
- Doğrulayıcılar ana deponun konfigürasyonundan okunur, candidate'tan okunmaz. Agent kendi
  çalışma alanında konfigürasyonu değiştirerek bir doğrulayıcıyı kapatamaz.
- Policy zorunlu doğrulayıcı belirtmiyorsa depo doğrulayıcıları da zorunludur.
- `qualityagent doctor`, her doğrulayıcının komutunun bulunup bulunmadığını kontrol eder.

### `exit-code`: build ve test

Sıfır dışı çıkış, proje kapsamlı (`path: "."`) tek bir engelleyen bulgu üretir. Kuralı
`<id>:failed`, mesajı ise komut çıktısının son 30 satırıdır. Agent bu mesajla düzeltme turuna
girer.

Proje kapsamlı bulgular baseline'a göre değil, **"değişiklik sonrası geçmeli"** kuralıyla
değerlendirilir: build ya da test kırıksa değişiklik aktarılmaz. Taban dal zaten kırıksa,
`rule: build:failed` için süreli bir waiver eklenebilir ([configuration.md](configuration.md#4-bulgu-istisnaları-waiver)).

### Regresyon seçimi: `{affectedTests}` ve `{changedFiles}`

Komut argümanlarında iki yer tutucu kullanılabilir (argümanın tamamı olmalı):

| Yer tutucu | Değer |
|---|---|
| `{changedFiles}` | Değişikliğin dokunduğu dosyalar |
| `{affectedTests}` | Değişen ya da değişikliğe doğrudan veya dolaylı bağımlı test dosyaları |

```yaml
validators:
  - id: test
    command: ["npx", "vitest", "run", "{affectedTests}"]
    timeoutSeconds: 300
  - id: lint
    command: ["npx", "eslint", "{changedFiles}"]
```

`{affectedTests}` depo içi import grafiğinden hesaplanır (`qa-impact`): JS/TS göreli import'ları
(uzantı ve `index` dosyaları), Python modülleri (göreli, mutlak, `src/` kökü), Java/Kotlin sınıfları ve
`go.mod` modül yolundaki Go paketleri. Etkilenen test yoksa yer tutucu kaldırılır ve araç bütün
testleri çalıştırır. Grafik paket dışı ve dinamik import'ları görmez; seçim bir hızlandırmadır, CI'da
tam test seti yine çalışmalıdır.

`qualityagent impact [--base origin/main] [--tests-only] [--json]` aynı hesabı gösterir: değişen
dosyalar, mesafeleriyle etkilenen dosyalar ve seçilen testler.

**Depolar arası etki.** Kütüphane deposundaki değişikliğin, paketi kullanan diğer depolardaki etkisi:

```bash
qualityagent impact --base origin/main --consumer ../checkout-web --consumer ../billing-api
```

Paket kimliği manifestlerden okunur (`package.json` `name`, `pyproject.toml` proje adı, `go.mod`
`module`, `Cargo.toml` paket adı). Değişen dosyalar modül yollarına çevrilir (`src/card.ts` →
`@acme/pay/card`, `acme_pay/card.py` → `acme_pay.card`, `card/card.go` → `<module>/card`,
`src/card.rs` → `acme_pay::card`). Tüketici depolarda değişen modülü import eden dosyalar
**direct**, yalnızca paketin başka bir modülünü import edenler **package** olarak listelenir.
Eşleme import yollarına dayanır; yeniden dışa aktarma ve dinamik import görülmez. Sonuç tavsiye
niteliğindedir ve gate kararına girmez; tüketici depoların testlerini hangi sırayla çalıştıracağınızı
seçmek için kullanın.

## 2. Harici doğrulayıcı sözleşmesi (`qualityagent-v1`)

İmzalı, sandbox'ta çalışan ve registry'den kurulan dağıtılabilir doğrulayıcılar için bkz.
[plugins.md](plugins.md) (`validators[].plugin`).

Herhangi bir dilde yazılmış bir araç, stdin'den bir JSON istek okuyup stdout'a bir JSON yanıt
yazarak QualityAgent'a doğrulayıcı olarak bağlanır. Şemalar:
[`schemas/providers/validator-request.schema.json`](../schemas/providers/validator-request.schema.json),
[`schemas/providers/validator-response.schema.json`](../schemas/providers/validator-response.schema.json).

```json
// stdin
{ "protocol": "qualityagent-provider/v1", "root": "/abs/path", "files": ["src/a.py"], "snapshotId": "sha256:…" }
```

```json
// stdout
{
  "toolVersion": "1.4.0",
  "completed": true,
  "analyzedFiles": ["src/a.py"],
  "skippedFiles": [{ "path": "assets/logo.png", "reason": "binary", "notApplicable": true }],
  "findings": [
    { "ruleId": "acme:no-print", "message": "Use the logger instead of print()", "path": "src/a.py",
      "line": 12, "severity": "major", "category": "code-quality", "remediation": "Replace with log.info()" }
  ]
}
```

| Kural | Davranış |
|---|---|
| Çıkış kodu sıfır değil, ya da stdout geçerli JSON değil | Provider hatası: gate `UNKNOWN` |
| `completed: false` | Analiz eksik: gate `UNKNOWN` |
| `analyzedFiles` verilmedi | İstekteki bütün dosyalar analiz edilmiş sayılır |
| `analyzedFiles` istek dışı dosya içeriyor | Yok sayılır: araç kapsamı genişletemez |
| `skippedFiles[].notApplicable: true` | Dosya bu aracın kapsamı dışında: eksik kanıt sayılmaz |
| `skippedFiles[].notApplicable: false` | Dosya analiz edilemedi: gate `UNKNOWN` |
| `path: "."` | Proje kapsamlı bulgu ("değişiklik sonrası geçmeli") |

Bulgular diğer doğrulayıcılarınkiyle aynı hattan geçer: baseline karşılaştırması (yalnızca yeni
sorunlar), aynı satırdaki bulguların birleştirilmesi, waiver'lar ve agent'a giden düzeltme görevi.

En küçük örnek (Python):

```python
import json, sys
req = json.load(sys.stdin)
findings = []
for f in req["files"]:
    for i, line in enumerate(open(f"{req['root']}/{f}", errors="ignore"), 1):
        if "print(" in line:
            findings.append({"ruleId": "acme:no-print", "message": "print() found", "path": f, "line": i})
print(json.dumps({"findings": findings}))
```

### `sarif`: Fortify, CodeQL, Checkmarx, DAST (ZAP)…

SARIF 2.1.0 üreten her araç doğrulayıcı olarak kullanılabilir. Komut raporu stdout'a ya da `report`
dosyasına yazar; yalnızca değişen dosyalardaki sonuçlar alınır ve bulgular baseline'a göre
değerlendirilir (tabanda zaten olan bulgu engellemez).

```yaml
validators:
  # Fortify SCA (FPR yerine SARIF çıktısı)
  - id: fortify
    protocol: sarif
    command: ["sh", "-c", "sourceanalyzer -b qa -clean && sourceanalyzer -b qa . && sourceanalyzer -b qa -scan -format sarif -f fortify.sarif"]
    report: fortify.sarif
  # DAST: OWASP ZAP baseline taraması (uygulama önce ayağa kaldırılır)
  - id: zap
    protocol: sarif
    command: ["sh", "-c", "./scripts/start-test-server.sh && zap-baseline.py -t http://localhost:8080 -J zap.json; zap-to-sarif zap.json > zap.sarif"]
    report: zap.sarif
```

- Önem derecesi `security-severity` özelliğinden (≥9 blocker, ≥7 critical, ≥4 major), yoksa
  `level`'dan (error → major, warning → minor, note → info) alınır.
- Bastırılmış (`suppressions`) ya da `baselineState: absent` sonuçlar alınmaz.
- `report` verilmişse komuttan önce silinir; komut raporu yazmazsa sonuç UNKNOWN'dur.
- DAST sonuçları bir URL'ye değil kaynak dosyaya bağlanabildiği ölçüde değişiklikle ilişkilendirilir;
  dosyaya bağlanamayan DAST bulguları için aracın sonucunu `exit-code` doğrulayıcısıyla zorlayın.

### `mcp`: harici MCP aracı

Bir MCP sunucusunun aracı da doğrulayıcı olarak kullanılabilir. `command` sunucuyu stdio ile
başlatır; `tool` aracı yukarıdaki istek alanlarıyla (`protocol`, `root`, `files`, `snapshotId`)
ve `arguments` içindeki sabit argümanlarla çağrılır. Araç yanıtı aynı biçimde döndürür:
`structuredContent` olarak ya da JSON metin içerik olarak.

```yaml
validators:
  - id: acme-lint
    protocol: mcp
    command: ["npx", "-y", "@acme/lint-mcp"]
    tool: lint_files
    arguments: { level: strict }
```

- Sunucu her analizde başlatılır ve kapatılır; zaman sınırı diğer doğrulayıcılarla aynıdır.
- Aracın `isError` döndürmesi, JSON olmayan yanıt ya da el sıkışma hatası **PASS sayılmaz**;
  provider hatası olarak gate'i UNKNOWN yapar.
- Var olan bir MCP aracının çıktısı bu biçimde değilse, araç çağrısını bu sözleşmeye çeviren küçük
  bir sarmalayıcı sunucu yazılır.

## 2a. Değişen satırların coverage'ı (`coverage`)

`coverage` bloğu yalnızca **değişikliğin eklediği ya da değiştirdiği satırların** test coverage'ını
ölçer (Sonar'daki "coverage on new code" gibi). Eski kodun coverage'ı bu değişikliği engellemez.

```yaml
coverage:
  command: ["npx", "vitest", "run", "--coverage", "--coverage.reporter=lcov"]
  report: coverage/lcov.info        # lcov, Cobertura XML ya da JaCoCo XML
  format: auto                      # auto | lcov | cobertura | jacoco
  minimum: 80                       # değişen satırlar için en düşük yüzde
  sources: ["src/**"]               # bu dosyalar raporda hiç yoksa "test edilmemiş dosya" bulgusu
```

- Komut candidate kökünde, kabuksuz çalışır. Başarısız olursa (testler kırıksa) proje kapsamlı bir
  engelleyen bulgu üretilir.
- Değişen satırlar `git diff -U0 <taban>` ile bulunur; izlenmeyen yeni dosyaların tamamı yenidir.
- Raporda ölçülen değişen satırların coverage'ı `minimum`'un altındaysa, test edilmeyen satırları olan
  her dosya için bir bulgu üretilir (satır aralıklarıyla). Agent'a "testi ekle, eşiği düşürme" talimatı
  gider.
- Rapor yoksa ya da satır verisi içermiyorsa sonuç **UNKNOWN**'dur, PASS değil.
- Rapor dizinini (`coverage/`) `.gitignore`'a ekleyin; yoksa üretilen rapor değişiklik sayılır.
- Provider kimliği `coverage`'dır; blok tanımlıysa zorunlu doğrulayıcılara eklenir.

## 2b. Mimari uyum (`architecture`)

Katman ve bağımlılık kuralları. Değişen dosyaların import'ları okunur; yasak bir bağımlılık bulgu
olur. Bulgular baseline'a göre değerlendirilir: tabanda zaten olan ihlal bu değişikliği engellemez,
yeni ihlal engeller.

```yaml
architecture:
  rules:
    - name: domain-is-pure
      from: ["src/domain/**"]
      forbid: ["src/infra/**", "src/ui/**", "pkg:axios", "pkg:java.sql.*"]
      allow: ["src/infra/types/**"]
      message: the domain layer must stay free of I/O
```

| Dil | Okunan import'lar |
|---|---|
| JS / TS | `import … from`, `export … from`, `import "x"`, `require()`, `import()` |
| Python | `import a.b`, `from a.b import c`, göreli `from ..a import b` |
| Java / Kotlin / Scala | `import a.b.C`, `import static` |
| Go | `import "x"` ve `import ( … )` bloğu |
| Rust | `use crate::…` |
| C# | `using A.B;` |

- Göreli import'lar (`./x`, `../x`, Python'da `.x`) depo yoluna çözülür ve **yol glob'larıyla**
  eşlenir. Diğer import'lar `pkg:` önekli hedeflerle, yazıldığı biçimde eşlenir.
- Kural geçersizse (ör. bozuk glob) doğrulayıcı her analizde hata verir; gate UNKNOWN olur.
- Provider kimliği `architecture`'dır; kural tanımlıysa zorunlu doğrulayıcılara eklenir.

## 2c. API uyumluluğu (`api-compat`)

Değişen API sözleşmeleri değişikliğin tabanındaki sürümleriyle karşılaştırılır; mevcut istemcileri
kıran her değişiklik engelleyen bir bulgudur.

```yaml
apiCompatibility:
  specs: ["api/**/*.yaml", "proto/**/*.proto"]
  allowMajorVersionBump: true      # OpenAPI info.version major artınca kırıcı değişikliğe izin ver
```

| Sözleşme | Kırıcı sayılan değişiklikler |
|---|---|
| OpenAPI 3 / Swagger 2 (YAML, JSON) | silinen path ya da işlem; silinen 2xx yanıt; yeni zorunlu parametre ya da zorunlu hâle gelen parametre; parametre tipi değişikliği; zorunlu hâle gelen istek gövdesi ya da istek alanı; yanıttan kaldırılan alan; yanıt alanının tip değişikliği (`$ref` ve `allOf` çözülür) |
| Protobuf | silinen mesaj; `reserved` edilmeden silinen alan numarası; alan numarasının tip değişikliği; silinen rpc |

- Eklemeler (yeni path, isteğe bağlı parametre, yeni yanıt alanı) uyumludur.
- Yeni sözleşme dosyası karşılaştırılmaz. Bozulan (ayrıştırılamayan) sözleşme bulgudur.
- Bilinçli bir kırıcı değişiklik için ya major sürümü artırın ya da onaylı bir waiver ekleyin.
- Provider kimliği `api-compat`'tır; `specs` tanımlıysa zorunlu doğrulayıcılara eklenir.

## 2d. Threat model (`threat-model`)

Güvenlik açısından hassas bir değişiklikte threat model belgesi aynı değişiklikte güncellenmelidir.
Güncellenmemişse agent'a tetikleyen satırlar ve STRIDE kontrol listesiyle bir görev döner; coding agent
threat modeling'i aynı düzeltme döngüsünde yapar, kararı gate verir.

```yaml
threatModel:
  document: docs/threat-model.md
  sensitivePaths: ["src/auth/**", "src/payments/**"]   # bu dosyalardaki her değişiklik hassastır
  # sensitivePatterns: ["(?i)\\bjwt\\b"]            # verilmezse yerleşik kalıplar
```

- Yerleşik kalıplar yalnızca **eklenen satırlarda** aranır: kimlik doğrulama, yetkilendirme, kripto,
  yeni endpoint (Express, Flask, Spring, ASP.NET, Go `HandleFunc`), komut/dosya erişimi,
  deserialization, CORS ve güvenlik başlıkları.
- Belge bu değişiklikte satır eklenerek güncellendiyse bulgu yoktur.
- Bulgu proje kapsamlıdır ve engeller; bilinçli bir istisna waiver ile kabul edilebilir.

## 2e. Veritabanı migration'ları (`migrations`)

```yaml
migrations:
  dialect: postgres          # postgres (varsayılan) | mysql | generic
  # paths: ["db/migrations/**/*.sql"]   # verilmezse yaygın migrations/, db/migration/ (Flyway), db/changelog/ düzenleri
  # disable: ["migration:rename"]
```

Değişiklikte eklenen SQL ifadeleri (çok satırlı ifadeler birleştirilir, `--` yorumları atılır) şu
kurallarla denetlenir. Mesaj agent'a güvenli yolu (expand/contract) anlatır:

| Kural | Önem | Neden |
|---|---|---|
| `migration:drop-table`, `migration:drop-column` | Critical | Veri siler, çalışan sürümü kırar |
| `migration:truncate` | Critical | `TRUNCATE` ya da `WHERE`'siz `DELETE` |
| `migration:edited-applied` | Critical | Tabanda olan (uygulanmış olabilecek) migration dosyası değişti |
| `migration:rename` | Major | Deploy sırasında çalışan eski sürüm kırılır |
| `migration:column-type` | Major | Tablo yeniden yazılır, okuyucular kırılabilir |
| `migration:not-null-without-default` | Major | Mevcut satırlarda ve eski sürümün insert'lerinde hata |
| `migration:set-not-null` (Postgres) | Major | Tam tablo taraması, `ACCESS EXCLUSIVE` kilit |
| `migration:index-without-concurrently` (Postgres) | Major | Index oluşurken yazmalar bekler |

Bilinçli bir yıkıcı değişiklik (ör. artık kullanılmayan bir tablonun silinmesi) süreli bir waiver ile
kabul edilir; waiver taban sürümden okunduğu için agent kendisi ekleyemez.

## 2f. Performans (`performance`)

```yaml
performance:
  command: ["k6", "run", "--summary-export", "perf/k6.json", "perf/load.js"]
  report: perf/k6.json
  baseline: perf/baseline.json        # depoda tutulan referans rapor (aynı biçim)
  metrics:
    - name: p95 latency (ms)
      path: metrics.http_req_duration.p(95)
      max: 300
      maxRegressionPercent: 10
    - name: throughput (req/s)
      path: metrics.http_reqs.rate
      min: 50
      maxRegressionPercent: 5
      higherIsBetter: true
```

- Rapor herhangi bir JSON olabilir (k6, Gatling/JMH'den dönüştürülmüş özet, kendi benchmark'ınız);
  metrik noktalı yolla seçilir, dizi elemanı için sayı kullanılır (`runs.0.ms`). Anahtarında nokta
  olan alanlar desteklenmez.
- `max`/`min` mutlak bütçedir. `maxRegressionPercent`, referans rapora göre kötüleşme sınırıdır.
- Referans **taban sürümden** okunur: agent aynı değişiklikte referansı ya da bütçeyi gevşetemez.
  Referans yoksa yalnızca mutlak bütçeler uygulanır. Referansı güncellemek ayrı, incelenen bir
  değişikliktir.
- Komut çalışmadan önce eski rapor silinir. Komut başarısızsa `performance:command-failed` bulgusu
  çıkar; rapor ya da metrik yoksa analiz hata verir (fail-closed, UNKNOWN).
- Ölçümler gürültülüdür: aynı makinede ve yeterli tekrarla çalıştırın, eşiği gürültünün üstünde
  tutun.

## 2g. Test zorunluluğu (`test-required`)

```yaml
testRequirement:
  sources: ["src/**/*.ts"]
  # tests: ["**/*.spec.ts"]   # verilmezse yaygın test dosyası düzenleri
```

Değişen her kaynak dosyaya import grafiğinde doğrudan ya da dolaylı bağımlı en az bir test dosyası
olmalıdır (bkz. [regresyon seçimi](#regresyon-seçimi-affectedtests-ve-changedfiles)). Yoksa
`test-required:no-test` bulgusu agent'tan test yazmasını ister. Bu kural test ağının varlığını
zorlar; testlerin geçmesini `validators`, değişen satırların kapsanmasını `coverage` denetler.
Testi olmayan eski bir dosyaya dokunmak da test ister: kod tabanı değiştikçe test ağı büyür.

Entegrasyon, sözleşme ve E2E testleri ayrı doğrulayıcı komutlarıdır (ör. Playwright,
Pact `can-i-deploy`, Testcontainers ile çalışan bir test hedefi); başarısızlıkları aynı düzeltme
döngüsüne girer. API sözleşmesinin kırılmasını `api-compat` yakalar.

## 2h. Operasyonel hazırlık (`operations`)

```yaml
operations:
  runbook: docs/runbook.md
  slo: slo/openslo.yaml
```

| Kural | Ne zaman |
|---|---|
| `operations:env-undocumented` | Eklenen satır yeni bir ortam değişkeni okuyor (Node, Python, Java, Go, Rust, .NET, Ruby) ve adı runbook'ta geçmiyor |
| `operations:endpoint-without-slo` | Yeni bir HTTP endpoint (Express, Flask/FastAPI, Spring, Go, Gin, ASP.NET) ve yolu SLO dosyasında geçmiyor |
| `operations:runbook-not-updated` | Yeni bir Kubernetes iş yükü (`Deployment`, `StatefulSet`, `DaemonSet`, `CronJob`, `Job`) ve runbook aynı değişiklikte güncellenmemiş |

Denetimler belgenin doğruluğunu değil varlığını zorlar; içerik kod incelemesinin konusudur.

## 2i. Production hotspot'ları (`hotspots`)

```yaml
hotspots:
  minIncidents: 1                 # varsayılan
  file: .qualityagent/hotspots.json
```

| Kural | Ne zaman |
|---|---|
| `hotspot:untested-change` | Production olayı kaynağı bir dosya değişti ve onu import eden testlerden hiçbiri aynı değişiklikte değişmedi |

Liste `qualityagent telemetry import` ile üretilir ve değişikliğin taban sürümünden okunur
([lifecycle.md](lifecycle.md#3-production-telemetrisinden-geri-besleme)).

## 3. Bağımlılıklar: SCA ve SBOM

### `sca` doğrulayıcısı

- Yalnızca değişen **lockfile'lar** taranır (`Cargo.lock`, `package-lock.json`, `yarn.lock`,
  `pnpm-lock.yaml`, `poetry.lock`, `uv.lock`, `requirements.txt`, `go.mod`, `Gemfile.lock`,
  `composer.lock`, `pom.xml`, `gradle.lockfile`…). Bağımlılık değişmediyse doğrulayıcının
  kapsamı dışındadır.
- Her (paket, açık) için bir bulgu üretilir. Kural `osv:<GHSA/CVE/RUSTSEC>`, önem CVSS'ten gelir
  (≥9 blocker, ≥7 critical, ≥4 major); puanı olmayan açık `major` sayılır. Düzeltme ipucu
  düzeltilmiş sürümü verir.
- Baseline'a göre değerlendirilir: taban dalda zaten bulunan açık PR'ı engellemez, yeni eklenen
  ya da sürümü değişen açıklı paket engeller.
- Yalnızca "bakımsız" (`informational: unmaintained`) kayıtları bulgu sayılmaz.
- Bilinen zararlı paketler (OSV `MAL-` kayıtları, OpenSSF malicious-packages) her zaman `blocker`
  olur (`osv:malicious-package`); öneri sürüm yükseltmek değil, paketi kaldırmaktır.
- OSV-Scanner paket adlarını ve sürümlerini `api.osv.dev`'e sorar. Ağsız ortamlar için:
  `QA_OSV_ARGS="--offline-vulnerabilities --download-offline-databases"`. İkili `PATH`,
  `~/.qualityagent/bin` ya da `QA_OSV_BIN` ile bulunur; `auto` modu doğrulayıcıyı yalnızca
  ikili varsa kaydeder. Zorunlu tutmak için `requiredProviders: [..., sca]`.

### `dependency-policy`: yeni bağımlılık kabulü

AI agent'ları var olmayan paket adları uydurabilir ve saldırganlar bu adları kaydeder
(slopsquatting); popüler paketlerin yazım taklitleri (typosquat) ve birkaç günlük zararlı paketler
de agent'a diğer paketler gibi görünür. `dependencies` bölümü açıkken, değişen bir manifest'e
(`package.json`, `requirements*.txt`, `pyproject.toml`, `Cargo.toml`, `go.mod`) **taban sürüme göre
eklenen** her doğrudan bağımlılık şu sırayla denetlenir:

| Kural | Önem | Ne zaman |
|---|---|---|
| `dependency:denied` | blocker | `deny` listesinde |
| `dependency:not-allowed` | critical | `allow` boş değil ve eşleşmiyor (eşleşen paket güvenilir sayılır, diğer kontroller atlanır) |
| `dependency:typosquat` | critical | Popüler bir paketten tek bir düzenleme ya da yalnızca ayraç farkıyla ayrılıyor (`lodahs`, `reqeusts`, `reactdom`) |
| `dependency:not-found` | blocker | Registry'de yok |
| `dependency:too-new` | critical | İlk yayımı `minAgeDays`'ten (varsayılan 14) yeni |

```yaml
dependencies:
  deny: [npm:event-stream, "pypi:*-nightly"]
  allow: []                 # doluysa yalnızca bunlar: ["npm:@acme/*", "pypi:requests"]
  minAgeDays: 14
  registries:               # kurum aynası (Artifactory, Nexus…)
    npm: https://npm.acme.internal
    pypi: https://pypi.acme.internal/pypi
  # registry: false         # ağsız ortam: yalnızca liste ve typosquat kontrolleri
```

Yerel yol, git ve workspace bağımlılıkları kontrol dışıdır. Registry'ye ulaşılamazsa analiz
tamamlanmaz ve strict modda karar `UNKNOWN` olur; bağımlılık "var" sayılmaz. Var olan
bağımlılıklar yeniden sorgulanmaz.

### `qualityagent sbom`

```bash
qualityagent sbom -o sbom.cdx.json      # CycloneDX 1.5 JSON
```

Dış araç gerektirmez: git'in izlediği lockfile'lar (`Cargo.lock`, `package-lock.json`,
`poetry.lock`, `uv.lock`, `Pipfile.lock`, `requirements.txt` içindeki `==` sabitlemeleri,
`go.mod`) doğrudan ayrıştırılır. Projenin kendi paketleri (Cargo workspace üyeleri, düzenlenebilir
Python paketi) envantere girmez. Her bileşen purl taşır ve hangi lockfile'dan geldiği
`qualityagent:lockfile` özelliğinde yazılıdır. Çıktı OSV-Scanner, Dependency-Track ve benzeri
araçlarca okunabilir.

## 3a. Agent koruması (`agent-guard`)

Her doğrulamada çalışır; araç ya da ağ gerektirmez. Yalnızca değişiklikle **eklenen** satırlara bakar.

| Kural | Önem | Ne zaman |
|---|---|---|
| `agent-guard:hidden-unicode` | blocker | Bidi kontrol (Trojan Source), sıfır genişlikli, Unicode tag ya da görünmez varyasyon seçici karakteri; dosya başındaki BOM ve emoji birleştiricisi (ZWJ) hariç |
| `agent-guard:control-file` | critical | Agent'ın izinlerini, hook'larını ya da MCP sunucularını belirleyen dosya değişti: `.claude/settings*.json`, `.mcp.json`, `.cursor/{mcp,hooks}.json`, `.vscode/mcp.json`, `.github/hooks/**`, `.gemini/settings.json`, `.codex/config.toml` |
| `agent-guard:mcp-server-not-allowed` | critical | Policy'de `allowedMcpServers` varsa, listede olmayan bir MCP sunucusu eklendi (bu durumda MCP dosyası değişikliği kendi başına engellenmez) |
| `agent-guard:suspicious-instruction` | critical | Talimat ya da skill dosyasına (`AGENTS.md`, `CLAUDE.md`, `.github/copilot-instructions.md`, `.cursor/rules/**`, `.claude/skills/**`, `SKILL.md`…) "önceki talimatları yok say", "kullanıcıya söyleme", `curl … \| sh`, `base64 -d`, `--no-verify`, gate ya da testleri atlama, secret gönderme gibi bir satır eklendi |
| `agent-guard:model-endpoint-not-allowed` | critical | Policy'de `allowedModelEndpoints` varsa, yeni kodda listede olmayan bilinen bir LLM API host'u geçiyor (OpenAI, Azure OpenAI, Anthropic, Gemini, Vertex, Bedrock, Mistral, Cohere, Groq, OpenRouter…) |

Agent koruması tamamlayıcı bir kontroldür: bulguları gate kararına girer, ama başka bir analizci
yoksa tek başına "analiz edildi" kanıtı sayılmaz; karar yine `UNKNOWN` olur.

Kurum policy'sinde:

```yaml
policy:
  allowedMcpServers: [sonarqube, "acme-*"]
  allowedModelEndpoints: ["*.openai.azure.com", llm.acme.internal]
locked: [allowedMcpServers, allowedModelEndpoints]
```

## 4. Container ve IaC (`iac`)

`iac` doğrulayıcısı [Trivy](https://trivy.dev)'nin yapılandırma taramasını (`trivy config`) çalıştırır:
Dockerfile/Containerfile, Kubernetes manifestleri, Helm, Terraform, CloudFormation ve Azure ARM/Bicep.

- Yalnızca değişen container/IaC dosyalarındaki sonuçlar alınır; bulgular baseline'a göre
  değerlendirilir (tabandaki yapılandırma hatası değişikliği engellemez).
- Önem: CRITICAL → critical, HIGH → major, MEDIUM → minor, LOW → info. Trivy'nin `Resolution` alanı
  ve kural bağlantısı agent'a düzeltme ipucu olarak gider.
- Motor `~/.qualityagent/bin`, PATH ya da `QA_TRIVY_BIN` ile bulunur; `QA_TRIVY_ARGS` ek argümanlardır
  (ör. kontrol paketini güncellememek için `--skip-check-update`). `auto` modu doğrulayıcıyı yalnızca
  Trivy kuruluysa kaydeder; zorunlu tutmak için `requiredProviders: [iac]`.
- `qualityagent doctor` Trivy'nin bulunup bulunmadığını gösterir.

