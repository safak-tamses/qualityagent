# Kurumsal ölçek: pazar karşılaştırması ve karar listesi

Tarih: 2026-12-14. Kapsam: AI coding agent'larının ürettiği kodu denetleyen ürünler. Kaynaklar belgenin
sonundadır. Çoğu üretici beyanıdır; bağımsız doğrulanmış değildir.

## 1. Pazar ne vaat ediyor

| Ürün | Vaat | Öne çıkan yetenekler |
|---|---|---|
| **SonarQube** (2026.5 LTA) | "AI kodu için güvence" | AI Code Assurance etiketi ve ayrı gate ("Sonar way for Agentic AI": güvenlik, güvenilirlik ve **yeni bağımlılık riski** sıkı; stil gevşek), AI CodeFix (çevrimdışı çalışabilir), Remediation Agent, agent'lara bağlam veren Vortex |
| **Snyk** (Evo, AI Security Fabric) | "Secure at inception" | MCP ile agent'ın kendi kendini taraması ve tekrar üretmesi, merkezi dağıtılan guardrail'ler, Claude Code / Gemini CLI kurulumu, **agent'ın kullandığı araçların ve MCP sunucularının denetimi**, runtime policy, skill taraması (ToxicSkills) |
| **Codacy Guardrails** | "Agentic iş akışları için kalite ve güvenlik guardrail'i" | IDE + MCP, kurum genelinde merkezi AI kodlama policy'si, **onaysız AI model çağrılarının ve prompt injection kalıplarının tespiti**, AI kullanım envanteri, Verity: agent'lar için gate, bellek, **maliyet kontrolü** |
| **Qodo** (3.0) | "AI kodu için yönetişim altyapısı" | Geçmiş review kararlarından **kural madenciliği**, merkezi kuralların agent'a skill olarak yüklenmesi, agent oturumu incelemesi, otomatik onay akışları, standartların nerede zayıfladığını gösteren dashboard, cross-repo review, air-gapped kurulum |
| **Semgrep** (Multimodal) | "Sıfır false positive SAST" | Triage **hafızası** (ekip kararlarından öğrenen), autofix PR'ları, izinlere bağlı ve audit'li MCP araçları |
| **Checkmarx One Assist** | "Self-healing AppSec" | Hook + MCP ile bul-düzelt-doğrula döngüsü, Policy Assist, Insights Assist, Triage / Remediation Assist |
| **GitHub** (Advanced Security) | "Found means fixed" | Copilot Autofix, agentic autofix (kurumsal policy ile açılır, kullanım bazlı ücret), 1.000 uyarıya kadar **güvenlik kampanyaları** (birikmiş borç) |
| **CodeRabbit** | "Yazılım değişikliği için kontrol katmanı" | Doğal dilde **özel pre-merge kontrolleri**; **uyarı → hata** kademeli zorlama; override yetkisi ve audit; read-only sandbox; RBAC, audit, self-hosting |
| **Endor Labs** (AURI) | "Agentic development security" | MCP ile AI review, kod makineden çıkmaz, **zararlı paket tespiti** ("agent için zararlı paket diğerleri gibi görünür") |
| **Veracode** | "AI-generated code defense" | Fix (SAST + SCA), **Package Firewall** (zararlı paketi build öncesi engeller), müşteri koduyla eğitilmeyen model |
| **Apiiro** Guardian Agent | "Kod oluşmadan riski önle" | **Secure Prompt**: geliştirici prompt'u agent'a ulaşmadan mimari, policy ve risk bilgisiyle zenginleştirilir; ardından pre-commit taraması |
| **Git AI / whogitit** | AI kodunun izlenebilirliği | Satır düzeyinde AI atfı (**git notes**): hangi satırı hangi agent, model ve oturum yazdı; PR / depo / kurum raporları |

**Ortak eğilimler:** (1) kontrol, kod yazılırken agent döngüsünün içine taşınıyor (hook + MCP);
(2) tedarik zinciri, agent'ın eklediği bağımlılıklarla yeniden önem kazandı (halüsinasyon, typosquat,
zararlı paket); (3) agent'ın kendisi (MCP sunucuları, skill'ler, talimat dosyaları) saldırı yüzeyi;
(4) yönetişim: merkezi policy, kademeli zorlama, override audit'i, dashboard; (5) prompt öncesi rehberlik.

## 2. QualityAgent'ın zaten farklılaştığı yerler

- **Deterministik, fail-closed gate**: kanıt yoksa `UNKNOWN`, promotion yok. Rakiplerin çoğu öneri ya da PR yorumu düzeyinde.
- **İzolasyon**: candidate worktree; ana çalışma alanı gate geçmeden değişmez.
- **Agent bağımsızlığı**: Claude Code, Copilot, Cursor, ACP, MCP, OpenAI-compatible gateway, Managed Runtime aynı Core ile.
- **Kanıt zinciri**: in-toto / SLSA attestation, release readiness, production olaylarının oturuma geri bağlanması (escape rate).
- **Yerel yürütme**: kod makineden çıkmaz; control plane'e yalnızca kanıt gider.

## 3. Karar listesi

Öncelik: **P1** hemen, **P2** sonraki, **P3** planlı. Her madde planın ilgili bölümüne bağlanır.

| # | Karar | Rakipteki karşılığı | QualityAgent'ta daha ileri hali | Plan | Öncelik | Durum |
|---|---|---|---|---|---|---|
| K1 | **Bağımlılık kabul policy'si**: agent'ın eklediği her yeni bağımlılık için registry'de var mı (halüsinasyon / slopsquatting), en az N günlük mü, popüler bir paketin yazım taklidi mi (typosquat), izinli/yasak listesi, OSV `MAL-` kaydı | Sonar yeni bağımlılık riski, Veracode Package Firewall, Endor zararlı paket | Agent turu içinde **engelleyici** ve deterministik; registry'ye ulaşılamazsa strict'te `UNKNOWN`; aynı kural CI'da | §6.6.3, §6.3.15 | P1 | ✅ `dependency-policy`, OSV `MAL-` |
| K2 | **Agent yapılandırma ve LLM güvenliği**: agent'ın kendi kontrol dosyalarını (hook, MCP, talimat, skill) değiştirmesi; gizli Unicode (bidi, sıfır genişlik, tag karakterleri; Trojan Source, gizli prompt injection); izinsiz MCP sunucusu; onaysız LLM uç noktası | Snyk araç/MCP denetimi, Codacy prompt injection ve onaysız model çağrısı | Değişiklik anında engeller; izinli MCP ve model listesi kurum policy'sinde kilitlenir | §6.9.5, §15.2, §15.4 | P1 | ✅ `agent-guard` |
| K3 | **Prompt öncesi rehberlik**: kullanıcı prompt'u agent'a ulaşırken etkin policy, bu depoda en sık engelleyen kurallar ve dokunulan hotspot dosyaları bağlam olarak eklenir | Apiiro Secure Prompt, Qodo Get Rules, Sonar Vortex | Bağlam audit kayıtlarından ve production olaylarından gelir; içerik deterministik ve audit'lidir | §6.1.2, §11 | P1 | ✅ ilk prompt'ta `additionalContext` |
| K4 | **Kademeli zorlama**: yeni bir doğrulayıcı ya da kural önce `report` modunda (karar etkilenmez, bulgu ve metrik üretilir), sonra `enforce` | CodeRabbit uyarı → hata | Rollout metriği: report modunda kaç turu engelleyecekti | §16, §20 | P1 | ✅ `reportOnly`, metrik `reportOnlyTurns` |
| K5 | **AI atfı (git notes)**: promotion'da `refs/notes/qualityagent` altına oturum, agent, gate kararı, değişen dosyalar; `qualityagent blame` | Git AI, whogitit | Atıf gate kanıtıyla birlikte; yalnızca doğrulanmış kod "AI + PASS" olarak işaretlenir | §17, §21.1 | P1 | ✅ `qualityagent notes` |
| K6 | **Bildirim ve SIEM**: gate FAIL / UNKNOWN / waiver / promotion olayları için webhook (genel JSON ve Slack uyumlu); control plane audit'inin JSON Lines akışı | Kurumsal ürünlerde standart | İmzalı (HMAC) webhook; kaynak kod içermez | §15.4, §3 | P2 | ✅ `notifications`, `/v1/audit?since=` |
| K7 | **Uyum eşlemesi**: bulgulara CWE ve OWASP Top 10 etiketi; kanıt belgesinde SOC 2 CC8.1, ISO 27001 A.8.28 / A.8.32 kontrol eşlemesi | Kurumsal SAST ürünleri | Eşleme kanıt belgesine ve control plane'e girer | §6.1.7 | P2 | ✅ evidence `frameworks`, CWE/OWASP, SARIF etiketleri |
| K8 | **Teşhis paketi**: `qualityagent doctor --bundle` ile secret ve kaynak kod içermeyen destek paketi | Kurumsal destek standardı | Maskeleme testli | §21.4 | P2 | ✅ `doctor --bundle` |
| K9 | **Agent maliyeti**: gateway üzerinden token kullanımı oturuma yazılır; metriklerde agent başına token ve maliyet | Codacy Verity maliyet kontrolü | Bütçe aşımı policy ile turu durdurur | §21.2, §13 | P2 | ✅ gateway `usage`, `maxRepairTokens`, metrics `tokens` |
| K10 | **SSO (OIDC)**: control plane yöneticileri için OIDC ID token doğrulaması, grup → rol eşlemesi | Kurumsal standart | | §15.4 | P2 | ✅ `/v1/sso`, konsol PKCE girişi |
| K11 | **Triage hafızası / kural madenciliği**: tekrar eden waiver'lardan policy önerisi | Semgrep memories, Qodo Rules Miner | Öneri; uygulama yine insan onaylı waiver/policy ile | §12 | P3 | ✅ `policy suggest` |
| K12 | **Güvenlik borcu kampanyası**: legacy bulguları gruplar halinde agent'a düzeltme görevi olarak vermek | GitHub security campaigns | Her grup aynı gate'ten geçer | §13 | P3 | ✅ `campaign plan/next/status` |
| K13 | **Cross-repo etki** | Qodo, CodeRabbit | Tavsiye niteliğinde; gate kararına girmez | §6.1.4 | P3 | ✅ `impact --consumer` |

**Kapsam dışı bırakılanlar:** kendi LLM'imizle kod üretmek (AI CodeFix benzeri öneri motoru). QualityAgent düzeltmeyi
agent'a yaptırır ve bağımsız doğrular; plan §5'teki "Core agent değildir" ilkesine sadık kalınır.

## Kaynaklar

- [SonarQube Server AI features](https://docs.sonarsource.com/sonarqube-server/2026.6/project-administration/ai-features/overview), [What's new 2026.5](https://www.sonarsource.com/products/sonarqube/whats-new/2026-5/), [AI CodeFix](https://docs.sonarsource.com/sonarqube-server/2026.1/ai-capabilities/ai-codefix)
- [Snyk: developer guardrails for agentic workflows](https://docs.snyk.io/snyk-cli/developer-guardrails-for-agentic-workflows), [Snyk AI Security Fabric](https://snyk.io/news/snyk-ai-security-fabric), [Snyk Evo](https://snyk.io/news/snyk-launches-evo-agentic-development-security/)
- [Codacy Guardrails](https://codacy.com/guardrails), [Codacy AI Risk Hub](https://www.codacy.com/ai-risk-hub?hsLang=en)
- [Qodo governance (Help Net Security)](https://www.helpnetsecurity.com/2026/06/24/qodo-ai-generated-code-governance/), [Qodo rule system](https://www.qodo.ai/blog/introducing-qodo-rule-system/), [Futurum: Qodo 3.0](https://futurumgroup.com/insights/qodo-30-puts-governance-at-the-center-of-agentic-code/)
- [Semgrep MCP server](https://semgrep.dev/blog/2026/semgrep-mcp-server), [Semgrep Assistant](https://semgrep.dev/docs/semgrep-assistant/overview)
- [Checkmarx Developer Assist](https://www.checkmarx.com/product/developer-assist/), [SD Times: self-healing AppSec](https://sdtimes.com/appsec/checkmarx-unveils-self-healing-application-security-in-assist-agent-family/)
- [GitHub agentic autofix GA](https://github.blog/changelog/2026-10-15-agentic-autofix-for-code-scanning-alerts-general-availability), [Security campaigns](https://github.blog/security/application-security/found-means-fixed-reduce-security-debt-at-scale-with-github-security-campaigns/)
- [CodeRabbit pre-merge checks](https://docs.coderabbit.ai/pr-reviews/pre-merge-checks), [CodeRabbit agentic change management](https://coderabbit.ai/blog/introducing-agentic-change-management)
- [Endor Labs AURI](https://www.endorlabs.com/auri), [The New Stack: AI security agents](https://thenewstack.io/ai-security-agents-combat-ai-generated-code-risks/)
- [Veracode Fix](https://veracode.com/products/fix), [Veracode AI-generated code defense](https://www.veracode.com/ai-solutions/)
- [Apiiro Guardian Agent](https://apiiro.com/blog/apiiro-guardian-agent/), [SiliconANGLE](https://siliconangle.com/2026/01/28/apiiro-introduces-guardian-agent-secure-ai-driven-software-development/)
- [Git AI](https://github.com/acunniffe/git-ai), [whogitit](https://docs.rs/crate/whogitit/latest/source/docs/src/introduction.md), [Thoughtworks Radar: Git AI](https://www.thoughtworks.com/en-au/radar/tools/git-ai)
