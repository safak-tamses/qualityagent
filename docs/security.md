# Güvenlik modeli

> QualityAgent bir güvenlik kontrolüdür; kendisi de bir saldırı yüzeyidir. Bu belge güven
> sınırlarını, tehditleri ve bunlara karşı alınan önlemleri anlatır.

**İçindekiler**

1. [Güvenlik hedefleri](#1-güvenlik-hedefleri)
2. [Güven sınırları](#2-güven-sınırları)
3. [Tehdit modeli](#3-tehdit-modeli)
4. [Gizli değer yönetimi](#4-gizli-değer-yönetimi)
5. [Fail-closed tasarım](#5-fail-closed-tasarım)
6. [Veri akışı ve gizlilik](#6-veri-akışı-ve-gizlilik)
7. [Bilinen sınırlar](#7-bilinen-sınırlar)
8. [Güvenlik açığı bildirimi](#8-güvenlik-açığı-bildirimi)

---

## 1. Güvenlik hedefleri

| # | Hedef |
|---|---|
| G1 | Doğrulanmamış AI değişikliği, kullanıcının bilinçli ve kayıtlı bir override'ı olmadan ana kod tabanında kalıcı olmaz. |
| G2 | Coding agent, kapının kararını etkileyemez: kural bastıramaz, analizi atlatamaz, kendi kodunu onaylayamaz. |
| G3 | Aynı makinedeki başka kullanıcılar ya da tarayıcıdaki sayfalar Core API'sini kullanamaz. |
| G4 | Token'lar ve API anahtarları diske, config dosyalarına ya da komut satırı argümanlarına yazılmaz. |
| G5 | Kullanıcının kendi değişiklikleri hiçbir koşulda QualityAgent tarafından silinmez. |
| G6 | Kaynak kod geliştirici makinesinden çıkmaz (Local mod). |

## 2. Güven sınırları

```mermaid
flowchart TB
    subgraph untrusted["Güvenilmeyen"]
        agent["AI coding agent<br/>ve ürettiği kod"]
        llm["LLM cevapları"]
        web["Tarayıcı / diğer süreçler"]
    end
    subgraph semi["Kısmen güvenilen"]
        hookbin["qa-hook<br/>(agent'ın başlattığı süreç)"]
        ideext["IDE eklentileri"]
    end
    subgraph trusted["Güvenilen (Core)"]
        api["/v1 API<br/>127.0.0.1 + token"]
        orch["Orchestrator · Gate"]
        db[("SQLite audit")]
    end
    subgraph analyzers["Bağımsız analiz"]
        sonar["SonarQube for IDE"]
    end

    agent -- "hook JSON" --> hookbin
    hookbin -- "token ile" --> api
    ideext -- "token ile" --> api
    web -. "token yok → 401" .-> api
    llm -- "gateway üzerinden" --> orch
    api --> orch --> db
    orch --> sonar
```

- **Agent ve ürettiği kod güvenilmez.** Kararlar yalnızca bağımsız analiz çıktısına dayanır.
  Agent'ın mesajları, açıklamaları ve "düzelttim" beyanı karar girdisi değildir.
- **LLM cevapları güvenilmez.** Gateway cevapları yalnızca iletir ya da tutar; içeriklerine göre
  karar vermez.
- **Core API yalnızca token sahibi yerel istemcilere açıktır.**

## 3. Tehdit modeli

STRIDE sınıflarına göre başlıca tehditler:

| # | Tehdit | Sınıf | Önlem |
|---|---|---|---|
| T1 | Agent `// NOSONAR` ya da kural kapatma ile bulguyu gizler | Tampering | Görev kısıtları bastırmayı yasaklar; analiz her turda baştan yapılır; kural seti agent'ın erişimi dışında (IDE / sunucu) |
| T2 | Agent, analiz edilen dosyayı analizden sonra değiştirir | Tampering | Analiz öncesi/sonrası içerik hash'i; fark varsa `UNKNOWN` |
| T3 | IDE kaydedilmemiş bir buffer'ı analiz eder, diskteki kod farklıdır | Tampering | Disk/buffer senkron onayı; onay yoksa `UNKNOWN` |
| T4 | Strict modda agent candidate dışına yazar | Elevation | `PreToolUse` ile worktree dışına yazma reddedilir; Managed Runtime araçları sandbox'lı (`..`, mutlak yol, `.git`, symlink engelli) |
| T5 | Yerel bir süreç ya da web sayfası Core API'sini çağırır | Spoofing | Yalnızca `127.0.0.1`; 256 bit rastgele token; sabit zamanlı karşılaştırma ([ADR-0002](adr/0002-loopback-http-token.md)) |
| T6 | Token ya da API anahtarı sızar | Information disclosure | `runtime.json` 0600; anahtarlar OS anahtar zincirinde; stdin ile yazılır, argüman olarak verilmez |
| T7 | Core çöker ve doğrulanmamış değişiklik PASS gibi kalır | Repudiation / Tampering | Yarım oturumlar `INTERRUPTED`; promote yok; `pending` işaretleri |
| T8 | Analiz aracı erişilemez ve sistem "hata yok" sanır | Tampering | Fail-closed: sağlıksız provider, eksik analiz, tanınmayan çıktı → `UNKNOWN` |
| T9 | Revert, kullanıcının elle yaptığı değişikliği siler | Tampering | Çakışan dosyalarda otomatik revert yok → `CONFLICTED`; snapshot kullanıcının önceki değişikliklerini içerir |
| T10 | Agent, kapıyı sonsuz döngüye sokarak kaynak tüketir | Denial of service | `maxRepairLoops`, `noProgressThreshold`, sınırlı bekleme sayısı, analiz zaman aşımı |
| T11 | Kim neyi override etti bilinmez | Repudiation | Override yalnızca policy izin verirse ve gerekçeyle; audit'e yazılır |
| T12 | Kötü niyetli prompt, agent'a hook dosyalarını değiştirtir | Tampering | Hook dosyaları `info/exclude` ile promote diff'i dışında; kontrol Core tarafında da yapılır (gate anahtarı dahil) |
| T13 | Agent ya da PR, `.qualityagent/config.yaml`'ı değiştirerek kendi gate'ini gevşetir (doğrulayıcı kaldırır, `exclusions: ['**']`) | Tampering | IDE'de konfigürasyon oturum başında sabitlenir; CI'da birleşme tabanından okunur ([configuration.md](configuration.md#22-depo-konfigürasyonu-agenttan-korunur)) |
| T14 | Agent, kendi bulgusu için waiver yazar | Tampering / Elevation | Waiver'lar taban commit'ten okunur; etkili olması için review'dan geçip birleşmesi gerekir; süreli ve policy sınırlı |
| T15 | Depo ya da kullanıcı, kurumun zorunlu kıldığı kontrolü kapatır | Elevation | Kurum policy'si kilitli alanlarla en üst katman; MDM ile yönetici yazabilen sistem yolundan dağıtılır; geçersizse daemon başlamaz |
| T16 | Managed Runtime agent'ı secret dosyasını LLM'e okur ya da keyfi komut çalıştırır | Information disclosure / Elevation | `runtimePermissions`: secret yolları okunamaz, komutlar argv izin listesiyle, kabuksuz ve temiz ortamla çalışır; reddedilen çağrılar audit'e yazılır; blok kurum policy'sinde kilitlenebilir |

## 4. Gizli değer yönetimi

| Değer | Saklama | Okuma |
|---|---|---|
| Core API token'ı | `~/.qualityagent/runtime.json` (0600), her açılışta yeni | Yerel istemciler |
| `SONARQUBE_TOKEN` (connected mode) | OS anahtar zinciri, servis `qualityagent` | `qa_ipc::secret`: önce ortam değişkeni, sonra anahtar zinciri |
| LLM API anahtarı | OS anahtar zinciri (`QUALITYAGENT_LLM_API_KEY` ya da `--gateway-key-env`) | Gateway ve Managed Runtime |

```bash
qualityagent secret set SONARQUBE_TOKEN     # değer stdin'den okunur
```

- macOS: Keychain (`security`). Linux: Secret Service (`secret-tool`). Windows: Credential Manager
  (genel kimlik bilgisi `qualityagent:<AD>`; PowerShell üzerinden `advapi32` `CredRead`/`CredWrite`).
- Değer hiçbir platformda komut satırı argümanı olarak geçmez; araçlara stdin'den verilir.
- Config dosyaları değerin kendisini değil, yalnızca okunacağı değişkenin **adını** taşır.

### 4.1 HashiCorp Vault

Kurum secret'ları Vault'ta tutuyorsa iki yol vardır:

```bash
# 1. Referans: değişkenin değeri bir Vault adresidir
export SONARQUBE_TOKEN="vault:secret/data/qualityagent#sonar"

# 2. Varsayılan yol: ortamda ve anahtar zincirinde olmayan değer bu yoldaki aynı adlı alandan okunur
export QUALITYAGENT_VAULT_PATH=secret/data/qualityagent    # alanlar: SONARQUBE_TOKEN, QUALITYAGENT_LLM_API_KEY…
```

- Adres `VAULT_ADDR`; token `VAULT_TOKEN` ya da Vault CLI'ın `~/.vault-token` dosyası; isteğe bağlı
  `VAULT_NAMESPACE`. KV v2 ve KV v1 okunur.
- Okuma sırası: ortam değişkeni (Vault referansı ise çözülür) → OS anahtar zinciri → `QUALITYAGENT_VAULT_PATH`.
- Değerler yalnızca süreç belleğinde önbelleğe alınır; diske, loga ya da komut satırına yazılmaz.
  Vault hatası (ör. 403) değeri boş saymaz, hatayı bildirir; secret'a bağlı provider UNKNOWN olur.
- `qualityagent doctor`, `QUALITYAGENT_VAULT_PATH` tanımlıysa yolun okunabildiğini doğrular.

## 5. Fail-closed tasarım

Bir kalite kapısının en tehlikeli hatası, kanıt yokken "geçti" demesidir. QualityAgent'ta bu
durumların hepsi `UNKNOWN` üretir ve promotion'ı engeller:

- Provider yok, sağlıksız ya da zaman aşımına uğradı
- Analiz tamamlanmadı ya da çıktı tanınmadı
- Bir dosya analiz edilmedi (`skipped_files`)
- Analiz sırasında dosya değişti
- Kaydedilmemiş ya da diskten farklı buffer var
- Assurance seviyesi policy'nin istediğinin altında
- Baseline alınamadı (`BLOCK_UNTIL_BASELINE`)

Tek bilinçli fail-open noktası hook'un Core'a ulaşamadığı durumdur: agent'ı kilitlememek için
durmasına izin verilir, ama oturum `INTERRUPTED` olarak işaretlenir ve promote edilmez.
Gerekçe: [ADR-0004](adr/0004-fail-closed-gate-and-baseline.md).

## 6. Veri akışı ve gizlilik

```mermaid
flowchart LR
    code["Kaynak kod"] --> core["QualityAgent Core<br/>(yerel)"]
    core --> sl["SonarQube for IDE<br/>(yerel)"]
    sl -. "yalnızca connected mode:<br/>kural seti ve issue durumu" .-> sq["SonarQube Server / Cloud"]
    core -- "yalnızca LLM Gateway / Managed Runtime" --> llm["Kurumun seçtiği LLM"]
    core --> db[("Yerel SQLite")]
```

- QualityAgent kendi başına hiçbir veriyi dışarı göndermez; telemetri yoktur.
- Kod, yalnızca kurumun zaten kullandığı LLM'e (gateway üzerinden) ve SonarQube'a (connected
  mode seçildiyse) gider.
- Audit veritabanı yereldir. Hook adapter'ları prompt'un tam metnini değil, SHA-256 hash'ini
  kaydeder (`coding-agent.prompt-submitted` → `promptHash`). Managed Runtime ise kendi konuşma
  dökümünü oturum dizinine (`transcript.json`) yazar.

## 7. Bilinen sınırlar

| Sınır | Etki | Plan |
|---|---|---|
| Gate yalnızca doğrulayıcıların raporladığını görür | Yerel IDE analizi bazı taint/injection kurallarını (ör. JS SQL injection) raporlamaz. SAST provider'ı (OpenGrep/Semgrep) kuruluysa bu sınıf yakalanır; kurulu değilse ve policy `sast`'ı zorunlu tutmuyorsa gate yalnızca Sonar ve secret taramasına dayanır | `strict-enterprise` profili `sast`'ı zorunlu tutar (motor yoksa `UNKNOWN`); taint analizi için connected mode (Faz 4–5) |
| Secret taraması biçim ve entropi tabanlıdır | Bilinen biçimler (AWS, GitHub, Stripe, Slack, özel anahtar, JWT…) yüksek güvenle, adı kimlik bilgisi çağrıştıran atamalar orta güvenle yakalanır; kodlanmış/parçalanmış değerler kaçabilir | Doğrulanmış (canlı) secret kontrolü ve geçmiş taraması (Faz 5) |
| Assisted modda değişiklik geçici olarak ana çalışma alanındadır | Doğrulama sırasında kullanıcı kodu görür ve çalıştırabilir | Strict mod (worktree) desteklenen agent'larda tercih edilmeli |
| Hook'lar agent'ın kendi yapılandırma dosyalarındadır | Kullanıcı ya da agent hook'u kaldırabilir | CI/PR gate aynı doğrulamayı birleştirmeden önce tekrarlar ([ci.md](ci.md)); zorunlu hook doğrulaması enterprise policy ile (Faz 7) |
| VS Code agent hooks Preview durumdadır | Copilot davranışı sürümler arasında değişebilir | Yetenek doğrulaması; `doctor` kontrolleri |

## 8. Güvenlik açığı bildirimi

Güvenlik açıklarını herkese açık issue olarak değil, depo sahibine GitHub üzerinden özel
güvenlik bildirimi (**Security → Report a vulnerability**) ile iletin.

## Compliance kanıt paketi

```bash
qualityagent evidence export --days 90 --repo . -o evidence.json
qualityagent evidence verify evidence.json
```

Belge bir dönemdeki bütün agent oturumlarını ve gate kararlarını (sonuç, gerekçe, engelleyen
bulgular), etkin policy'yi ve kurum policy'sinin adını, sürümünü ve SHA-256'sını içerir. Üç kontrol
ifadesi kanıtıyla birlikte değerlendirilir:

| Kontrol | İfade | Kanıt |
|---|---|---|
| QA-1 | Agent'ın her değişikliği ana çalışma alanına geçmeden önce doğrulandı | Promote edilen her oturumun son kararı PASS ya da WAIVED; aksi oturumlar listelenir ve kontrol `violated` olur |
| QA-2 | Doğrulamadan geçmeyen değişiklik promote edilmedi | Karar sayıları ve sonuç dağılımı |
| QA-3 | İstisnalar açık, süreli ve taban sürümden okunan waiver'lardı | WAIVED ile promote edilen oturumlar |

Kontroller `frameworks` alanında denetim çerçevelerine eşlenir. Bu eşleme denetçinin değerlendirmesine
girdidir, uyumluluk beyanı değildir:

| Çerçeve | Madde | Kontroller |
|---|---|---|
| SOC 2 (2017 TSC) | CC8.1 değişiklik yönetimi | QA-1, QA-2, QA-3 |
| SOC 2 (2017 TSC) | CC7.1 zafiyet tespiti | QA-2 |
| ISO/IEC 27001:2022 | A.8.25 güvenli geliştirme yaşam döngüsü | QA-1, QA-2 |
| ISO/IEC 27001:2022 | A.8.28 güvenli kodlama | QA-2 |
| ISO/IEC 27001:2022 | A.8.29 geliştirme ve kabulde güvenlik testi | QA-1, QA-2 |
| ISO/IEC 27001:2022 | A.8.32 değişiklik yönetimi | QA-1, QA-3 |
| NIST SSDF (SP 800-218) | PW.7 / PW.8 | QA-1, QA-2 |
| EU AI Act / ISO/IEC 42001 | insan gözetimi, kayıt tutma | QA-1, QA-3 |

Engelleyen her bulgu CWE'si ve OWASP Top 10 (2021) ya da OWASP LLM Top 10 (2025) kategorisiyle
etiketlenir (`cwe`, `owasp`, `owaspLlm`). `securityFindings` CWE ve OWASP kategorisine göre sayıları
verir. Eşleme deterministik bir tablodur (`qa-findings/src/compliance.rs`); SAST kuralının kendi CWE
alanı varsa o kullanılır. Aynı etiketler `qualityagent ci --sarif` çıktısındaki kurallara da
`security` ve `external/cwe/cwe-N` olarak eklenir; GitHub code scanning bunlarla filtreler.

- **Bütünlük:** içeriğin kanonik JSON'unun (sıralı anahtarlar) SHA-256 özeti. `QUALITYAGENT_EVIDENCE_KEY`
  secret'ı varsa (ortam, anahtar zinciri ya da Vault) HMAC-SHA256 ile de imzalanır. `verify` her iki
  değeri yeniden hesaplar; tek bir alanın değişmesi doğrulamayı bozar.
- Özet tek başına değişikliği değil yalnızca bozulmayı gösterir: belgeyi değiştiren biri özeti de
  yeniden hesaplayabilir. Denetim için HMAC anahtarını yalnızca kanıtı üreten sistemde ve denetçide
  tutun ya da belgeyi değiştirilemez bir depoya (WORM) yazın.

