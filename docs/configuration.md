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

```yaml
# Örnek: kurum, policy ve minimum güvenceyi kilitler; depo bunları gevşetemez.
name: enterprise
overrides:
  newIssuePolicy: ZERO_NEW_ISSUES
  minimumAssurance: IDE_CONNECTED
  allowUnverifiedOverride: false
locked: [newIssuePolicy, minimumAssurance, allowUnverifiedOverride]
```

MVP'de `user` ve `repository` katmanları dosyalardan okunur. `enterprise` ve `team` katmanları
için çözümleme ve kilit mekanizması hazırdır (`Orchestrator::with_org_layers`); merkezi dağıtımı
Faz 7'de gelecek.

## 3. Ayar başvurusu

### `enforcement`

| Ayar | Varsayılan | Değerler | Açıklama |
|---|---|---|---|
| `mode` | `strict` | `advisory` · `assisted` · `strict` | İstenen mod. Etkin mod adapter yeteneklerine göre düşebilir ([integrations.md](integrations.md#1-enforcement-modları)) |
| `policy` | `ZERO_NEW_ISSUES` | `ZERO_NEW_ISSUES` · `ZERO_ISSUES_IN_TOUCHED_FILES` | Hangi bulguların engelleyeceği |
| `maxRepairLoops` | `5` | `0..20` | Agent'a verilecek en fazla düzeltme turu |
| `noProgressThreshold` | `2` | sayı | Aynı bulgu kümesi bu kadar tur değişmezse döngü durur |
| `allowUnverifiedOverride` | `false` | bool | BLOCK olmuş değişikliğin gerekçeyle uygulanmasına izin ver (audit'e yazılır) |
| `blockingSeverity` | *(boş: hepsi)* | `info` · `minor` · `major` · `critical` · `blocker` | Bu seviyenin altındaki yeni bulgular engellemez |
| `requiredProviders` | `[]` | provider kimlikleri | Bu provider'lar sağlıklı değilse sonuç `UNKNOWN` |
| `gateTimeoutSeconds` | `300` | saniye | Gate'in bir doğrulama için bekleyeceği en uzun süre |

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

### `exclusions`

Analiz ve gate dışında tutulacak glob'lar. Varsayılan: `**/generated/**`, `**/build/**`,
`**/dist/**`, `**/target/**`.

## 4. Gate anahtarı (`gate.json`)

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

## 5. Daemon argümanları

| Argüman | Açıklama |
|---|---|
| `--provider auto\|sonar\|pattern\|none` | `auto`: config'e göre Sonar; `pattern`: Sonar'sız demo/test provider'ı |
| `--sonar-ide-port N` | Köprü portunu sabitle |
| `--analysis-timeout S` | Analiz zaman aşımı |
| `--gateway-upstream URL` | LLM Gateway'i bu upstream ile aç |
| `--gateway-listen ADDR` | Gateway dinleme adresi |
| `--gateway-workspace DIR` | Başlık gelmezse kullanılacak çalışma alanı |
| `--gateway-key-env NAME` | Upstream API anahtarının adı |
| `--final-signal PROFILE` | Final sinyali profili |
| `--runtime-llm URL` / `--runtime-model NAME` | Managed Runtime'ın LLM'i |

## 6. VS Code ayarları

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

## 7. Ortam değişkenleri

| Değişken | Açıklama |
|---|---|
| `QUALITYAGENT_HOME` | `~/.qualityagent` yerine kullanılacak durum dizini |
| `QUALITYAGENT_NO_AUTOSTART` | `qa-hook`'un daemon'ı otomatik başlatmasını kapatır |
| `SONARQUBE_TOKEN` | Connected mode token'ı (anahtar zincirinden de okunur) |
| `QUALITYAGENT_LLM_API_KEY` | Panelden girilen LLM API anahtarının adı |
