# ADR-0004: Fail-closed gate, lazy baseline, fingerprint

- Durum: Kabul edildi
- Karar:
  - Gate sonuçları `PASS | FAIL | UNKNOWN | WAIVED` değerlerinden biridir.
  - Kanıt eksikliği `FAIL` değil `UNKNOWN` olarak raporlanır ve promotion'a izin vermez.
    Kanıt eksikliği sayılan durumlar:
    - provider sağlıksız ya da eksik
    - analiz tamamlanmamış
    - çıktı tanınmıyor
    - analiz sırasında snapshot değişmiş
    - assurance seviyesi düşük
    - baseline yok
    - analiz edilmemiş dosya var
    - kaydedilmemiş buffer var
  - Baseline lazy hesaplanır ve yalnızca dokunulan dosyaları kapsar:
    - Base sürüm geçici bir worktree'de aynı provider ile analiz edilir.
    - Sonuç provider + içerik hash'i ile cache'lenir.
    - Baseline alınamazsa `BLOCK_UNTIL_BASELINE` (varsayılan) ya da
      `FALLBACK_TO_TOUCHED_FILES` uygulanır.
  - Fingerprint şu bileşenlerden oluşur:
    `sha256(kural, yol, maskelenmiş mesaj, satır içeriği hash'i, ±2 satır bağlam hash'i)`.
    - Eşleştirme multiset üzerinde iki aşamalıdır (exact, sonra loose).
    - Değişen bir hunk içindeki fuzzy eşleşme engeller; satır kayması bulguyu "yeni" yapmaz.
- Sonuç:
  - Önceden var olan sorunlar AI'ya yüklenmez.
  - Gate'in emin olamadığı durumlarda kod kalıcı olmaz.
