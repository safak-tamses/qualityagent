# CI/PR gate

> IDE'deki gate, agent'ın hook'ları kurulu olduğu sürece çalışır. Hook kaldırılabilir, agent
> hook'suz bir ortamda çalışabilir ya da değişiklik elle yazılmış olabilir. **CI gate**, aynı
> doğrulayıcıları, aynı baseline karşılaştırmasını ve aynı gate kararını değişiklik
> birleştirilmeden önce pipeline'da tekrar uygular. IDE'deki bir PASS, farklı bir commit için
> geçerli sayılmaz.

```mermaid
flowchart LR
    pr["PR checkout<br/>(HEAD)"] --> mb["merge-base<br/>hedef dal ↔ HEAD"]
    mb --> cs["Change set<br/>değişen dosyalar"]
    cs --> v["Doğrulayıcılar (paralel)<br/>secrets · SAST"]
    mb --> bl["Baseline<br/>taban sürümler geçici<br/>worktree'de analiz"]
    v --> cmp["Karşılaştırma<br/>yalnızca yeni bulgular"]
    bl --> cmp
    cmp --> gate{"Gate"}
    gate -- "0" --> pass["PASS"]
    gate -- "1" --> fail["FAIL<br/>engelleyen bulgu"]
    gate -- "2" --> unk["UNKNOWN<br/>kanıt eksik"]
    gate --> sarif["SARIF 2.1.0<br/>code scanning"]
```

## 1. Komut

```bash
qualityagent ci --base origin/main [--profile strict-enterprise] [--require secrets,sast] \
                [--provider auto] [--sarif qualityagent.sarif] [--json] [PATH]
```

| Argüman | Varsayılan | Açıklama |
|---|---|---|
| `--base` | *(zorunlu)* | Hedef dal ya da commit. Karşılaştırma hedef dal ile HEAD'in birleşme tabanına göre yapılır |
| `--provider` | `auto` | `auto` = secret taraması + SAST (motor varsa). Ayrıca `secrets`, `sast`, `pattern` |
| `--profile` | depo config'i | `fast-feedback` · `standard` · `strict-enterprise` |
| `--require` | policy | Zorunlu doğrulayıcıları açıkça belirler (policy'nin listesini ezer) |
| `--sarif` | — | GitHub code scanning için SARIF raporu |
| `--json` | — | Karar, bulgular ve doğrulayıcı durumları JSON olarak |
| `--timeout` | `600` | Doğrulayıcı başına süre sınırı (sn) |

| Çıkış kodu | Karar |
|---|---|
| `0` | PASS: değişiklik yeni sorun getirmiyor |
| `1` | FAIL: değişikliğin getirdiği engelleyen bulgu var |
| `2` | UNKNOWN: kanıt eksik (zorunlu doğrulayıcı yok ya da çalışmadı, baseline üretilemedi…) |
| `3` | Hata (git deposu değil, geçersiz policy…) |

Daemon, IDE ya da oturum gerektirmez. Policy, deponun `.qualityagent/config.yaml` dosyasından
okunur ([configuration.md](configuration.md)); `--profile` ve `--require` en son katman olarak
uygulanır.

## 2. Yalnızca yeni sorunlar

Değişen her dosyanın taban sürümü geçici bir worktree'de aynı doğrulayıcılarla analiz edilir ve
bulgular parmak iziyle karşılaştırılır ([quality-loop.md](quality-loop.md)). Tabanda zaten var olan
bir sorun, PR o dosyaya dokunsa bile engellemez. `ZERO_ISSUES_IN_TOUCHED_FILES` policy'si (ya da
`strict-enterprise` profili) dokunulan dosyalardaki bütün sorunları engeller. Geçici worktree
analizden sonra silinir.

Depo konfigürasyonu (`.qualityagent/config.yaml`) ve waiver'lar da birleşme tabanından okunur: PR
kendi kontrolünü gevşetemez; bu dosyalardaki değişiklik birleştikten sonra etkili olur. Kurum
policy'si `--org-policy` (ya da Action'ın `org-policy` girdisi) ile verilir; kilitli alanları ne depo
ne de komut satırı değiştirebilir ([configuration.md](configuration.md#21-kurum-policysi)).

## 3. GitHub Actions

Depodaki `action.yml`, QualityAgent'ı derler, isteğe bağlı olarak Semgrep'i kurar, hedef dalın
geçmişini çeker ve gate'i çalıştırır. Karar adım özetine yazılır; karar PASS değilse job başarısız
olur.

```yaml
name: quality-gate
on: pull_request

permissions:
  contents: read
  security-events: write   # SARIF yüklemek için

jobs:
  gate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
      - id: qa
        uses: safak-tamses/qualityagent@main
        with:
          profile: standard          # isteğe bağlı
          # require: secrets,sast    # isteğe bağlı
      - if: always() && steps.qa.outputs.sarif != ''
        uses: github/codeql-action/upload-sarif@v3
        with:
          sarif_file: ${{ steps.qa.outputs.sarif }}
```

| Girdi | Varsayılan | Açıklama |
|---|---|---|
| `base` | `origin/<PR hedef dalı>` | Karşılaştırma hedefi |
| `profile` | depo config'i | Policy profili |
| `require` | policy | Zorunlu doğrulayıcılar |
| `sast` | `true` | Semgrep'i kurup SAST doğrulayıcısını çalıştırır |
| `sarif` | `qualityagent.sarif` | SARIF dosyası (boş = yazma) |
| `path` | `.` | Depo yolu |

Çıktılar: `outcome` (`PASS` · `FAIL` · `UNKNOWN` · `ERROR`) ve `sarif`.

Diğer CI sistemlerinde aynı komut kullanılır: `cargo install --locked --path core/apps/qa-daemon`
ve `qualityagent ci --base origin/main`; çıkış kodu job'un sonucunu belirler.

## 4. Sınırlar

| Sınır | Açıklama |
|---|---|
| SonarQube for IDE CI'da çalışmaz | IDE köprüsü bir IDE gerektirir. Policy `sonarqube-ide`'ı zorunlu tutuyorsa (ör. `strict-enterprise`) CI kararı `UNKNOWN` olur. CI'da `--require secrets,sast` ile bu bilinçli olarak gevşetilebilir; SonarQube Server/Cloud entegrasyonu Faz 9 kapsamındadır |
| Baseline önbelleği yok | Her çalıştırma taban sürümleri yeniden analiz eder; süre değişen dosya sayısıyla orantılıdır |
| Fork PR'ları | `security-events: write` izni fork'lardan gelen PR'larda verilmez; SARIF yükleme adımı atlanır, gate yine çalışır |
