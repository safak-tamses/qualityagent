# İşletim: kurtarma, yükseltme, saklama süresi, ölçütler

Bu belge, QualityAgent'ı bir geliştirici makinesinde ve kurum sunucusunda çalıştıranlar içindir.

## 1. Veriler nerede durur

| Veri | Yer | Kim yazar |
|---|---|---|
| Audit kaydı (oturumlar, olaylar, analizler, kararlar) | `~/.qualityagent/qualityagent.db` (SQLite, WAL) | Yerel daemon |
| Candidate worktree'ler | `<repo>/.qualityagent/sessions/<id>/` | Yerel daemon |
| Gate anahtarı ve hook dosyaları | `<repo>/.qualityagent/gate.json`, agent hook dosyaları | `setup` |
| Paylaşılan ayar, waiver ve hotspot listesi | `<repo>/.qualityagent/*.yaml`, `hotspots.json` | Takım (commit edilir) |
| Merkezi kanıt, policy sürümleri, yönetim audit'i | Control plane veritabanı (SQLite ya da PostgreSQL) | Control plane |

`QUALITYAGENT_HOME` ile `~/.qualityagent` yerine başka bir dizin seçilebilir.

## 2. Kurtarma

**Daemon ya da makine çökerse:**

- Daemon yeniden başlarken sonuçlanmamış her oturumu `INTERRUPTED` yapar ve `SessionInterrupted`
  olayı yazar. Ana çalışma alanına doğrulanmamış değişiklik **aktarılmaz** (fail-closed).
- Candidate worktree silinmez. Agent'ın yaptığı iş orada kalır. İncelemek için
  `qualityagent session show <id>`; aktarmak için oturumu yeniden doğrulatın
  (`qualityagent validate <id>`, gate geçerse `promote`). İstenmiyorsa `qualityagent cleanup <id>`.
- Hook'lar daemon'a ulaşamadığında `~/.qualityagent/pending/` altına işaret bırakır. Daemon açılışta
  bunları işler, ilgili oturumu bulur ve durumunu günceller.
- `snapshot-revert` yalıtımında agent'ın ana ağaçta yaptığı değişiklik, kayıtlı snapshot'a göre geri
  alınabilir; daemon bunu kendiliğinden yapmaz, karar geliştiricinindir.

**Audit veritabanı bozulursa:** daemon başlamaz. Dosyayı kenara alın
(`mv qualityagent.db qualityagent.db.broken`) ve daemon'u başlatın. Boş bir şema oluşturulur. Devam
eden oturumların kaydı kaybolur; worktree'ler diskte kalır ve `cleanup` ya da `git worktree prune`
ile temizlenir.

**`qualityagent doctor`** kurulumu, hook'ları, doğrulayıcıları ve daemon erişimini kontrol eder;
sorun çıktığında ilk çalıştırılacak komuttur.

## 3. Yükseltme

**Yerel daemon ve CLI:**

1. Yeni sürümü kurun (paket yöneticisi, `.deb` ya da release arşivi; bkz. [getting-started.md](getting-started.md)).
2. Daemon'u yeniden başlatın (`qualityagent stop`, ardından `qualityagent serve` ya da IDE eklentisinin otomatik başlatması).
3. Audit şeması açılışta **ileri yönlü** taşınır (SQLite `user_version`). Taşıma geri alınamaz;
   eski sürüme dönmeden önce `qualityagent.db` dosyasının yedeğini alın:
   `sqlite3 ~/.qualityagent/qualityagent.db ".backup qa-backup.db"`.
4. Devam eden oturumlar yükseltme sırasında `INTERRUPTED` olur (bkz. §2). Yükseltmeyi agent turu yokken yapın.

Sözleşmeler sürümlüdür. Yeni alanlar `#[serde(default)]` ile eklenir; eski bir eklenti ya da hook
yeni daemon'la konuşabilir. Sözleşmeyi bozan değişiklik yeni bir sürüm adı alır
(`qualityagent-v1` → `v2`) ve CHANGELOG'da duyurulur. JSON şemaları `schemas/` altındadır.

**Kurum policy'si:** yeni sürümü control plane'e yükleyin ve önce canary takımlarına açın
([control-plane.md](control-plane.md) "Policy rollout"). Sorun çıkarsa `canary: null` ile geri dönün.

**Control plane:** şema açılışta `CREATE TABLE IF NOT EXISTS` ile oluşturulur; yeni tablolar eski
veriye dokunmaz. Yükseltmeden önce veritabanını yedekleyin (SQLite `.backup`, PostgreSQL `pg_dump`).
Birden çok örnekte önce bir örneği yükseltip `GET /v1/me` ve `GET /v1/dashboard` yanıtlarını kontrol edin.

## 4. Saklama süresi

**Yerel audit:** policy'de `auditRetentionDays` (kurum policy'sinde kilitlenebilir). Daemon açılışta
ve günde bir kez, süresi dolan **sonuçlanmış** oturumları kararları, olayları ve analizleriyle siler.
Devam eden oturumlara dokunmaz. `INTERRUPTED` oturumlar sonuçlanmış sayılır; kaydı silinse de
worktree'si diskte kalır (`git worktree prune` ile temizlenir). Elle çalıştırmak için:

```bash
qualityagent evidence prune              # policy'deki süre
qualityagent evidence prune --days 90
```

Saklama süresi dolmadan önce kanıt gerekiyorsa `qualityagent evidence export` ile dışa aktarın.

**Control plane:** `serve --retention-days N` (ya da `QUALITYAGENT_CP_RETENTION_DAYS`) günde bir kez
N günden eski oturum, karar ve production olaylarını siler. Yönetim audit kaydı ve policy sürümleri
silinmez. Tek seferlik: `qualityagent-control-plane prune --days N`.

Veri residency için control plane'i kurumun seçtiği bölgede çalıştırın. Yerel daemon kaynak kodu dışarı
göndermez; control plane'e yalnızca kanıt belgesi (sayılar, kural kimlikleri, dosya yolları) gider.

## 5. Ölçütler

`qualityagent metrics [--days N]` ve `GET /metrics` (daemon) şu ölçütleri verir:

| Ölçüt | Tanım |
|---|---|
| catch rate | FAIL kararlarının bütün kararlara oranı |
| auto-fix rate | FAIL alan oturumlardan insan müdahalesi olmadan PASS/WAIVED'a ulaşanlar |
| avg repair rounds | Otomatik düzeltilen oturumlarda PASS'e kadar FAIL turu |
| first-turn clean | İlk kararı PASS olan oturumların oranı |
| prompt to clean | Oturum açılışından ilk PASS/WAIVED kararına süre (medyan ve ortalama) |
| waiver rate | WAIVED kararların oranı |
| strict coverage | Strict modda yürütülen oturumların oranı |
| top blocking rules, UNKNOWN reasons | En sık engelleyen kurallar ve UNKNOWN nedenleri |
| validator latency | Doğrulayıcı başına p50 / p95 / max analiz süresi |

Control plane dashboard'u bunlara takım bazında production'a kaçan hata oranını (`escapeRate`)
ekler ([lifecycle.md](lifecycle.md)).

## 6. Bildirimler ve SIEM

Kurum ya da kullanıcı policy'sinde `notifications` hedefleri tanımlanır; depo konfigürasyonu hedef
ekleyemez. Kurum policy'sinde `notifications` kilitlenebilir.

```yaml
policy:
  notifications:
    - url: https://hooks.slack.com/services/…      # Slack, Teams, Mattermost gelen webhook'u
      format: slack
    - url: https://siem.acme.internal/qualityagent # genel JSON, HMAC imzalı
      events: ["quality-gate.*", remediation.limit-reached, candidate.promotion-overridden]
      secretEnv: QUALITYAGENT_WEBHOOK_SECRET
    - url: file:///var/log/qualityagent/events.jsonl  # JSON Lines; Splunk UF, Filebeat, Fluent Bit izler
      events: ["*"]
locked: [notifications]
```

- `events` boşsa varsayılan: `remediation.limit-reached` (agent düzeltemedi), `candidate.promotion-overridden`
  (doğrulanmamış değişiklik onaysız uygulandı), `quality-session.interrupted`, `quality-gate.waived`.
  Diğer türler: `quality-gate.blocked`, `quality-gate.passed`, `candidate.promoted`,
  `analysis.completed`… (`*` hepsi, `quality-gate.*` önek).
- JSON gövdesi `qualityagent-event/v1` zarfıdır: `type`, `eventId`, `occurredAt`, `sessionId`, `host`,
  `payload`. Kaynak kod içermez.
- `secretEnv` verilirse gövde HMAC-SHA256 ile imzalanır: `X-QualityAgent-Signature: sha256=<hex>`.
- Gönderim arka planda, 5 saniye zaman aşımıyla ve tek denemedir; başarısızlık olay işlemeyi
  etkilemez, daemon günlüğüne (adres gizlenerek) yazılır. Kayıpsız akış gerekiyorsa `file://`
  hedefini SIEM ajanıyla kullanın.

Control plane yönetim kayıtları: `GET /v1/audit?since=<seq>` ([control-plane.md](control-plane.md#api)).


## 7. Destek paketi

```bash
qualityagent doctor --bundle                    # ./qualityagent-support-<zaman>.json
qualityagent doctor --bundle /tmp/support.json .
```

Paket düz JSON'dur ve şunları içerir: sürüm, işletim sistemi, `doctor` kontrolleri, etkin policy, son
7 günün en fazla 50 gate kararı (oturum, sonuç, kural kimlikleri, gerekçe) ve `daemon.log`'un son
300 satırı. Kaynak kod, prompt ve bulgu mesajı içermez. Token biçimleri (`qacp_`, `sqp_`, `ghp_`,
`xox…`, `sk-`, `AKIA…`, `token=`/`password=`/`Bearer` değerleri), URL yolları ve kullanıcının ev
dizini maskelenir. Göndermeden önce dosyayı okuyun.

## 8. Policy önerileri (`policy suggest`)

```bash
qualityagent policy suggest --days 30
```

Audit kayıtlarından ve waiver dosyasından öneri üretir; hiçbir şeyi değiştirmez. Öneriyi uygulamak
yine code review'dan geçen bir waiver ya da policy değişikliğidir.

| Tür | Sinyal | Öneri |
|---|---|---|
| `waiver-unused` | Etkin waiver dönem içinde hiçbir karara uymadı | Kaldır (ölü istisna) |
| `waiver-expiring` | Kullanılan waiver 14 gün içinde bitiyor | Bulguları kampanyayla düzelt ya da onaylı yenile |
| `waiver-recurring` | Bir waiver 5+ oturumu geçirdi ya da aynı kurala 2+ waiver var | Kod tabanı kararı: düzelt ya da `reportOnly` |
| `report-only-ready` | 10+ turda `reportOnly` kuralları hiç engellemezdi | Zorlamaya geç |
| `report-only-backlog` | `reportOnly` kuralı engellerdi | Zorlamadan önce kampanyayla temizle |
| `agent-cannot-fix` | 2+ oturum bu kural açıkken PASS'e ulaşmadan bitti | Kurala özel düzeltme rehberi yaz ya da kuralı incele |

