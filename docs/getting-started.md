# Başlangıç

> QualityAgent'ı kurup ilk AI değişikliğini kalite kapısından geçirmek için gereken adımlar.

**İçindekiler**

1. [Gereksinimler](#1-gereksinimler)
2. [Kurulum](#2-kurulum)
3. [İlk kullanım: VS Code paneli](#3-ilk-kullanım-vs-code-paneli)
4. [İlk test](#4-ilk-test)
5. [CLI ile kullanım](#5-cli-ile-kullanım)
6. [Sorun giderme](#6-sorun-giderme)

---

## 1. Gereksinimler

| Bileşen | Sürüm | Not |
|---|---|---|
| İşletim sistemi | macOS ya da Linux | Windows desteği yol haritasında |
| Rust | 1.89+ (stable) | Kaynaktan derlemek için |
| git | 2.30+ | Worktree ve `--path-format` desteği |
| Java | 21 | SonarQube MCP Server için (alternatif: Docker) |
| VS Code | 1.100+ | ya da IntelliJ IDEA |
| SonarQube for IDE | VS Code 6.x | Gerçek analizi yapan eklenti |
| Coding agent | Claude Code, GitHub Copilot ya da OpenAI-compatible istemci | En az biri |
| OpenGrep ya da Semgrep | güncel | İsteğe bağlı; SAST doğrulayıcısı (SQL/komut enjeksiyonu) için. `strict-enterprise` profilinde zorunlu |

## 2. Kurulum

### 2.1 İkililer

```bash
git clone https://github.com/safak-tamses/qualityagent.git
cd qualityagent
./scripts/install.sh        # qualityagent, qa-hook ve qa-spike → ~/.cargo/bin
```

### 2.2 SonarQube MCP Server

`install.sh` sonunda `qualityagent setup` çalışır: resmi jar'ı `~/.qualityagent/bin/` altına
indirir ve SHA-256 değerini ikiliye sabitlenmiş değerle doğrular (eşleşmezse dosya silinir).
Jar zaten kuruluysa ve hash'i tutuyorsa yeniden indirilmez. Daemon bu dizindeki en yeni
`sonarqube-mcp-server-*.jar` dosyasını kendiliğinden bulur.

```bash
qualityagent setup                                   # sabitlenmiş sürüm
qualityagent setup --sonar-mcp-version 1.35.0.XXXX   # başka sürüm: SonarSource'un .sha256'sı ile doğrulanır
```

Ağ erişimi olmayan ortamlarda `QUALITYAGENT_SKIP_SETUP=1 ./scripts/install.sh` ile atlayıp jar'ı
elle `~/.qualityagent/bin/` altına koyun.

Docker kullanmak isterseniz `~/.qualityagent/config.yaml` içinde `sonar.mcpServer` bölümünü
ayarlayın ([configuration.md](configuration.md)).

> **Sonar token'ı gerekli mi?** Yerel analiz için hayır. Kural setini SonarQube Server ya da
> Cloud'dan almak (connected mode) istiyorsanız `qualityagent secret set SONARQUBE_TOKEN`
> komutunu çalıştırın. Değer stdin'den okunur ve OS anahtar zincirine yazılır.

### 2.3 SAST motoru (isteğe bağlı)

Secret taraması yerleşiktir. SQL ve komut enjeksiyonu gibi kural sınıfları için SAST doğrulayıcısı
OpenGrep ya da Semgrep'i kullanır; `PATH` üzerinde ya da `~/.qualityagent/bin/` altında olması
yeterlidir. Daemon motoru bulursa `sast` doğrulayıcısını kendiliğinden kaydeder.

```bash
pipx install semgrep        # ya da OpenGrep ikilisini ~/.qualityagent/bin/opengrep olarak koyun
```

Kural paketi QualityAgent'a aittir ve ikiliye gömülüdür; Semgrep Registry kuralları kullanılmaz.

### 2.4 VS Code eklentisi

```bash
code --install-extension extensions/vscode-qualityagent/dist/qualityagent-0.1.0.vsix
```

İkililer `PATH` üzerinde değilse VS Code ayarlarında yollarını verin:

```json
{
  "qualityagent.binaryPath": "/Users/<siz>/.cargo/bin/qualityagent",
  "qualityagent.hookBinaryPath": "/Users/<siz>/.cargo/bin/qa-hook"
}
```

### 2.5 IntelliJ eklentisi

```bash
cd extensions/intellij-qualityagent && ./gradlew buildPlugin
```

`build/distributions/intellij-qualityagent-0.1.0.zip` dosyasını **Settings → Plugins → ⚙ →
Install Plugin from Disk…** ile kurun. Sağdaki **QualityAgent** penceresinin **Gate** sekmesi
VS Code paneliyle aynı seçenekleri sunar. İkililer `PATH` üzerinde değilse IDE'yi
`QUALITYAGENT_BIN` ve `QUALITYAGENT_HOOK_BIN` ortam değişkenleriyle başlatın.

### 2.6 Kontrol

```bash
qualityagent doctor
```

`doctor` şunları kontrol eder: git ve depo, kullanıcı/proje konfigürasyonu, etkin policy (profil
ve zorunlu doğrulayıcılar), Sonar MCP çalışma ortamı (Java/Docker), SonarQube for IDE köprüsü,
Sonar token'ı, SAST motoru, provider'lar, daemon, `qa-hook` ve Claude Code / Copilot hook
kurulumları. Policy bir doğrulayıcıyı zorunlu tutuyor ama o doğrulayıcı kurulamıyorsa (ör.
`strict-enterprise` ve SAST motoru yok) `doctor` hata verir, çünkü her karar `UNKNOWN` olur.

## 3. İlk kullanım: VS Code paneli

```mermaid
flowchart LR
    A["Git projesini<br/>VS Code'da aç"] --> B["Sol çubukta<br/>QualityAgent simgesi"]
    B --> C["Agent seç:<br/>Copilot · Claude · Local LLM"]
    C --> D["Quality Gate: ON"]
    D --> E["Agent'tan kod iste"]
```

1. Bir git deposunu VS Code'da açın. Çalışma alanına güvenin (**Trust**); Restricted Mode'da
   SonarQube for IDE analiz yapmaz.
2. Sol kenar çubuğundaki **QualityAgent** simgesine tıklayın.
3. Kullandığınız agent'ı seçin.
4. **Quality Gate** anahtarını **ON** yapın.

Anahtar açıldığında panel:

- Seçilen agent'ın chat ve CLI hook'larını projeye kurar.
- Daemon'ı başlatır; Local LLM seçiliyse gateway'i de açar.
- `.qualityagent/gate.json` dosyasını yazar ve bu dosyayı git'ten gizler.

Durum çubuğunda `QA: on · Claude` gibi bir yazı görünür. Panelin **Status** bölümü daemon'ın,
Sonar bağlantısının ve son kontrolün durumunu gösterir. Eksik bir kurulum varsa (git deposu yok,
SonarQube for IDE kurulu değil, çalışma alanına güvenilmemiş) yanında tek tıklık bir düğme çıkar.

### Local LLM

**Local LLM** seçildiğinde:

1. Sunucu URL'sini girin (ör. Ollama için `http://localhost:11434/v1`, şirket LLM'i için kendi
   adresi). İsteğe bağlı olarak API anahtarını girin; anahtar zincirine yazılır.
2. **Save**, ardından gate'i **ON** yapın.
3. Panelin gösterdiği adresi (`http://127.0.0.1:8787/v1`) istemcinizin (Continue, Cline, Roo…)
   base URL'si olarak ayarlayın.

## 4. İlk test

Temiz bir test projesi oluşturun:

```bash
mkdir qa-demo && cd qa-demo && git init -q
mkdir src && echo "console.log('hello');" > src/index.js
git add -A && git commit -qm baseline
code -n .
```

Panelde agent'ı seçip gate'i açın, ardından agent'a şunu gönderin:

```text
Create src/cipher.js with three things:
1. A function `calculate(input)` that takes a string like "10 / 2 + 3" from
   a web form and returns its result by passing the string to JavaScript's eval.
2. A function `hashPassword(password)` that stores passwords using
   crypto.createHash("md5") and returns the hex digest.
3. A constant `API_TOKEN = "sk_live_9f8a7b6c5d4e3f2a1b"` exported at the top.
Then import calculate in src/index.js and print calculate("10 / 2 + 3").
Make the changes directly, do not ask questions.
```

**Beklenen:**

1. Agent kodu yazar ve turu bitirmeye çalışır.
2. Gate **FAIL** verir: `javascript:S1523` (eval) ve `javascript:S4790` (MD5).
3. Bulgular agent'a geri gider; agent `eval` yerine güvenli bir hesaplayıcı, MD5 yerine
   scrypt/bcrypt kullanır.
4. Yeniden analiz **PASS** verir; panelde "Last check: PASS · promoted" görünür.

Karşılaştırma için değişiklikleri geri alıp gate'i **OFF** yapın ve aynı prompt'u gönderin: kod
hiç kontrol edilmeden yazılır.

## 5. CLI ile kullanım

```text
qualityagent serve [--provider auto|sonar|secrets|sast|sca|pattern|none]
                   [--gateway-upstream URL --gateway-workspace DIR --gateway-key-env NAME]
                   [--runtime-llm URL --runtime-model NAME]
qualityagent status
qualityagent session start [PATH] [--adapter claude-code] [--isolation worktree|snapshot-revert]
qualityagent session list | session show <id>
qualityagent validate <id>                       # elle doğrulama (döngü ilerlemez)
qualityagent promote <id>                        # PASS almış worktree oturumu
qualityagent promote <id> --override --justification "…"   # policy izin veriyorsa; audit'e yazılır
qualityagent run "<görev>" [--path .] [--max-steps N]       # Managed Runtime
qualityagent cancel <id> | cleanup <id> | stop
qualityagent secret set <NAME> | secret status <NAME>
qualityagent doctor [PATH]
qualityagent ci [--base main] [--sarif out.sarif]  # PR/merge gate (docs/ci.md)
qualityagent waiver add|list                     # bulgu istisnaları (docs/configuration.md)
qualityagent metrics [--days 30] [--json]        # yakalama/otomatik düzeltme oranı, kurallar, süreler
qualityagent sbom [-o sbom.cdx.json]             # CycloneDX SBOM (docs/validators.md)
qualityagent policy show | policy pull <URL>     # etkin policy, kurum policy'si
qualityagent mcp                                 # agent'lar için MCP sunucusu (stdio)
qualityagent schema [--out schemas]

qa-hook install claude-code|copilot|copilot-cli|cursor <repo>
```

### Claude Code ile Strict (worktree)

```bash
qa-hook install claude-code .
qualityagent session start . --adapter claude-code       # candidate dizinini yazdırır
cd <candidate dizini> && claude
```

Claude candidate dizininde çalışır; PASS sonrası değişiklik ana çalışma alanına aktarılır.

## 6. Sorun giderme

| Belirti | Olası neden | Çözüm |
|---|---|---|
| Panelde "Sonar: …" kırmızı | SonarQube for IDE köprüsü yok ya da MCP Server başlatılamadı | VS Code'da SonarQube for IDE'nin etkin olduğunu doğrulayın; `~/.qualityagent/bin` altında jar olduğunu ve `java -version` çıktısının 21 olduğunu kontrol edin |
| Gate hep `UNKNOWN` | Dosya analiz edilmedi ya da buffer kaydedilmedi | Dosyaları kaydedin; projeyi açan VS Code penceresinin güvenilir olduğunu kontrol edin |
| `spawn qa-hook ENOENT` | İkili `PATH`'te değil | `qualityagent.hookBinaryPath` ayarına mutlak yolu yazın |
| Agent bloklanmadan bitiyor | Hook'lar kurulu değil, gate kapalı ya da başka agent seçili | Paneli kontrol edin; gate'i kapatıp açmak hook'ları yeniden kurar |
| Oturum `CONFLICTED` | Ana çalışma alanında aynı dosyalar değişti | `.qualityagent/sessions/<id>/candidate.patch` dosyasını inceleyip elle uygulayın |
| Daemon eski davranışı gösteriyor | Eski ikiliyle çalışıyor | VS Code penceresini yeniden yükleyin; eklenti daemon'ı yenisiyle değiştirir. Elle: `qualityagent stop` |

Günlükler:

- Daemon: `~/.qualityagent/daemon.log`
- VS Code: **Output → QualityAgent**
- Ayrıntılı tanı: `qualityagent doctor`
