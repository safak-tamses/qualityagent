# Control plane

`qualityagent-control-plane`, birden çok takım ve depo için QualityAgent'ı tek yerden yönetir:

- **Kiracılar ve takımlar.** Kurum (kiracı) başına yönetici token'ı, takım başına takım token'ları.
  Token'ların yalnızca SHA-256 özeti saklanır. Her sorgu kiracıyla sınırlıdır.
- **Kanıt toplama.** Takımlar `qualityagent cp push` ile [kanıt belgelerini](security.md#compliance-kanıt-paketi)
  gönderir. Özeti tutmayan belge reddedilir. Aynı belge tekrar gönderilirse kayıtlar çoğalmaz.
- **Trend dashboard'u ve web console.** Takım başına oturumlar, yakalama ve otomatik düzeltme oranı,
  ortalama düzeltme turu, haftalık karar dağılımı ve en sık engelleyen kurallar.
- **Policy rollout.** Kurum policy'si sürümlenir. Kararlı sürüm, canary sürüm, canary takımlar ve
  depo yüzdesi tanımlanır. Daemon `qualityagent cp pull-policy` ile kendi sürümünü alır.
- **Özel agent kaydı.** Onaylı adapter listesi, servis edilen policy'ye kilitli `allowedAgents`
  olarak girer. Listede olmayan agent oturum açamaz.
- **Audit.** Token, policy, rollout, agent ve kanıt işlemleri control plane'in kendi kaydına yazılır.

```mermaid
flowchart LR
  subgraph dev["Geliştirici makineleri ve CI"]
    D1["qualityagent<br/>(takım A)"]
    D2["qualityagent<br/>(takım B)"]
  end
  subgraph cp["qualityagent-control-plane"]
    API["/v1 API"]
    DB[("SQLite")]
    UI["Web console"]
  end
  D1 -- "cp push (kanıt)" --> API
  D2 -- "cp push (kanıt)" --> API
  API -- "cp pull-policy<br/>(rollout + allowedAgents)" --> D1
  API -- "cp pull-policy" --> D2
  API --- DB
  UI --> API
```

## Kurulum

```bash
cargo build --release -p qa-control-plane
export QUALITYAGENT_CP_DB=/var/lib/qualityagent/cp.db

qualityagent-control-plane create-tenant acme        # yönetici token'ını bir kez yazar
qualityagent-control-plane serve --listen 127.0.0.1:8787
```

Sunucu yalnızca HTTP dinler. TLS'i önündeki ters vekil (nginx, Caddy, bulut yük dengeleyici)
sonlandırmalıdır. İstemciler `https://` dışındaki adresleri reddeder; `http://` yalnızca
`localhost` için kabul edilir.

Web console kök adreste açılır (`https://cp.example.com/`). Token yalnızca o tarayıcı sekmesinde
tutulur (`sessionStorage`).

## Takımlar

```bash
# yönetici: takım token'ı ver
curl -X POST -H "Authorization: Bearer $ADMIN" https://cp.example.com/v1/teams/payments/tokens

# takım makinesinde ya da CI'da
export QUALITYAGENT_CP_URL=https://cp.example.com
export QUALITYAGENT_CP_TOKEN=qacp_...          # ya da anahtar zinciri / vault:secret/qa#cp-token
qualityagent cp push --days 30                  # kanıtı gönder
qualityagent cp pull-policy .                   # bu depo için policy'yi kur
```

Kanıt göndermeyi zamanlanmış bir işe bağlayın (ör. günlük cron ya da CI'da her merge'den sonra).
Token iptali: `DELETE /v1/teams/{team}/tokens`.

Gönderilen kanıtta depo yolunun yalnızca son parçası (depo adı) saklanır; makine yolları control
plane'e taşınmaz. Kanıt belgesinde kaynak kod yoktur. Gönderilenler karar sonuçları, gerekçeler ve
engelleyen bulguların kural, yol ve satır bilgisidir.

## Policy rollout

```bash
curl -X POST -H "Authorization: Bearer $ADMIN" --data-binary @acme-policy.yaml https://cp.example.com/v1/policies   # → {"version": 3}
curl -X PUT  -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
     -d '{"stable": 2, "canary": 3, "percent": 10, "teams": ["platform"]}' https://cp.example.com/v1/rollout
```

- `platform` takımı ve depoların yaklaşık %10'u 3. sürümü, diğerleri 2. sürümü alır.
- Kova, kiracı ve depo adının SHA-256'sından hesaplanır. Aynı depo her zaman aynı kovadadır;
  yüzde artırıldığında daha önce canary alan depolar canary'de kalır.
- Yükseltmek için `stable` değerini canary sürümüne eşitleyin ve `canary` alanını `null` yapın.
- Policy metni [kurum policy'si](configuration.md) biçimindedir ve yüklenirken doğrulanır.
  `pull-policy` indirilen metni `x-policy-sha256` başlığıyla doğrular.

## Özel agent kaydı

```bash
curl -X PUT -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' \
     -d '{"claude-code": "security review 2026-11", "copilot-*": null}' https://cp.example.com/v1/agents
```

Liste servis edilen policy'ye `policy.allowedAgents` olarak eklenir ve kilitlenir. Daemon, listede
olmayan bir adapter için oturum açmaz. Bu durumda hook engeller (fail-closed). `*` soneki
joker karakterdir. Liste boşsa her agent kabul edilir.

`allowedAgents` kontrol planı olmadan da kullanılabilir: kurum policy dosyasına yazıp
`locked` listesine ekleyin.

## SSO (OIDC)

Yöneticiler kurumun kimlik sağlayıcısıyla (Okta, Entra ID, Google Workspace, Keycloak…) girer. IdP'de
bir **public / SPA** uygulaması kaydedin: redirect URI control plane'in kök adresi (`https://qacp.acme.internal/`),
akış Authorization Code + PKCE, kapsam `openid email profile`. Sonra bağlamayı yönetici token'ıyla
tanımlayın:

```bash
curl -X PUT https://qacp.acme.internal/v1/sso -H "Authorization: Bearer $ADMIN" -H 'Content-Type: application/json' -d '{
  "issuer": "https://acme.okta.com",
  "clientId": "0oa1b2c3",
  "adminDomains": ["acme.com"],
  "adminGroups": ["qa-admins"],
  "adminEmails": ["sec-lead@acme.com"]
}'
```

- Konsolda kiracı adını yazıp **Sign in with SSO**'ya basılır; ID token tarayıcı sekmesinde tutulur ve
  API'ye Bearer olarak gönderilir. Aynı token betiklerden de kullanılabilir.
- Doğrulama: `iss` ve `aud` bağlamayla eşleşmeli, imza issuer'ın JWKS anahtarıyla (RS256 / ES256)
  doğrulanmalı, `exp`/`nbf` geçerli olmalı (60 sn tolerans). `alg: none` ve HMAC reddedilir. JWKS 1 saat
  önbelleklenir; bilinmeyen `kid` bir kez yeniden çekilir.
- Yönetici sayılmak için `email_verified` yanlış olmamalı ve e-posta / alan adı / grup kurallarından
  biri sağlanmalıdır. Grup claim'i `groupsClaim` ile değiştirilebilir (varsayılan `groups`).
- SSO ile yapılan işlemler audit'e `sso:<e-posta>` olarak yazılır.
- Yönetici token'ları acil durum erişimi olarak çalışmaya devam eder; takımların daemon'ları takım
  token'ı kullanır. Bağlamayı kaldırmak: `DELETE /v1/sso`.

## API

| Yöntem ve yol | Token | Açıklama |
|---|---|---|
| `GET /v1/health` | — | Sürüm |
| `GET /v1/me` | herhangi | Kiracı, takım, yönetici mi |
| `POST /v1/evidence` | takım | `qualityagent evidence export` belgesi |
| `GET /v1/policy?repo=` | herhangi | Rollout'un seçtiği policy (YAML); `x-policy-version`, `x-policy-sha256` |
| `GET /v1/dashboard?days=` | herhangi | Takım trendleri (yönetici: bütün takımlar): oturum, yakalama, otomatik düzeltme, production olayları ve gate'ten kaçan hatalar (`escapedDefects`, `escapeRate`, `escapedByAgent`; [lifecycle.md](lifecycle.md#3-production-telemetrisinden-geri-besleme)) |
| `GET /v1/teams` | yönetici | Takımlar |
| `POST`/`DELETE /v1/teams/{team}/tokens` | yönetici | Token ver / takımın token'larını iptal et |
| `GET`/`POST /v1/policies` | yönetici | Sürümler / yeni sürüm (gövde: YAML) |
| `GET`/`PUT /v1/rollout` | yönetici | `{stable, canary, percent, teams}` |
| `GET`/`PUT /v1/agents` | yönetici (`GET`: herhangi) | `{adapter: not}` |
| `GET` / `PUT` / `DELETE /v1/sso` | yönetici | Kiracının OIDC bağlaması |
| `GET /v1/sso/login?tenant=<ad>` | — | Konsol girişi için issuer, client id ve uç noktalar (secret içermez) |
| `GET /v1/audit` | yönetici | Son 200 yönetim kaydı; `?since=<seq>` ile o kayıttan sonrakiler eskiden yeniye (en çok 1000; SIEM toplayıcısı kaldığı yerden devam eder) |

## Depolama

`--db` (ya da `QUALITYAGENT_CP_DB`) bir dosya yoluysa SQLite, `postgres://` adresiyse PostgreSQL
kullanılır. Şema açılışta oluşturulur. İki depo aynı SQL'i çalıştırır ve aynı test senaryosundan
geçer.

| | SQLite (varsayılan) | PostgreSQL |
|---|---|---|
| Ne zaman | Tek sunucu | Birden çok sunucu, yüksek erişilebilirlik, kurum yedekleme düzeni |
| Ayar | `--db /var/lib/qualityagent/cp.db` | `--db postgres://qa@db.internal:5432/qualityagent` |
| Yedek | `sqlite3 cp.db ".backup cp-backup.db"` | `pg_dump` / kurumun PITR düzeni |

PostgreSQL bağlantısında TLS yerleşik değildir: `sslmode=require` reddedilir. Bağlantıyı yerel
socket, TLS sonlandıran bir sidecar (ör. Cloud SQL Auth Proxy, pgbouncer) ya da özel ağ üzerinden
kurun. Parola adreste yer alıyorsa adresi ortam değişkeniyle ya da secret yöneticisiyle verin.

Zamanlar sabit genişlikli UTC olarak saklanır (`2026-12-13T09:05:01.500000000Z`); sorgular onları
metin olarak sıralar.

Saklama süresi: `serve --retention-days N` (ya da `QUALITYAGENT_CP_RETENTION_DAYS`) N günden eski
oturum, karar ve production olaylarını günde bir siler; yönetim audit kaydı ve policy sürümleri
korunur. Tek seferlik: `qualityagent-control-plane prune --days N`. Yedek, yükseltme ve kurtarma:
[operations.md](operations.md).

PostgreSQL senaryo testi: `QUALITYAGENT_CP_TEST_POSTGRES=postgres://… cargo test -p qa-control-plane`.
