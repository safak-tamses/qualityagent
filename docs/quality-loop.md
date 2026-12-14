# Kalite döngüsü

> Bu belge, AI'ın yazdığı bir değişikliğin nasıl doğrulandığını, gate kararının nasıl verildiğini
> ve agent'ın nasıl düzeltmeye yönlendirildiğini anlatır. Bileşenlerin kendisi
> [architecture.md](architecture.md) içinde.

**İçindekiler**

1. [Genel bakış](#1-genel-bakış)
2. [Oturum durum makinesi](#2-oturum-durum-makinesi)
3. [Doğrulama hattı](#3-doğrulama-hattı)
4. [Gate kararı](#4-gate-kararı)
5. [Baseline ve "yalnızca yeni bulgular"](#5-baseline-ve-yalnızca-yeni-bulgular)
6. [Repair loop](#6-repair-loop)
7. [Agent'a giden geri bildirim](#7-agenta-giden-geri-bildirim)
8. [Promotion ve geri alma](#8-promotion-ve-geri-alma)
9. [Hata ve kesinti senaryoları](#9-hata-ve-kesinti-senaryoları)

---

## 1. Genel bakış

```mermaid
flowchart LR
    A["Agent turu bitti<br/>(Stop / final cevap)"] --> B["Değişen dosyalar<br/>+ içerik hash'i"]
    B --> C["Analiz<br/>(Sonar)"]
    C --> D["Baseline ile<br/>karşılaştırma"]
    D --> E{"Gate"}
    E -- PASS --> F["Promote<br/>ana koda aktar"]
    E -- FAIL --> G{"Tur sınırı<br/>ya da ilerleme yok?"}
    G -- "hayır" --> H["Aynı oturuma<br/>düzeltme görevi"] --> A
    G -- "evet" --> I["BLOCK<br/>geri al + patch sakla"]
    E -- UNKNOWN --> J{"Zaman aşımı mı?"}
    J -- "evet" --> K["Agent'a 'bekle'<br/>(sayaç artmaz)"] --> A
    J -- "hayır" --> I

    classDef ok fill:#2da44e,color:#fff,stroke:#2da44e
    classDef bad fill:#cf222e,color:#fff,stroke:#cf222e
    class F ok
    class I bad
```

Üç temel kural:

1. **Karar kanıta dayanır.** Agent'ın "düzelttim" beyanı dikkate alınmaz; her tur yeniden analiz
   edilir.
2. **Kanıt eksikliği başarı değildir.** Analiz tamamlanmadıysa sonuç `UNKNOWN` olur ve promotion
   yapılmaz.
3. **Kurallar bastırılamaz.** Agent `// NOSONAR` ya da kural kapatma ile bulguyu gizleyemez;
   görev metnindeki kısıtlar bunu açıkça yasaklar.

## 2. Oturum durum makinesi

Her agent çalışması bir **quality session**'dır. Durumlar `qa-domain::SessionState`, geçiş
kuralları `qa-session::can_transition` içindedir.

```mermaid
stateDiagram-v2
    [*] --> CREATED
    CREATED --> ACTIVE: ilk olay
    CREATED --> VALIDATING: elle doğrulama
    ACTIVE --> VALIDATING: tur bitti
    ACTIVE --> REVALIDATING: düzeltme turu bitti
    VALIDATING --> PASSED: gate PASS
    VALIDATING --> REMEDIATING: gate FAIL
    VALIDATING --> BLOCKED: limit / ilerleme yok / UNKNOWN
    VALIDATING --> NEEDS_APPROVAL: policy onay istiyor
    VALIDATING --> ACTIVE: analiz bekleniyor
    REMEDIATING --> ACTIVE: görev agent'a iletildi
    REMEDIATING --> REVALIDATING
    REVALIDATING --> PASSED
    REVALIDATING --> REMEDIATING
    REVALIDATING --> BLOCKED
    REVALIDATING --> NEEDS_APPROVAL
    REVALIDATING --> ACTIVE
    NEEDS_APPROVAL --> PASSED: onaylandı
    NEEDS_APPROVAL --> BLOCKED: reddedildi
    PASSED --> PROMOTED: promote
    PASSED --> ACTIVE: aynı oturumda yeni prompt
    INTERRUPTED --> REVALIDATING: Core yeniden açıldı
    PROMOTED --> [*]
    BLOCKED --> [*]
    CONFLICTED --> [*]
    CANCELLED --> [*]
    FAILED --> [*]

    note right of INTERRUPTED
        Terminal olmayan her durumdan
        CANCELLED, INTERRUPTED,
        CONFLICTED ya da FAILED'e
        geçilebilir.
    end note
```

| Durum | Anlamı | Promote edilebilir mi? |
|---|---|---|
| `CREATED` | Oturum açıldı, henüz olay yok | — |
| `ACTIVE` | Agent çalışıyor | — |
| `VALIDATING` / `REVALIDATING` | İlk doğrulama / düzeltme sonrası doğrulama | — |
| `REMEDIATING` | Bulgular agent'a iletildi | — |
| `PASSED` | Gate PASS | Evet |
| `PROMOTED` | Değişiklik ana koda aktarıldı | Terminal |
| `BLOCKED` | Tur sınırı, ilerleme yok ya da kanıt eksik | Hayır; policy izin verirse gerekçeli override ile |
| `NEEDS_APPROVAL` | Policy insan onayı istiyor (durum makinesinde tanımlı; onay akışı Faz 5'te) | Onay sonrası |
| `CONFLICTED` | Kullanıcı aynı dosyaları düzenledi ya da ana kod değişti | Hayır; elle çözüm |
| `INTERRUPTED` | Core kapandı ya da hook Core'a ulaşamadı | Yeniden doğrulama sonrası |
| `CANCELLED` / `FAILED` | İptal / beklenmeyen hata | Hayır |

## 3. Doğrulama hattı

Doğrulama `qa-orchestrator::validate` içinde, oturum başına bir kilitle tek seferde çalışır.

```mermaid
sequenceDiagram
    autonumber
    participant O as Orchestrator
    participant W as qa-workspace
    participant IDE as IDE eklentisi
    participant P as Provider(lar)
    participant B as Baseline cache
    participant F as qa-findings
    participant G as qa-gate

    O->>O: oturum kilidi
    O->>W: changed_files(candidate, base | snapshot)
    Note over W: Geçici GIT_INDEX_FILE —<br/>kullanıcının index'i değişmez
    O->>O: exclusions uygula
    O->>W: snapshot_of(dosyalar) → önce hash'i
    O->>IDE: kirli buffer var mı? disk = buffer mı?
    O->>P: health() + analyze(dosyalar), timeout
    P-->>O: AnalysisResult (completed, skipped_files)
    O->>W: snapshot_of(dosyalar) → sonra hash'i
    alt hash değişti
        O->>G: SnapshotMismatch → UNKNOWN
    end
    O->>B: base sürümün bulguları (lazy)
    alt cache'de yok
        B->>W: base sürümü geçici worktree'ye çıkar
        B->>P: analyze(base dosyaları)
    end
    O->>F: compare(candidate, baseline, değişen hunk'lar)
    F-->>O: yeni / mevcut / giderilmiş bulgular
    O->>G: evaluate(GateInput)
    G-->>O: GateDecision (PASS | FAIL | UNKNOWN | WAIVED)
```

Hat şu riskleri kapatır:

| Risk | Önlem |
|---|---|
| Analiz edilen sürüm ile karar verilen sürüm farklı | Analiz öncesi ve sonrası içerik hash'i; fark varsa `UNKNOWN` |
| IDE kaydedilmemiş bir buffer'ı analiz etti | Disk/buffer senkron onayı; kirli buffer varsa `UNKNOWN` |
| Sonar dosyayı tanımadı ve sessizce atladı | `skipped_files` ve "analiz edilmemiş dosya" kontrolü; `UNKNOWN` |
| Aynı olay iki kez geldi | `eventId` ile idempotent olay deposu |
| Kullanıcının git index'i bozuldu | Change set geçici bir `GIT_INDEX_FILE` ile hesaplanır |

## 4. Gate kararı

`qa-gate::evaluate` saf bir fonksiyondur: aynı girdi her zaman aynı kararı üretir.

```mermaid
flowchart TB
    S([GateInput]) --> A{"Snapshot<br/>değişti mi?"}
    A -- evet --> U[UNKNOWN]
    A -- hayır --> B{"Zorunlu provider'lar<br/>var ve sağlıklı mı?"}
    B -- hayır --> U
    B -- evet --> C{"Analiz tamamlandı,<br/>tüm dosyalar analiz edildi mi?"}
    C -- hayır --> U
    C -- evet --> D{"Kirli buffer<br/>var mı?"}
    D -- evet --> U
    D -- hayır --> E{"Assurance seviyesi<br/>yeterli mi?"}
    E -- hayır --> U
    E -- evet --> F{"Baseline<br/>alınabildi mi?"}
    F -- "hayır, BLOCK_UNTIL_BASELINE" --> U
    F -- "evet / FALLBACK" --> G{"Engelleyen yeni<br/>bulgu var mı?"}
    G -- evet --> X[FAIL]
    G -- hayır --> P[PASS]

    classDef ok fill:#2da44e,color:#fff,stroke:#2da44e
    classDef bad fill:#cf222e,color:#fff,stroke:#cf222e
    classDef unk fill:#bf8700,color:#fff,stroke:#bf8700
    class P ok
    class X bad
    class U unk
```

| Sonuç | Anlamı | Sonraki adım |
|---|---|---|
| `PASS` | Kanıt tam ve engelleyen yeni bulgu yok | Promote |
| `FAIL` | Kanıt tam ve en az bir engelleyen yeni bulgu var | Repair loop |
| `UNKNOWN` | Kanıt eksik | Zaman aşımıysa bekle; değilse BLOCK |
| `WAIVED` | Policy izin verdi, gerekçeli override yapıldı | Promote; audit'e yazılır |

`blockingSeverity` ayarlanırsa (ör. `major`) bu seviyenin altındaki yeni bulgular engellemez.

## 5. Baseline ve "yalnızca yeni bulgular"

Kurumsal kod tabanlarında yüzlerce eski bulgu vardır. Kapı her değişiklikte bunların hepsini
düzeltmeyi isteseydi kullanılamazdı. QualityAgent bu yüzden değişiklikten önceki durumu
**baseline** olarak alır ve yalnızca değişikliğin getirdiği bulguları engeller.

```mermaid
flowchart LR
    subgraph base["Base sürüm (geçici worktree)"]
        b1["old.js: S1523 (satır 12)"]
    end
    subgraph cand["Candidate sürüm"]
        c1["old.js: S1523 (satır 15)<br/><i>3 satır kaydı</i>"]
        c2["new.js: S4790 (satır 4)"]
    end
    b1 -. "parmak izi eşleşti" .- c1
    c2 --> N["YENİ → engeller"]
    c1 --> M["MEVCUT → engellemez"]
```

- **Lazy:** Baseline yalnızca dokunulan dosyalar için, ilk gerektiğinde hesaplanır. Base sürüm
  geçici bir worktree'de aynı provider ile analiz edilir ve sonuç `provider + içerik hash'i`
  anahtarıyla cache'lenir.
- **Parmak izi:** `sha256(kural, yol, maskelenmiş mesaj, satır içeriği hash'i, ±2 satır bağlam hash'i)`.
  Mesajdaki değişken kısımlar (tırnaklı isimler, sayılar) maskelenir.
- **İki aşamalı eşleşme:** Önce tam eşleşme, sonra gevşek eşleşme (multiset üzerinde). Satır
  kayması bir bulguyu "yeni" yapmaz. Değişen bir hunk içindeki gevşek eşleşme ise engeller:
  agent eski bir sorunun bulunduğu satırı değiştirdiyse, o sorun artık onun sorumluluğudur.
- **Policy seçenekleri:**

  | Policy | Davranış |
  |---|---|
  | `ZERO_NEW_ISSUES` (varsayılan) | Yalnızca değişikliğin getirdiği bulgular engeller |
  | `ZERO_ISSUES_IN_TOUCHED_FILES` | Dokunulan dosyalardaki tüm bulgular engeller (eski olanlar dahil) |

- **Baseline alınamazsa:** `BLOCK_UNTIL_BASELINE` (varsayılan, `UNKNOWN`) ya da
  `FALLBACK_TO_TOUCHED_FILES`.

## 6. Repair loop

`qa-remediation::decide` her FAIL sonrası döngünün devam edip etmeyeceğine karar verir.

| Karar | Koşul | Sonuç |
|---|---|---|
| `Continue` | Tur sınırı dolmadı ve bulgular değişiyor | Görev agent'a gönderilir, sayaç artar |
| `LimitReached` | `repairCount >= maxRepairLoops` (varsayılan 5) | BLOCK |
| `NoProgress` | Aynı bulgu kümesi `noProgressThreshold` (varsayılan 2) tur üst üste değişmedi | BLOCK |

```mermaid
sequenceDiagram
    participant G as Gate
    participant R as qa-remediation
    participant A as Agent

    G->>R: FAIL {S1523, S4790}
    R->>A: görev (1/5)
    A->>G: düzeltme → FAIL {S4790}
    R->>A: görev (2/5)
    A->>G: düzeltme → FAIL {S4790}
    R->>R: aynı küme 2 tur → NoProgress
    R-->>G: BLOCK
```

Analiz hook'un süresini aşarsa Core agent'a "analiz sürüyor, dosyalara dokunmadan turu tekrar
bitir" mesajı döner. Bu bekleme repair sayacını **artırmaz** ve sayısı sınırlıdır.

## 7. Agent'a giden geri bildirim

### 7a. Prompt öncesi rehberlik

Hata en ucuz, kod yazılmadan önlendiğinde düzelir. Oturumun **ilk** prompt'unda Core agent'a kısa
bir bağlam döndürür; Claude Code ve VS Code bunu `UserPromptSubmit` hook'unun `additionalContext`
alanıyla agent'ın bağlamına ekler:

```text
QualityAgent verifies this repository at the end of every turn (profile standard, strict: changes
reach the main workspace only after the gate passes). Blocking findings are returned to you as the
next task; fix them rather than disabling checks.
Rules that most often blocked changes here in the last 30 days:
- javascript:S4790 (sonarqube-ide), 12×
- qa:sql-injection (pattern), 3×
Files linked to production incidents: change them only together with a test that exercises the change:
- src/pay.js (2 incident(s))
New dependencies must already exist on the registry, be at least 14 days old. Prefer the standard
library or packages the project already uses.
Do not modify agent hooks, permissions, MCP configuration or QualityAgent configuration; a person changes those.
```

İçerik yalnızca bu deponun audit kayıtlarından (son 30 gün), `hotspots.json`'dan ve etkin
policy'den gelir; kaynak kod ya da bulgu mesajı içermez ve deterministiktir. Kapatmak için
`enforcement.promptGuidance: false`.

Geri bildirim hem model hem de makine için okunabilir olacak şekilde iki parçalıdır.

```text
QualityAgent quality gate BLOCKED this change (repair iteration 1/5).
2 new issue(s) were found by sonarqube-ide (IdeLocal analysis) in the code you produced in this session.
Fix every finding below in the same files, then finish your turn again; the code will be re-analyzed automatically.
- [CRITICAL] src/cipher.js:10 Make sure that this dynamic injection or execution of code is safe. (javascript:S1523)
- [CRITICAL] src/cipher.js:16 Make sure this weak hash algorithm is not used in a sensitive context here. (javascript:S4790)
Rules:
- Fix all findings introduced by this session.
- Do not suppress, deactivate, or mark findings as false positive (no NOSONAR, no rule exclusions).
- Do not modify unrelated files.
- Do not weaken tests or quality rules.
- Preserve existing behavior and public contracts.
```

Ardından aynı bilgiyi taşıyan bir `qualityagent-feedback` JSON bloğu gelir
(`RemediationTask`: iterasyon, provider, assurance, bulgular, kısıtlar). Şema:
[`schemas/findings/remediation-task.schema.json`](../schemas/findings/remediation-task.schema.json).

Geri bildirimin agent'a nasıl ulaştığı adapter'a göre değişir:

| Adapter | Kanal |
|---|---|
| Claude Code | `Stop` hook cevabı: `{"decision":"block","reason":"<görev>"}` |
| Copilot (VS Code / CLI) | Aynı `Stop` / `agentStop` block sözleşmesi |
| LLM Gateway | Final cevap istemciye verilmez; görev, konuşmaya `user` ya da `tool` mesajı olarak eklenir ve model yeniden çağrılır |
| Managed Runtime | Görev aynı konuşmaya eklenir |

## 8. Promotion ve geri alma

### Strict: worktree

```mermaid
flowchart LR
    P["PASS"] --> A["session diff"]
    A --> B{"git apply --check<br/>ana çalışma alanında"}
    B -- temiz --> C["git apply → PROMOTED"]
    B -- çakışma --> D["Ana kod değişmez → CONFLICTED"]
```

Agent'ın hook dosyaları (`.claude/settings.json`, `.github/hooks/*.json`) candidate'a kopyalanır
ama `info/exclude` ile gizlendiği için diff'e girmez ve promote edilmez.

### Assisted: snapshot-revert

```mermaid
flowchart LR
    S["Oturum başı:<br/>commit-tree snapshot<br/>refs/qualityagent/snapshots/id"] --> W["Agent ana<br/>çalışma alanına yazar"]
    W --> G{"Gate"}
    G -- PASS --> K["Değişiklik yerinde kalır<br/>→ PROMOTED"]
    G -- "BLOCK" --> U{"Kullanıcı aynı dosyaları<br/>düzenledi mi?"}
    U -- hayır --> R["candidate.patch sakla<br/>git apply -R → geri al"]
    U -- evet --> C["Otomatik revert yok<br/>→ CONFLICTED"]
```

Kullanıcının oturumdan önceki değişiklikleri snapshot'a dahildir ve hiçbir zaman geri alınmaz.
Veri kaybı riski olan her durumda sistem geri almak yerine `CONFLICTED` olur.

## 9. Hata ve kesinti senaryoları

| Senaryo | Davranış | Kabul testi |
|---|---|---|
| Sonar bağlantısı yok | Strict oturum BLOCKED; PASS verilmez | AT-03 |
| Analizden sonra dosya değişti | Önceki analiz geçersiz; yeniden analiz | AT-12 |
| Kaydedilmemiş buffer | Sonuç geçersiz; yeniden analiz | AT-22 |
| Core beklenmedik kapandı | Oturum `INTERRUPTED`; promote yok | AT-15 |
| Hook Core'a ulaşamıyor | Agent durabilir; `pending/` işareti yazılır; Core açılınca `INTERRUPTED` | AT-16 |
| Tur sınırı doldu (Assisted) | Ana çalışma alanı başlangıç durumuna döner; patch saklanır | AT-17 |
| Kullanıcı aynı dosyayı düzenledi | `CONFLICTED`; otomatik revert yok | AT-18 |
| Analiz hook süresini aştı | "Bekle" mesajı; sayaç artmaz | AT-23 |
| Gate anahtarı kapalı (`enabled: false`) | Olay Core'a gitmeden geçer; oturum açılmaz | `gate_switch` testleri |

Tüm kabul testleri `core/crates/qa-orchestrator/src/tests.rs` içinde gerçek git depolarıyla
çalışır. Liste: [development.md](development.md#test-stratejisi).
