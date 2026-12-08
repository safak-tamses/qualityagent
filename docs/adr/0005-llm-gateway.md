# ADR-0005: Yerel LLM desteği istemciye değil API'ye bağlanır

- Durum: Kabul edildi (kullanıcı gereksinimi)
- Bağlam:
  - Şirketin OpenAI-compatible bir LLM'i var.
  - Bu LLM'i kullanan herhangi bir istemcide gate çalışmalı. Continue'nun hook API'si yok.
- Karar:
  - Core içinde OpenAI-compatible bir proxy (`adapters/llm-gateway`) bulunur.
  - Final cevap profil ile tespit edilir, istemciye gönderilmez ve gate çalıştırılır.
  - Gate FAIL derse feedback aynı konuşmaya enjekte edilir ve upstream yeniden çağrılır.
  - Enjekte edilen mesajlar sonraki isteklerde yeniden eklenir.
  - Gateway Core'a `GateClient` trait'i ile bağlıdır: daemon içinde in-process,
    testlerde sahte bir uygulama.
- Sonuç:
  - İstemci tarafında yalnızca `baseURL` değişir.
  - Final sinyali tool kullanan istemcilerde güvenilirdir. Tool kullanmayan istemciler için
    yalnızca promotion gate geçerlidir.
