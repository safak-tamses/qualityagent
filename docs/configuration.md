# Konfigürasyon

> QualityAgent'ın davranışını belirleyen dosyalar, policy katmanları ve tüm ayarlar.
> Makine okunur şema: [`schemas/policies/project-config.schema.json`](../schemas/policies/project-config.schema.json).
> Tam örnek: [`config/qualityagent.example.yaml`](../config/qualityagent.example.yaml).

**İçindekiler**

1. [Dosyalar](#1-dosyalar)
2. [Policy katmanları](#2-policy-katmanları)
3. [Ayar başvurusu](#3-ayar-başvurusu)
4. [Gate anahtarı (`gate.json`)](#4-gate-anahtarı-gatejson)
5. [Daemon argümanları](#5-daemon-argümanları)
6. [VS Code ayarları](#6-vs-code-ayarları)
7. [Ortam değişkenleri](#7-ortam-değişkenleri)

---

## 1. Dosyalar

| Dosya | Kapsam | Kim yazar |
|---|---|---|
| Sistem policy dosyası (bkz. 2.1) | Kurum | Kurum yöneticisi (MDM) |
| `~/.qualityagent/org-policy.yaml` | Kurum (indirilmiş kopya) | `qualityagent policy pull` |
| `~/.qualityagent/config.yaml` | Kullanıcı | Kullanıcı |
| `<repo>/.qualityagent/config.yaml` | Depo | Takım (commit edilebilir) |
| `<repo>/.qualityagent/gate.json` | Depo, yerel | VS Code paneli (git'ten gizlenir) |
| `~/.qualityagent/runtime.json` | Çalışan daemon | Daemon (0600) |

## 2. Policy katmanları

Policy, katmanların sırayla uygulanmasıyla çözülür. Sonraki katman öncekini ezer; ancak bir
katman bir alanı **kilitlerse** sonraki katmanlar o alanı değiştiremez ve çözümleme hata verir.

```mermaid
flowchart LR
    P["platform<br/>(varsayılanlar)"] --> E["enterprise<br/>🔒 kilitli alanlar"] --> T["team"] --> U["user<br/>~/.qualityagent"] --> R["repository<br/>.qualityagent/config.yaml"] --> S["session"]
    S --> Q(["Etkin QualityPolicy"])
```

Kilit kuralları:

- Kilitli alana **aynı değeri** yazmak değişiklik sayılmaz.
- Kilitli `requiredProviders` yalnızca **genişletilebilir**: depo kendi doğrulayıcısını (ör. `build`)
  ekleyebilir, kurumun zorunlu tuttuğunu çıkaramaz.
- Profil varsayılanları kilitli alanları atlar; yalnızca açıkça yazılan değer hata verir.
- Bilinmeyen bir alanı kilitlemek hatadır (yazım hatası sessizce kilitsiz kalmaz).

### 2.1 Kurum policy'si

Kurum bütün geliştirici makinelerine ve CI'a tek bir dosya dağıtır:

```yaml
name: acme-secure-coding           # zorunlu; doctor ve audit'te görünür
version: "2026.12"
policy:                            # 3. bölümdeki alanlar (camelCase)
  profile: standard
  requiredProviders: [secrets, sast, sca]
  minimumAssurance: IDE_CONNECTED
  allowUnverifiedOverride: false
  requireWaiverApprover: true
  waiverApprovers: [security-team, "*@security.acme.com"]
  waiverMaxDays: 30
locked: [requiredProviders, minimumAssurance, allowUnverifiedOverride, requireWaiverApprover, waiverApprovers, waiverMaxDays]
```

Arama sırası (ilk bulunan kullanılır; şema: `schemas/policies/org-policy.schema.json`):

| # | Konum | Not |
|---|---|---|
| 1 | `QUALITYAGENT_ORG_POLICY` ortam değişkenindeki yol | CI ve test için |
| 2 | macOS `/Library/Application Support/QualityAgent/policy.yaml` · Linux `/etc/qualityagent/policy.yaml` · Windows `%ProgramData%\QualityAgent\policy.yaml` | **Önerilen.** MDM (Jamf, Intune…) ile dağıtılır; yalnızca yönetici yazabilir, agent ve kullanıcı değiştiremez |
| 3 | `~/.qualityagent/org-policy.yaml` | `qualityagent policy pull https://… --sha256 …` ile indirilen kopya; kullanıcı dizininde olduğu için kurcalamaya karşı korumalı değildir |

- Dosya bulunur ama okunamaz ya da geçersizse daemon **başlamaz** ve `qualityagent doctor` nedeni
  gösterir: kurum policy'si sessizce yok sayılmaz.
- `qualityagent policy show` etkin policy'yi, kurum policy'sinin kaynağını, SHA-256'sını ve kilitli
  alanlarını gösterir.
- CI'da: `qualityagent ci --org-policy <yol|https URL>` ya da Action'ın `org-policy` girdisi.
  Komut satırı (`--profile`, `--require`) da kurumun kilitlerini değiştiremez.

### 2.2 Depo konfigürasyonu agent'tan korunur

Depo katmanı (`.qualityagent/config.yaml`) agent'ın değiştirebileceği bir dosyadır. Bu yüzden:

- **IDE oturumunda** konfigürasyon oturum açılırken, agent çalışmadan önce okunur ve oturum boyunca
  bu kopya kullanılır. Agent oturum sırasında dosyayı değiştirse de (snapshot-revert'te depo kökünde
  çalışır) kendi gate'ini gevşetemez; değişiklik sonraki oturumda etkili olur.
- **CI'da** konfigürasyon birleşme tabanından okunur: bir PR'ın konfigürasyon değişikliği (doğrulayıcı
  kaldırmak, `exclusions` eklemek) kendi kontrolünü etkilemez, ancak birleştikten sonra etkili olur.

## 3. Ayar başvurusu

### `profile`

Kök düzeyde hazır bir policy profili seçer (platform §16.2). Profilin değerleri önce, aynı
katmandaki açık ayarlar sonra uygulanır: `profile: strict-enterprise` seçip yalnızca
`maxRepairLoops` değiştirilebilir. Önceki bir katmanın kilitlediği alanlara profil dokunmaz.

| Profil | Engelleyen bulgular | Zorunlu doğrulayıcılar | Diğer |
|---|---|---|---|
| `fast-feedback` | Yeni bulgular, `major` ve üstü | Kayıtlı olanların hepsi | En fazla 3 tur, gate süresi 120 sn |
| `standard` *(varsayılan)* | Bütün yeni bulgular | Kayıtlı olanların hepsi | En fazla 5 tur |
| `strict-enterprise` | Dokunulan dosyalardaki **bütün** bulgular | `sonarqube-ide`, `secrets`, `sast` | `strict` mod, doğrulanmamış değişiklik onaylanamaz |

```yaml
qualityagent:
  profile: strict-enterprise
  enforcement:
    maxRepairLoops: 3          # profilin değerini ezer
```

### `enforcement`

| Ayar | Varsayılan | Değerler | Açıklama |
|---|---|---|---|
| `mode` | `strict` | `advisory` · `assisted` · `strict` | İstenen mod. Etkin mod adapter yeteneklerine göre düşebilir ([integrations.md](integrations.md#1-enforcement-modları)) |
| `policy` | `ZERO_NEW_ISSUES` | `ZERO_NEW_ISSUES` · `ZERO_ISSUES_IN_TOUCHED_FILES` | Hangi bulguların engelleyeceği |
| `maxRepairLoops` | `5` | `0..20` | Agent'a verilecek en fazla düzeltme turu |
| `noProgressThreshold` | `2` | sayı | Aynı bulgu kümesi bu kadar tur değişmezse döngü durur |
| `allowUnverifiedOverride` | `false` | bool | BLOCK olmuş değişikliğin gerekçeyle uygulanmasına izin ver (audit'e yazılır) |
| `blockingSeverity` | *(boş: hepsi)* | `info` · `minor` · `major` · `critical` · `blocker` | Bu seviyenin altındaki yeni bulgular engellemez |
| `requiredProviders` | *(profilden; o da yoksa kayıtlı bütün provider'lar)* | `sonarqube-ide` · `secrets` · `sast` · `pattern` | Bu provider'lardan biri kayıtlı değilse, sağlıklı değilse ya da sonuç üretmezse karar `UNKNOWN` |
| `gateTimeoutSeconds` | `300` | saniye | Gate'in bir doğrulama için bekleyeceği en uzun süre |
| `reportOnly` | *(boş)* | sağlayıcı kimliği ya da kural (`*` joker) | Kademeli zorlama: bulgular raporlanır, karar etkilenmez. Kurum policy'sinde `reportOnly` olarak kilitlenebilir |
| `promptGuidance` | `true` | bool | Oturumun ilk prompt'unda agent'a gate bağlamı verilir ([quality-loop.md §7a](quality-loop.md#7a-prompt-öncesi-rehberlik)) |

**Kademeli zorlama.** Yeni bir kontrolü ya da kuralı doğrudan engelleyici yapmak, takımların ilk
gününü kırmızıya boyar. Önce `reportOnly`'ye ekleyin; `qualityagent ci` bulguları "Report-only (would
block once enforced)" başlığıyla gösterir, `qualityagent metrics` ise "kaç tur engellenirdi" sayısını
verir. Sayı kabul edilebilir düzeye inince listeden çıkarın:

```yaml
enforcement:
  reportOnly: [dependency-policy, "agent-guard:suspicious-instruction", "javascript:S7*"]
```

### `sonar`

| Ayar | Varsayılan | Açıklama |
|---|---|---|
| `provider` | `ide-bridge` | `ide-bridge` ya da `none` |
| `minimumAssurance` | `IDE_LOCAL` | `IDE_LOCAL` · `IDE_CONNECTED` · `SERVER_ANALYSIS` |
| `baselineUnavailable` | `BLOCK_UNTIL_BASELINE` | Baseline alınamazsa: `UNKNOWN` ya da `FALLBACK_TO_TOUCHED_FILES` |
| `ideBridgePort` | `auto` | `auto` ya da `64120..64130` aralığında sabit port |
| `analysisTimeoutSeconds` | `240` | Tek analiz için zaman aşımı |
| `mcpServer.command` / `args` | `~/.qualityagent/bin` altındaki jar ile `java -jar` | Docker için örnek dosyaya bakın |
| `mcpServer.env` | — | Örn. `SONARQUBE_ORG` (SonarQube Cloud), `STORAGE_PATH` |
| `mcpServer.tokenEnv` | `SONARQUBE_TOKEN` | Token'ın okunacağı değişkenin **adı** (değer değil) |

### `llmGateway`

| Ayar | Varsayılan | Açıklama |
|---|---|---|
| `enabled` | `true` | Upstream verilirse gateway açılır |
| `listen` | `127.0.0.1:8787` | Dinleme adresi |
| `upstream` | — | Şirket LLM'inin OpenAI-compatible base URL'si |
| `upstreamKeyEnv` | — | API anahtarının okunacağı değişken / anahtar zinciri adı |
| `finalSignalProfile` | `auto` | `auto` · `no-tool-calls` · `attempt-completion` |
| `gateTimeoutSeconds` | `300` | Final cevabın gate için en fazla bekletileceği süre |
| `maxRepairTokens` | — | Bir kullanıcı isteminde QualityAgent geri bildiriminden sonraki (onarım) çağrıların token bütçesi. Aşılınca gateway yeni geri bildirim enjekte etmez; değişiklik doğrulanmadığı için promote edilmez |

Gateway her agent turunun token kullanımını (OpenAI `usage`) `coding-agent.turn-completed` olayına
yazar: `promptTokens`, `completionTokens`, onarım çağrılarının `repairPromptTokens` /
`repairCompletionTokens` değerleri ve model. `qualityagent metrics` toplam token'ı, onarım payını
(QualityAgent döngüsünün maliyeti) ve adapter ile model başına dağılımı verir. Hook tabanlı agent'lar
(Claude Code, Copilot) token bilgisi bildirmez.

### `coverage`

Değişen satırların test coverage'ı. Ayrıntılar ve örnek: [validators.md §2a](validators.md#2a-değişen-satırların-coverageı-coverage).

| Anahtar | Varsayılan | Açıklama |
|---|---|---|
| `command` | — | Raporu üreten komut (argv) |
| `report` | (zorunlu) | Rapor dosyası, köke göre |
| `format` | `auto` | `lcov`, `cobertura`, `jacoco` |
| `minimum` | `80` | Değişen satırlar için en düşük yüzde |
| `sources` | `[]` | Raporda hiç yoksa bulgu üretilecek dosyalar (glob) |
| `env` | `{}` | Komutun ek ortam değişkenleri |

### `architecture`

Katman ve bağımlılık kuralları (`rules`: `name`, `from`, `forbid`, `allow`, `message`). Ayrıntılar:
[validators.md §2b](validators.md#2b-mimari-uyum-architecture).

### `apiCompatibility`

API sözleşmelerinde geriye uyumluluk (`specs`, `allowMajorVersionBump`). Ayrıntılar:
[validators.md §2c](validators.md#2c-api-uyumluluğu-api-compat).

### `threatModel`

Hassas değişikliklerde threat model güncellemesi (`document`, `sensitivePaths`, `sensitivePatterns`).
Ayrıntılar: [validators.md §2d](validators.md#2d-threat-model-threat-model).

### `migrations`

Veritabanı migration güvenliği (`dialect`, `paths`, `disable`).
Ayrıntılar: [validators.md §2e](validators.md#2e-veritabanı-migrationları-migrations).

### `performance`

Performans bütçeleri ve referansa göre regresyon eşikleri (`command`, `report`, `baseline`, `metrics`).
Ayrıntılar: [validators.md §2f](validators.md#2f-performans-performance).

### `testRequirement`

Değişen kaynak dosyalar için test zorunluluğu (`sources`, `tests`).
Ayrıntılar: [validators.md §2g](validators.md#2g-test-zorunluluğu-test-required).

### `hotspots`

Production olaylarının kaynağı olan dosyalar testsiz değiştirilemez (`file`, `minIncidents`, `tests`).
Ayrıntılar: [validators.md §2i](validators.md#2i-production-hotspotları-hotspots) ve
[lifecycle.md](lifecycle.md#3-production-telemetrisinden-geri-besleme).

### `dependencies`

Agent'ın eklediği yeni bağımlılıkların kabul policy'si (`allow`, `deny`, `minAgeDays`, `registry`,
`typosquat`, `registries`). Ayrıntılar: [validators.md](validators.md#dependency-policy-yeni-bağımlılık-kabulü).

### `operations`

Runbook ve SLO kapsamı (`runbook`, `slo`).
Ayrıntılar: [validators.md §2h](validators.md#2h-operasyonel-hazırlık-operations).

### `exclusions`

Analiz ve gate dışında tutulacak glob'lar. Varsayılan: `**/generated/**`, `**/build/**`,
`**/dist/**`, `**/target/**`.

### `allowedAgents`

Oturum açabilecek agent adapter'ları (özel agent kaydı); `*` soneki joker karakterdir. Boşsa her agent
kabul edilir. Listede olmayan bir adapter için oturum açılmaz ve hook engeller.

```yaml
# kurum policy'si
policy:
  allowedAgents: [claude-code, "copilot-*", managed-runtime]
locked: [allowedAgents]
```

Control plane kullanılıyorsa liste oradaki agent kaydından gelir ([control-plane.md](control-plane.md#özel-agent-kaydı)).

### `trustedPluginKeys`

Doğrulayıcı plugin'lerini imzalayabilecek Ed25519 açık anahtarları (`ed25519:<hex>`). Boşsa hiçbir
plugin çalışmaz. Kurum policy'sinde kilitleyin. Ayrıntılar: [plugins.md](plugins.md).

### `allowedMcpServers`, `allowedModelEndpoints`

Agent'ların kullanabileceği MCP sunucuları ve kodun çağırabileceği LLM uç noktaları
(`agent-guard`). Kurum policy'sinde kilitleyin. Ayrıntılar:
[validators.md §3a](validators.md#3a-agent-koruması-agent-guard).

### `trustedAttestationKeys`

Artifact kanıtlarını imzalayabilecek Ed25519 açık anahtarları (`ed25519:<hex>`); `provenance verify`
ve `release check` bunlara güvenir. Kurum policy'sinde kilitleyin. Ayrıntılar: [lifecycle.md](lifecycle.md).

### `auditRetentionDays`

Yerel audit kayıtlarının saklanma süresi (gün, varsayılan 0 = süresiz). Daemon, süresi dolan
sonuçlanmış oturumları kararları, olayları ve analizleriyle günde bir siler. Kurum policy'sinde
kilitlenebilir. Ayrıntılar: [operations.md](operations.md).

### `runtimePermissions`

Managed Runtime'ın agent'a verdiği araç izinleri. Kurum policy'sinde `locked: [runtimePermissions]`
ile bütün blok kilitlenebilir.

```yaml
runtimePermissions:
  tools: [read_file, write_file, edit_file, list_dir, search, run_command]
  writePaths: ["src/**", "test/**"]        # varsayılan: "**"
  denyPaths: [".env", "**/.env.*", "**/*.pem"]   # okunamaz, yazılamaz (varsayılan: yaygın secret dosyaları)
  commands:                                 # run_command izin listesi (argv, kabuksuz)
    - [npm, test]
    - [cargo, test, "*"]                    # "*": ek argümanlara izin ver
  commandTimeoutSeconds: 300
```

- `commands` boşsa `run_command` aracı agent'a hiç sunulmaz.
- Komutlar kabuk olmadan, candidate kökünde ve temizlenmiş ortamla çalışır: yalnızca `PATH`, `HOME`,
  `LANG` ve `TMPDIR` geçer; API anahtarları ve token'lar komuta ulaşmaz.
- `denyPaths` ile eşleşen dosyalar `read_file` ve `search` ile okunamaz; içerikleri LLM'e gönderilmez.
- Komut izin listesi, izinli bir aracın kendi betiklerini (`npm test` → `package.json` scripts)
  sınırlamaz; betikleri değiştirmek bir yazma işlemidir ve gate'ten geçer.

## 4. Bulgu istisnaları (waiver)

Bir kuralın belirli yollarda bilinçli olarak kabul edildiği durumlar depo kökündeki
`.qualityagent-waivers.yaml` dosyasına yazılır:

```yaml
waivers:
  - id: W-2026-001
    rule: 'qa.weak-hash.*'          # kural kimliği ya da glob
    path: 'legacy/**'               # yol glob'u (varsayılan: **)
    reason: Checksum for a legacy protocol, not used for security
    approvedBy: security-team       # strict-enterprise'da zorunlu
    expires: '2027-01-31'           # o gün dahil; en fazla waiverMaxDays gün sonrası
```

```bash
qualityagent waiver add --rule 'qa.weak-hash.*' --file 'legacy/**' \
  --reason "..." --approved-by security-team --expires 2027-01-31
qualityagent waiver list
```

- **Waiver'lar taban commit'ten okunur** (IDE'de oturumun başlangıcı, CI'da birleşme tabanı).
  Agent'ın ya da PR'ın eklediği waiver kendi değişikliğini geçiremez; waiver code review'dan
  geçip hedef dala birleştikten sonra etkili olur. Onay, birleştirmedir.
- Engelleyen bulguların tamamı etkin waiver'larla karşılanıyorsa karar **`WAIVED`** olur:
  değişiklik aktarılır, karar ve waiver kimlikleri audit'e ayrı yazılır. Waiver kanıt eksikliğini
  (`UNKNOWN`) kapatmaz.
- Süresi dolan, policy sınırını aşan ya da hatalı kayıtlar etkisizdir; bulgu yeniden engeller.
  Dosya ayrıştırılamazsa hiçbir waiver uygulanmaz.

| `enforcement` ayarı | Varsayılan | Açıklama |
|---|---|---|
| `allowWaivers` | `true` | `false`: hiçbir waiver uygulanmaz (kurum katmanında kilitlenebilir) |
| `waiverMaxDays` | `90` (`strict-enterprise`: 30) | Bir waiver'ın en uzun geçerlilik süresi |
| `requireWaiverApprover` | `false` (`strict-enterprise`: `true`) | `approvedBy` zorunlu |
| `waiverApprovers` | `[]` | Waiver onaylayabilecek kişi ya da gruplar (glob, ör. `security-team`, `*@acme.com`). Boş değilse `approvedBy` bunlardan biri olmalı; değilse waiver geçersizdir. Kurum katmanında kilitlenmelidir |

> `approvedBy` dosyadaki bir metindir. Onayın gerçekten o kişiden geldiğini kanıtlayan, waiver'ın
> taban daldan okunmasıdır: `.qualityagent-waivers.yaml` dosyasını `CODEOWNERS` ile onaylayıcı
> gruba bağlayın ve dalı korumaya alın. Böylece listedeki bir onaylayıcının incelemesi olmadan waiver
> taban dala giremez.

## 5. Gate anahtarı (`gate.json`)

VS Code paneli tarafından yönetilir; elle de yazılabilir.

```json
{ "enabled": true, "agent": "claude" }
```

| Alan | Değerler | Etki |
|---|---|---|
| `enabled` | `true` · `false` | `false` iken hiçbir agent olayı gate'e girmez |
| `agent` | `copilot` · `claude` · `local-llm` | Yalnızca bu agent'ın adapter'ları gate'lenir |

Dosya yoksa gate tüm adapter'lar için açıktır. Ayrıntılar:
[integrations.md §7](integrations.md#7-gate-anahtarı-agent-seçimi-ve-onoff).

## 6. Daemon argümanları

| Argüman | Açıklama |
|---|---|
| `--provider auto\|sonar\|secrets\|sast\|pattern\|none` | Virgülle birden fazla verilebilir. `auto`: Sonar (config `sonar.provider: none` değilse) + yerleşik secret taraması + SAST (OpenGrep/Semgrep kuruluysa). `pattern`: demo/test provider'ı |
| `--sonar-ide-port N` | Köprü portunu sabitle |
| `--analysis-timeout S` | Analiz zaman aşımı |
| `--gateway-upstream URL` | LLM Gateway'i bu upstream ile aç |
| `--gateway-listen ADDR` | Gateway dinleme adresi |
| `--gateway-workspace DIR` | Başlık gelmezse kullanılacak çalışma alanı |
| `--gateway-key-env NAME` | Upstream API anahtarının adı |
| `--final-signal PROFILE` | Final sinyali profili |
| `--runtime-llm URL` / `--runtime-model NAME` | Managed Runtime'ın LLM'i |

## 7. VS Code ayarları

| Ayar | Varsayılan | Açıklama |
|---|---|---|
| `qualityagent.binaryPath` | `qualityagent` | Daemon/CLI ikilisinin yolu |
| `qualityagent.hookBinaryPath` | `qa-hook` | Hook ikilisinin yolu |
| `qualityagent.home` | `~/.qualityagent` | Durum dizini |
| `qualityagent.autoStartDaemon` | `true` | Daemon çalışmıyorsa başlat |
| `qualityagent.localLlm.url` | — | Local LLM seçiliyken upstream URL'si |
| `qualityagent.openCandidate` | `addToWorkspace` | Strict oturumda candidate'ın nasıl açılacağı |
| `qualityagent.announceFilesToSonar` | `true` | Sonar'ın tanımadığı dosyaları arka planda aç |
| `qualityagent.showIntermediateFindings` | `true` | Düzeltme sırasında bulguları editörde göster |

## 8. Ortam değişkenleri

| Değişken | Açıklama |
|---|---|
| `QUALITYAGENT_HOME` | `~/.qualityagent` yerine kullanılacak durum dizini |
| `QUALITYAGENT_ORG_POLICY` | Kurum policy dosyasının yolu (sistem yolundan önce gelir) |
| `VAULT_ADDR`, `VAULT_TOKEN`, `VAULT_NAMESPACE`, `QUALITYAGENT_VAULT_PATH` | Secret'ların HashiCorp Vault'tan okunması (bkz. [security.md §4.1](security.md#41-hashicorp-vault)) |
| `QA_SAST_BIN`, `QA_OSV_BIN`, `QA_OSV_ARGS`, `QA_TRIVY_BIN`, `QA_TRIVY_ARGS` | SAST, SCA ve container/IaC motorlarının yolu ve ek argümanları |
| `QUALITYAGENT_NO_AUTOSTART` | `qa-hook`'un daemon'ı otomatik başlatmasını kapatır |
| `SONARQUBE_TOKEN` | Connected mode token'ı (anahtar zincirinden de okunur) |
| `QUALITYAGENT_LLM_API_KEY` | Panelden girilen LLM API anahtarının adı |
