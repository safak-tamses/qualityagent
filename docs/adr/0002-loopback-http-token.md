# ADR-0002: Yerel IPC: loopback HTTP + rastgele token

- Durum: Kabul edildi
- Bağlam: Core'a erişen istemciler şunlardır:
  - hook ikilisi (kısa ömürlü süreçler)
  - VS Code eklentisi (Node)
  - CLI
  - gömülü LLM gateway
- Karar:
  - Daemon yalnızca `127.0.0.1`'e bağlanır.
  - Her açılışta 256 bit rastgele bir token üretilir. Port ve token
    `~/.qualityagent/runtime.json` dosyasına 0600 izinle atomik olarak yazılır.
  - Token karşılaştırması sabit zamanlıdır. `/v1/health` dışındaki tüm uçlar token ister.
- Alternatifler:
  - Unix socket: Windows ve Node desteği daha zayıf.
  - stdio JSON-RPC: tek istemciyle sınırlı.
- Sonuç:
  - Aynı makinedeki diğer kullanıcılar API'ye erişemez.
  - Tarayıcı kaynaklı istekler token olmadan reddedilir.
