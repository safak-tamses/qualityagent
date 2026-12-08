# ADR-0003: İzolasyon stratejileri ve enforcement modu

- Durum: Kabul edildi (kullanıcı kararı, 2026-12)
- Bağlam: Agent'ların bir kısmı ayrı bir dizinde çalıştırılabilir, bir kısmı açık workspace'e
  yazar:
  - Ayrı dizinde çalıştırılabilenler: Claude Code CLI, managed runtime.
  - Açık workspace'e yazanlar: Copilot ve IDE içi OpenAI-compatible istemciler.
  - Ana ürün planının 4. kararı: Strict Mode için candidate workspace şarttır.
- Karar:
  - `WORKTREE`: Agent `<repo>/.qualityagent/sessions/<id>/candidate` dizininde çalışır.
    - PASS'te session diff'i `git apply --check` ile denenir, sonra uygulanır.
    - Çakışmada hedef değişmez ve oturum `CONFLICTED` olur.
  - `SNAPSHOT_REVERT`: Oturum başında `commit-tree` ile bir snapshot commit'i alınır ve
    `refs/qualityagent/snapshots/<id>` ile korunur. Kullanıcının o anki değişiklikleri
    snapshot'a dahildir.
    - BLOCK olursa session diff'i `candidate.patch` olarak saklanır ve `git apply -R` ile
      geri alınır.
    - Kullanıcının da düzenlediği dosyalar geri alınmaz; oturum `CONFLICTED` olur.
  - Mod çözümleme (`qa_policy::resolve_mode`):
    - Strict için gerekenler:
      - `stopInterception`
      - `sameSessionFeedback`
      - `candidateWorkspaceRouting`
      - `WORKTREE` stratejisi
    - `SNAPSHOT_REVERT` en fazla **Assisted** olabilir.
    - `Unknown` değerindeki yetenekler Strict için yeterli sayılmaz.
- Sonuç:
  - Copilot ve gateway istemcilerinde repair loop otomatik çalışır, ancak bu oturumlar Strict
    olarak etiketlenmez.
  - Copilot ile Strict için agent candidate worktree'de (ayrı pencere ya da multi-root
    klasör) çalıştırılır.
