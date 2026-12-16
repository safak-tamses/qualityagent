# Prompt'tan production'a kalite kanıtı

QualityAgent'ın denetimleri yalnızca agent oturumunda değil, PR'dan production'a kadar her adımda
çalışır:

```mermaid
flowchart LR
    A["Agent oturumu<br/>block → repair → PASS"] --> B["PR / MR gate<br/>qualityagent ci"]
    B --> C["Build<br/>provenance attest"]
    C --> D["Sürüm<br/>release check"]
    D --> E["Production"]
    E -- "hata olayları<br/>telemetry import" --> F["hotspots.json"]
    F -- "testsiz değişiklik engellenir" --> A
    F -- "kaçan hatalar" --> G["Control plane<br/>escapeRate"]
```

| Adım | Komut | Belge |
|---|---|---|
| PR/MR gate | `qualityagent ci` | [ci.md](ci.md) |
| Artifact kanıtı | `qualityagent provenance attest / verify` | §1 |
| Sürüm hazırlığı | `qualityagent release check` | §2 |
| Production geri beslemesi | `qualityagent telemetry import / report`, `hotspots` provider'ı | §3 |

## 1. Artifact kanıtı (`provenance`)

```bash
qualityagent ci --json > gate.json                    # HEAD için gate kararı
qualityagent provenance attest dist/app.tar.gz --gate gate.json --key attest.key -o app.intoto.jsonl
qualityagent provenance verify dist/app.tar.gz --bundle app.intoto.jsonl [--commit <sha>]
```

`attest` her artifact için iki [in-toto Statement v1](https://github.com/in-toto/attestation)
üretir. İkisi de Ed25519 ile [DSSE](https://github.com/secure-systems-lab/dsse) zarfında
imzalanır:

| Predicate | İçerik |
|---|---|
| `https://slsa.dev/provenance/v1` | Depo (kimlik bilgisi olmadan), dal, commit; builder (GitHub Actions, GitLab, Jenkins, Azure çalıştırma adresi) |
| `…/attestation/quality-gate/v1` | Aynı commit için gate kararı, profil, doğrulayıcılar, engelleyen bulgu sayısı, karar özeti (`sha256`) |

- `attest`, gate raporu HEAD'e ait değilse çalışmaz.
- `verify` şunları birlikte doğrular:
  - imza güvenilen bir anahtarla atılmış,
  - artifact özeti statement'ta var,
  - provenance ile gate kanıtı aynı commit'i gösteriyor,
  - karar PASS ya da WAIVED.
- Güvenilen anahtarlar policy'deki `trustedAttestationKeys` ile `--trust` ile verilenlerdir.
  Kurum policy'sinde kilitleyin.
- Anahtar `qualityagent plugin keygen` ile üretilir. CI'da özel anahtarı
  `QUALITYAGENT_ATTESTATION_KEY` secret'ı olarak verin.

## 2. Sürüm hazırlığı (`release check`)

```bash
qualityagent release check --from v1.4.0 [--artifact dist/app.tar.gz --bundle app.intoto.jsonl] [--json]
```

| Denetim | Başarısız |
|---|---|
| working tree is clean | Commit'lenmemiş değişiklik var |
| quality gate since `<from>` | Son sürümden bu yana bütün değişiklik için gate FAIL (UNKNOWN: kanıt eksik) |
| waivers are valid | Süresi geçmiş ya da policy'ye uymayan waiver var. `--warn-days` (varsayılan 14) içinde dolacaklar uyarıdır |
| CHANGELOG is updated | Depoda `CHANGELOG.md`, `CHANGES.md`, `CHANGELOG` ya da `HISTORY.md` var ama bu aralıkta değişmemiş |
| artifacts are attested | `--artifact` verilmişse güvenilir, HEAD'e ait ve gate'ten geçmiş kanıt yok |

Çıkış kodu: `0` hazır, `1` hazır değil, `2` kanıt eksik, `3` hata.

## 3. Production telemetrisinden geri besleme

```bash
qualityagent telemetry import sentry-events.json      # ya da `-` (stdin)
qualityagent telemetry report [--json]
```

`import` şu kaynakları okur:

- Sentry olay dışa aktarımı (`exception.values[].stacktrace.frames`, ya da API'nin `entries` biçimi).
- Genel JSON / JSON Lines:
  `{"id", "title", "severity", "occurredAt", "frames": [{"path", "line", "inApp"}]}`.

Her olay için:

1. Uygulama çerçeveleri (`in_app` false olmayanlar) depodaki dosyalara eşlenir. `webpack:///`,
   `app:///` gibi önekler atılır ve en uzun yol son eki seçilir.
2. `git blame` satırı son değiştiren commit'i bulur.
3. Aynı dosyayı o commit'ten önceki 7 gün içinde geçiren bir QualityAgent oturumu varsa olay o
   oturuma ve agent'a bağlanır: **gate'ten kaçan hata**. Eşleşme zamana ve dosyaya göre
   sezgiseldir; satır düzeyinde kesinlik iddia etmez.
4. Sonuç `.qualityagent/hotspots.json`'a eklenir. Aynı olay iki kez sayılmaz. Bu dosyayı commit'leyin.

```yaml
# .qualityagent/config.yaml
hotspots: {}            # file, minIncidents (varsayılan 1), tests
```

`hotspots` provider'ının kuralı `hotspot:untested-change` (critical): olay kaynağı bir dosya
değişiyorsa, onu doğrudan ya da dolaylı import eden bir test de aynı değişiklikte değişmeli ya da
eklenmeli. Agent'a verilen görev olayları listeler. Liste değişikliğin taban sürümünden okunur;
agent dosyayı silerek kuralı atlatamaz.

Kanıt paketi (`qualityagent evidence export --repo`) olayları içerir. Control plane dashboard'u
takım başına `productionIncidents`, `escapedDefects`, `escapeRate` (kaçan hata / promote edilen
oturum) ve `escapedByAgent` gösterir.

## 4. AI kodunun izlenebilirliği (`notes`)

Hangi kodu hangi agent yazdı, o kod doğrulandı mı? QualityAgent bunu commit'lere git notu olarak
yazar (`refs/notes/qualityagent`). Commit'in değiştirdiği her dosya, commit'ten önceki 7 gün içinde
o dosyayı gate'ten geçiren oturumla eşleştirilir. Yalnızca **gate'ten geçmiş** (PASS/WAIVED)
değişiklik "AI" olarak işaretlenir; doğrulanmamış AI kodu bu kanıtı alamaz.

```bash
qualityagent notes install-hook          # her commit'ten sonra notu ekler (post-commit)
qualityagent notes add HEAD              # elle
qualityagent notes show HEAD
qualityagent notes blame src/pay.js      # satır, commit, satırı yazan agent
qualityagent notes report v1.2.0..HEAD   # eklenen satırların AI payı, agent başına
git push origin refs/notes/qualityagent  # notları paylaşmak için
```

Not biçimi (`qualityagent-attribution/v1`):

```json
{
  "format": "qualityagent-attribution/v1",
  "commit": "9f1c…",
  "sessions": [
    {"sessionId": "qs_…", "agent": "claude-code", "outcome": "PASS", "gatedAt": "2026-12-14T09:12:03Z",
     "files": ["src/pay.js", "src/pay.test.js"]}
  ],
  "otherFiles": ["README.md"]
}
```

Eşleşme dosya ve zaman üzerinden yapılır: aynı dosyada aynı commit'e giren insan düzenlemesi de
o oturuma yazılır. Hook mevcut bir `post-commit` hook'u varsa onu silmez, sonuna ekler.

## 5. Güvenlik borcu kampanyası (`campaign`)

Gate yalnızca yeni sorunları engeller; depodaki eski bulgular kalır. Kampanya bu borcu parçalara
böler ve agent'a sırayla düzeltme görevi olarak verir. Her parça normal bir agent oturumunda
yapılır ve aynı gate'ten geçer: düzeltme yeni bir sorun ekleyemez.

```bash
qualityagent campaign plan weak-hash --rule 'javascript:S4790' --rule 'python:S4790' --batch-files 5
qualityagent campaign next weak-hash      # ilk açık grubun görev metni → agent'a verin
qualityagent campaign status weak-hash    # açık grupları yeniden analiz eder, düzelenleri kapatır
```

- `--rule` kural glob'u ya da provider kimliğidir (`osv:*`, `secrets`, `qa:no-eval`). `--only` yol
  glob'u ile kapsamı daraltır. Policy'deki `exclusions` uygulanır.
- Plan `.qualityagent/campaigns/<ad>.json`'a yazılır; dosya depoya commit edilebilir, böylece takım
  ilerlemeyi görür.
- `status` bir doğrulayıcı çalışmazsa hata verir ve hiçbir grubu kapatmaz: kanıt olmadan "düzeldi"
  denmez.
- `qualityagent policy suggest`, süresi yaklaşan ya da tekrar eden waiver'lar ve `reportOnly`
  birikimi için kampanyayı önerir.
