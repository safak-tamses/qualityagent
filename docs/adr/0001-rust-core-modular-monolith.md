# ADR-0001: Rust Core, modüler monolit, platform crate sınırları

- Durum: Kabul edildi (MVP)
- Bağlam:
  - Core'un tek bir yerel daemon olarak hızlı ve güvenilir çalışması gerekiyor.
  - Hook'lar her agent turunda çağrılır.
  - Ana ürün (platform §19.2) aynı modül sınırlarını öngörüyor.
- Karar:
  - Rust 2024 edition, tek workspace.
  - Her platform modülü ayrı bir crate (`qa-domain`, `qa-policy`, …); hepsi tek süreçte çalışır.
  - Sözleşmeler `serde` + `schemars` ile tanımlanır ve JSON Schema'ya dışa aktarılır.
- Sonuç:
  - Yeni provider, adapter veya agent eklemek yeni bir crate eklemek demektir; Core değişmez.
  - Dil bağımsız SDK'lar şemalardan üretilebilir.
  - `unsafe` kod yasaktır.
