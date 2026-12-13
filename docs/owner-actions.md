# Sahibinden beklenenler

Yazılımla tamamlanamayan, hesap, sertifika, ödeme, giriş ya da karar gerektiren işler. Her madde
neden bekletildiğini ve bittiğinde yapılacak adımı içerir. Yazılım tarafı hazır olan maddeler
"hazır" olarak işaretlidir; geriye yalnızca burada yazan adım kalır.

| # | İş | Neden sizden | Yapılacak | Yazılım tarafı |
|---|---|---|---|---|
| 1 | **macOS imzalama ve notarization** | Apple Developer hesabı (yıllık ücret) ve Developer ID sertifikası gerekiyor | Sertifikayı alın; `APPLE_TEAM_ID`, sertifika ve app-specific password'ü GitHub Secrets'a ekleyin. Ardından release iş akışına `codesign` + `notarytool` adımları eklenecek | Bekliyor |
| 2 | **VS Code Marketplace yayını** | Yayıncı (publisher) hesabı ve Azure DevOps PAT gerekiyor | `vsce create-publisher` ile publisher açın; PAT'i `VSCE_PAT` olarak GitHub Secrets'a ekleyin. `package.json`'daki `publisher` alanı bu ada göre güncellenecek | VSIX paketi hazır |
| 3 | **JetBrains Marketplace yayını** | JetBrains hesabı, plugin imzalama sertifikası ve token gerekiyor | Marketplace'te vendor açın; `PUBLISH_TOKEN`, `CERTIFICATE_CHAIN`, `PRIVATE_KEY` değerlerini Secrets'a ekleyin | Plugin zip'i hazır |
| 4 | **Copilot CLI uçtan uca testi** | GitHub hesabınızla giriş ve Copilot aboneliği gerekiyor; makinede kurulu değil | `npm i -g @github/copilot` ve `copilot` ile giriş yapın; sonra test edilir (`qa-hook install copilot-cli`) | Hook hedefi hazır |
| 5 | **Windows doğrulaması** | Windows makinesi yok | Bir Windows makinesinde `cargo test --workspace` ve VS Code eklentisi denenmeli | Kod platformdan bağımsız yazıldı; doğrulanmadı |
| 6 | **GitHub Action'ın gerçek bir PR'da denenmesi** | Tek dal (`main`) kuralı nedeniyle PR açılmadı | Bir deneme deposunda `docs/ci.md`'deki iş akışını kurup bir PR açın | `action.yml` hazır, yerelde taklit edilerek doğrulandı |
| 7 | **IntelliJ Gate panelinin görsel kontrolü** | Panel gerçek bir IDE'de açılıp ekranda görülmedi | `extensions/intellij-qualityagent/build/distributions/*.zip` dosyasını "Install Plugin from Disk" ile kurup **QualityAgent → Gate** sekmesine bakın | Hazır, birim testleri geçiyor |
| 8 | **Semgrep / OpenGrep ve OSV-Scanner kurulumu (kendi makinenizde)** | Sisteminize araç kurmak sizin kararınız | `pipx install semgrep` (ya da OpenGrep ikilisini `~/.qualityagent/bin/` altına koyun); bağımlılık taraması için `osv-scanner` ikilisini ([sürümler](https://github.com/google/osv-scanner/releases)) `~/.qualityagent/bin/` altına koyun. OSV-Scanner paket adlarını `api.osv.dev`'e sorar; kurum ağı buna izin vermiyorsa çevrimdışı veritabanı kullanılır ([validators.md](validators.md#3-bağımlılıklar-sca-ve-sbom)) | Motorlar bulunursa kendiliğinden kullanılır |
| 9 | **Lisans kararı** | Ürünün ticari lisansı (ör. kaynak-kapalı, BSL, Apache-2.0 + ticari eklentiler) iş kararıdır | Karar verin; `LICENSE` ve `Cargo.toml` `license` alanı güncellenecek | — |
| 10 | **Bakımsız bağımlılık: `serde_yaml` (`unsafe-libyaml`)** | Yerine geçecek YAML kütüphanesi seçimi bir ürün kararıdır; açık değil, "unmaintained" uyarısı | `serde_yaml` → `serde_yaml_ng` ya da `serde-saphyr` değerlendirilsin (config, waiver, policy dosyaları etkilenir) | `chrono` `rmcp` varsayılan özellikleri kapatılarak kaldırıldı; gerçek açık (`libsqlite3-sys`, RUSTSEC-2026-0459) `rusqlite` 0.44'e yükseltilerek kapatıldı |
| 11 | **Kurum policy'sinin MDM ile dağıtımı** | Kurumun cihaz yönetimi (Jamf, Intune…) ve hangi kontrollerin kilitleneceği bir yönetişim kararıdır | `docs/configuration.md` §2.1'deki örnekten kurum dosyasını yazın; macOS'ta `/Library/Application Support/QualityAgent/policy.yaml` (Linux `/etc/qualityagent/policy.yaml`) olarak MDM ile dağıtın. MDM yoksa `qualityagent policy pull https://… --sha256 …` | Hazır: arama, kilitler, `policy show`, CI `--org-policy`, `doctor` kontrolü |

