# Doğrulayıcı plugin'leri

Bir plugin, [`qualityagent-provider/v1`](validators.md#2-harici-doğrulayıcı-sözleşmesi-qualityagent-v1)
sözleşmesini konuşan bir programdır. Yanında bir manifest ve imza bulunur. Kurum yalnızca
güvendiği anahtarlarla imzalanmış plugin'leri çalıştırır. Plugin, manifest'te istediği izinlerle
bir sandbox içinde çalışır.

```text
acme-timers/
  qualityagent-plugin.json   ad, sürüm, komut, izinler, her dosyanın SHA-256'sı
  qualityagent-plugin.sig    manifest'in Ed25519 imzası
  bin/scan
```

```json
{
  "name": "acme-timers",
  "version": "1.2.0",
  "protocol": "qualityagent-provider/v1",
  "description": "string timers",
  "command": ["./bin/scan"],
  "permissions": { "network": false, "writePaths": [], "env": ["ACME_TOKEN"] }
}
```

## Yayıncı

```bash
qualityagent plugin keygen --out acme-plugins.key     # açık anahtarı yazar; özel anahtarı saklayın
qualityagent plugin sign acme-timers --key acme-plugins.key
qualityagent plugin test acme-timers                  # uyumluluk test seti
qualityagent plugin pack acme-timers -o acme-timers-1.2.0.qaplugin.json --trust ed25519:…
```

`sign` dizindeki bütün dosyaların özetini manifest'e yazar ve manifest'i imzalar. Herhangi bir
dosya, izin ya da komut değişirse imza geçersiz olur.

`pack`, dağıtım için tek dosyalık bir paket ve registry girdisi üretir.

## Kurum

```yaml
# kurum policy'si
policy:
  trustedPluginKeys: ["ed25519:761c25dd…"]
locked: [trustedPluginKeys]
```

```bash
qualityagent plugin install acme-timers --registry https://plugins.example.com/index.json
qualityagent plugin install ./acme-timers-1.2.0.qaplugin.json
qualityagent plugin list
```

```yaml
# .qualityagent/config.yaml
validators:
  - id: acme-timers
    plugin: acme-timers
```

- Plugin'ler `~/.qualityagent/plugins/<ad>/` altına kurulur. İmza ve dosyalar hem kurulumda hem
  her analizden önce doğrulanır.
- Plugin bulunamazsa, imzası yoksa ya da güvenilmeyen bir anahtarla imzalanmışsa doğrulayıcı hata
  verir ve karar UNKNOWN olur (fail-closed). Policy'de güvenilen anahtar yoksa hiçbir plugin
  çalışmaz.

Registry, paketlerin adresini ve SHA-256'sını listeleyen bir JSON dosyasıdır. Herhangi bir statik
HTTPS sunucusunda barındırılabilir:

```json
{ "plugins": [ { "name": "acme-timers", "version": "1.2.0", "url": "acme-timers-1.2.0.qaplugin.json",
                 "sha256": "…", "description": "string timers" } ] }
```

Göreli `url` registry dosyasına göredir. `--version` verilmezse en yüksek sürüm kurulur. Paket
özeti registry'dekiyle eşleşmezse kurulum reddedilir.

## İzin sandbox'ı

| İzin | Varsayılan | Etkisi |
|---|---|---|
| `network` | `false` | Kapalıyken plugin ağa çıkamaz |
| `writePaths` | `[]` | Plugin depoya yalnızca bu yollara yazabilir. Geçici dizinler her zaman yazılabilir |
| `env` | `[]` | Ortam temizlenir. Yalnızca `PATH`, `HOME`, `LANG`, `TMPDIR` ve listelenen değişkenler geçer |

- **macOS:** `sandbox-exec` profili kullanılır: ağ yasağı, depo kökünde yazma yasağı ve
  `writePaths` istisnaları.
- **Linux:** `bwrap` (bubblewrap) kullanılır: kök dosya sistemi salt okunur bağlanır, `--unshare-net`
  ve `writePaths` için `--bind` verilir. `bwrap` yoksa plugin çalışmaz.
- **Windows:** plugin sandbox'ı desteklenmez; plugin doğrulayıcıları çalışmaz.

## Uyumluluk test seti

`qualityagent plugin test <dizin>` plugin'i örnek bir depoda, sandbox içinde çalıştırır. Plugin'in
imzalı olması gerekmez. Denetimler:

| Denetim | |
|---|---|
| exits with status 0 | Sıfır çıkış kodu |
| writes one JSON response to stdout | Geçerli JSON |
| response matches the v1 contract | `completed`, `findings[]`; her bulguda `ruleId`, `message`, `path`, `severity`; geçerli önem; pozitif satır; yalnızca istenen dosyalar |
| finishes within 60 s | Süre |
| is deterministic | Aynı girdiye aynı bulgular |
| reports nothing for an empty request | Boş istekte bulgu yok |
| does not modify the repository | Depo değişmedi (`writePaths` hariç) |

Herhangi bir denetim başarısızsa komut sıfır dışı kodla çıkar. Registry'ye eklemeden önce CI'da
çalıştırın.
