//! Yerleşik secret detection provider'ı (platform §6.3 "Secret Detection Agent", Tier 0).
//!
//! Harici araç gerektirmez ve deterministiktir. İki tür kural vardır:
//!
//! 1. **Bilinen token biçimleri:** AWS, GitHub, GitLab, Slack, Stripe, Google, OpenAI,
//!    Anthropic anahtarları, özel anahtar blokları, JWT'ler ve parola içeren bağlantı
//!    adresleri. Biçimleri kendine özgü olduğundan yanlış pozitif oranı düşüktür.
//! 2. **Sabit kimlik bilgisi ataması:** adı `password`, `secret`, `token`, `apiKey` gibi
//!    olan bir değişkene ya da anahtara verilmiş, yeterince rastgele görünen bir değişmez.
//!
//! Bulgu mesajları gizli değeri **içermez**; değer log'a, audit'e ya da LLM'e bulgu
//! metni üzerinden taşınmaz. Satır içi bastırma yorumları bilinçli olarak desteklenmez.

use async_trait::async_trait;
use qa_domain::*;
use qa_provider::{AnalyzerProvider, ProviderDescriptor, ProviderError};
use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

pub const PROVIDER_ID: &str = "secrets";
const TOOL: &str = "qualityagent-secrets";

struct Rule {
    id: &'static str,
    re: Regex,
    what: &'static str,
}

#[allow(clippy::expect_used)]
fn rule(id: &'static str, pattern: &str, what: &'static str) -> Rule {
    Rule { id, re: Regex::new(pattern).expect("secret kuralı geçerli bir regex"), what }
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        rule("secrets:aws-access-key", r"\b(?:AKIA|ASIA|ABIA|ACCA)[0-9A-Z]{16}\b", "AWS access key"),
        rule(
            "secrets:aws-secret-key",
            r#"(?i)aws.{0,20}(?:secret|private).{0,20}["'=:\s]["']?[A-Za-z0-9/+]{40}\b"#,
            "AWS secret access key",
        ),
        rule("secrets:github-token", r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{60,})\b", "GitHub token"),
        rule("secrets:gitlab-token", r"\bglpat-[A-Za-z0-9_\-]{20,}\b", "GitLab personal access token"),
        rule("secrets:slack-token", r"\bxox[abposr]-[A-Za-z0-9-]{10,}\b", "Slack token"),
        rule("secrets:slack-webhook", r"https://hooks\.slack\.com/services/[A-Za-z0-9/_-]{20,}", "Slack webhook URL"),
        rule("secrets:stripe-key", r"\b(?:sk|rk)_(?:live|test)_[A-Za-z0-9]{16,}\b", "Stripe secret key"),
        rule("secrets:google-api-key", r"\bAIza[0-9A-Za-z_\-]{35}\b", "Google API key"),
        rule("secrets:anthropic-key", r"\bsk-ant-[A-Za-z0-9_\-]{32,}", "Anthropic API key"),
        rule("secrets:openai-key", r"\bsk-(?:proj-|svcacct-|admin-)?[A-Za-z0-9_\-]{32,}", "OpenAI API key"),
        rule("secrets:npm-token", r"\bnpm_[A-Za-z0-9]{36}\b", "npm access token"),
        rule("secrets:private-key", r"-----BEGIN (?:RSA |EC |DSA |OPENSSH |PGP |ENCRYPTED )?PRIVATE KEY(?: BLOCK)?-----", "private key"),
        rule("secrets:jwt", r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}", "JSON Web Token"),
        rule(
            "secrets:credentials-in-url",
            r#"\b[a-zA-Z][a-zA-Z0-9+.\-]{1,20}://[^\s:/@'"`]{1,64}:[^\s:/@'"`$]{3,128}@[^\s'"`]+"#,
            "connection URL with an embedded password",
        ),
    ]
});

/// Atama: `<ad> <işleç> <değer>`. Ad, kimlik bilgisi çağrıştıran bir parça içermelidir.
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(
        r#"(?i)([A-Za-z0-9_.\-]*(?:password|passwd|passphrase|pwd|secret|token|api[_\-]?key|apikey|access[_\-]?key|private[_\-]?key|client[_\-]?secret|auth[_\-]?key|credentials?)[A-Za-z0-9_.\-]*)["']?\s*(?::=|=>|==|=|:)\s*(?:"([^"\n]*)"|'([^'\n]*)'|`([^`\n]*)`|([^\s,;#]+))"#,
    )
    .expect("atama regex'i geçerli")
});

/// Adı bu son eklerden biriyle biten değişkenler kimlik bilgisinin kendisi değil, ona dair
/// bir meta veridir (ör. `tokenType`, `secretName`, `passwordField`).
const NAME_SUFFIX_EXCLUSIONS: &[&str] = &[
    "name",
    "names",
    "id",
    "ids",
    "type",
    "types",
    "url",
    "uri",
    "path",
    "file",
    "header",
    "field",
    "label",
    "prefix",
    "length",
    "count",
    "env",
    "var",
    "regex",
    "pattern",
    "hint",
    "policy",
    "expiry",
    "expires",
    "ttl",
    "endpoint",
    "placeholder",
    "format",
    "len",
    "min",
    "max",
    "required",
    "provider",
    "store",
    "manager",
    "service",
    "class",
    "kind",
];

/// Açıkça yer tutucu olan değerler.
const PLACEHOLDER_MARKERS: &[&str] = &[
    "${",
    "{{",
    "<",
    "process.env",
    "os.environ",
    "getenv",
    "your_",
    "your-",
    "example",
    "placeholder",
    "changeme",
    "change_me",
    "xxxx",
    "****",
    "redacted",
    "dummy",
    "todo",
    "replace",
    "insert",
    "secret_here",
    "_here",
];

/// Tırnaksız değerlerin de kimlik bilgisi sayıldığı konfigürasyon dosyaları.
fn is_config_file(rel: &str) -> bool {
    let name = Path::new(rel).file_name().and_then(|n| n.to_str()).unwrap_or("").to_ascii_lowercase();
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    name.starts_with(".env")
        || name.ends_with(".env")
        || matches!(ext.as_str(), "env" | "properties" | "ini" | "cfg" | "conf" | "toml" | "yaml" | "yml" | "npmrc" | "netrc")
}

/// Karakter başına Shannon entropisi (bit).
fn entropy(s: &str) -> f64 {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() {
        return 0.0;
    }
    let mut counts = std::collections::BTreeMap::new();
    for c in &chars {
        *counts.entry(*c).or_insert(0usize) += 1;
    }
    let n = chars.len() as f64;
    counts.values().map(|&c| c as f64 / n).map(|p| -p * p.log2()).sum()
}

fn looks_like_hardcoded_secret(name: &str, value: &str, quoted: bool) -> bool {
    let lname = name.to_ascii_lowercase();
    if NAME_SUFFIX_EXCLUSIONS.iter().any(|s| lname.ends_with(s)) {
        return false;
    }
    let v = value.trim();
    let lv = v.to_ascii_lowercase();
    if v.chars().count() < 8 || v.contains(char::is_whitespace) {
        return false;
    }
    if PLACEHOLDER_MARKERS.iter().any(|m| lv.contains(m)) {
        return false;
    }
    if !quoted && (v.starts_with('$') || v.starts_with('%') || v.contains('(') || v.contains('[')) {
        return false;
    }
    // Kimlik bilgisi taşımayan URL ve yollar (kimlik bilgili URL'leri ayrı kural yakalar).
    if lv.starts_with("http://") || lv.starts_with("https://") || v.starts_with('/') || v.starts_with("./") {
        return false;
    }
    entropy(v) >= 3.0
}

fn finding(req: &AnalysisRequest, rel: &str, line: u32, id: &str, severity: Severity, message: String) -> Finding {
    Finding {
        id: String::new(),
        source: FindingSource {
            provider: PROVIDER_ID.into(),
            tool: TOOL.into(),
            engine_version: Some(env!("CARGO_PKG_VERSION").into()),
            rule_id: id.into(),
        },
        category: FindingCategory::Vulnerability,
        severity,
        confidence: if id == "secrets:hardcoded-credential" { Confidence::Medium } else { Confidence::High },
        status: FindingStatus::Open,
        is_new: false,
        baseline_match: BaselineMatch::Unknown,
        location: Location { path: rel.into(), start_line: Some(line), end_line: Some(line) },
        message,
        snapshot_id: Some(req.snapshot_id.clone()),
        provider_issue_id: None,
        remediation: RemediationHint {
            allowed: true,
            scope: "finding-location-and-required-dependencies".into(),
            guidance: Some(
                "Remove the secret from source code and read it at runtime from configuration, an environment variable \
                 or a secret store. Treat the exposed value as compromised and rotate it."
                    .into(),
            ),
        },
        raw: None,
    }
}

/// Tek bir dosyanın içeriğini tarar. Bir satırda birden çok kural eşleşirse en özgül
/// kural (bilinen biçim) raporlanır; aynı satır için genel atama kuralı tekrar raporlanmaz.
pub fn scan(req: &AnalysisRequest, rel: &str, content: &str) -> Vec<Finding> {
    let config = is_config_file(rel);
    let mut out = vec![];
    for (i, line) in content.lines().enumerate() {
        let n = i as u32 + 1;
        let mut hit = false;
        for r in RULES.iter() {
            if r.re.is_match(line) {
                out.push(finding(
                    req,
                    rel,
                    n,
                    r.id,
                    Severity::Blocker,
                    format!("Hard-coded {} found. Do not commit credentials to source code.", r.what),
                ));
                hit = true;
                break;
            }
        }
        if hit {
            continue;
        }
        for c in ASSIGNMENT.captures_iter(line) {
            let name = c.get(1).map_or("", |m| m.as_str());
            let (value, quoted) = match (c.get(2).or(c.get(3)).or(c.get(4)), c.get(5)) {
                (Some(q), _) => (q.as_str(), true),
                (None, Some(u)) if config => (u.as_str(), false),
                _ => continue,
            };
            if looks_like_hardcoded_secret(name, value, quoted) {
                out.push(finding(
                    req,
                    rel,
                    n,
                    "secrets:hardcoded-credential",
                    Severity::Critical,
                    format!("Hard-coded credential assigned to '{name}'. Do not commit credentials to source code."),
                ));
                break;
            }
        }
    }
    out
}

#[derive(Default)]
pub struct SecretsProvider;

impl SecretsProvider {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl AnalyzerProvider for SecretsProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: PROVIDER_ID.into(),
            display_name: "Secret detection".into(),
            tool: TOOL.into(),
            category: "security".into(),
        }
    }

    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            file_analysis: true,
            project_analysis: false,
            issue_details: false,
            quality_gate: false,
            supported_languages: vec!["*".into()],
            // Kural setinin tamamı her ortamda aynıdır ve disk içeriği okunur; IDE'ye bağlı
            // kısmi bir analiz değildir. Bu yüzden sunucu analizine eşdeğer güvence bildirir.
            assurance_level: AssuranceLevel::ServerAnalysis,
            reads_disk_content: Tri::True,
        })
    }

    async fn analyze(&self, req: &AnalysisRequest) -> Result<AnalysisResult, ProviderError> {
        let started_at = Timestamp::now();
        let root = Path::new(&req.root);
        let mut findings = vec![];
        let mut analyzed = vec![];
        let mut skipped = vec![];
        for rel in &req.files {
            match std::fs::read(root.join(rel)) {
                Ok(bytes) => match String::from_utf8(bytes) {
                    Ok(text) => {
                        findings.extend(scan(req, rel, &text));
                        analyzed.push(rel.clone());
                    }
                    // İkili dosyalar metin tabanlı secret taramasının kapsamı dışındadır.
                    Err(_) => skipped.push(SkippedFile { path: rel.clone(), reason: "binary file".into(), not_applicable: true }),
                },
                // Silinmiş dosyada taranacak içerik yoktur.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    skipped.push(SkippedFile { path: rel.clone(), reason: "file does not exist".into(), not_applicable: true })
                }
                Err(e) => skipped.push(SkippedFile { path: rel.clone(), reason: e.to_string(), not_applicable: false }),
            }
        }
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: PROVIDER_ID.into(),
            assurance_level: AssuranceLevel::ServerAnalysis,
            snapshot_id: req.snapshot_id.clone(),
            completed: true,
            analyzed_files: analyzed,
            skipped_files: skipped,
            findings,
            started_at,
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn req() -> AnalysisRequest {
        AnalysisRequest { session_id: None, snapshot_id: SnapshotId("s".into()), root: "/".into(), files: vec![], base_ref: None }
    }

    fn rules(rel: &str, text: &str) -> Vec<String> {
        scan(&req(), rel, text).into_iter().map(|f| f.source.rule_id).collect()
    }

    #[test]
    fn known_token_formats_are_detected() {
        let cases = [
            ("const k = \"AKIAIOSFODNN7EXAMPLE\";", "secrets:aws-access-key"),
            ("token = 'ghp_0123456789abcdefghijABCDEFGHIJ012345'", "secrets:github-token"),
            ("export const API_TOKEN = \"sk_live_9f8a7b6c5d4e3f2a1b\";", "secrets:stripe-key"),
            ("key: AIzaSyA1234567890abcdefghijklmnopqrstuv", "secrets:google-api-key"),
            ("-----BEGIN RSA PRIVATE KEY-----", "secrets:private-key"),
            ("url = \"postgres://admin:S3cr3tPw@db.internal:5432/app\"", "secrets:credentials-in-url"),
            ("x = 'xoxb-123456789012-abcdefghij'", "secrets:slack-token"),
            ("const a = 'sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789'", "secrets:anthropic-key"),
        ];
        for (line, want) in cases {
            assert_eq!(rules("a.js", line), vec![want.to_string()], "{line}");
        }
    }

    #[test]
    fn findings_never_contain_the_secret_value() {
        let f = scan(&req(), "a.js", "const API_TOKEN = \"sk_live_9f8a7b6c5d4e3f2a1b\";");
        assert!(!f[0].message.contains("sk_live"));
        let f = scan(&req(), "a.js", "const dbPassword = \"Tr0ub4dor&3xK\";");
        assert!(!f[0].message.contains("Tr0ub4dor"));
    }

    #[test]
    fn hardcoded_credential_assignments_are_detected() {
        for line in [
            "const dbPassword = \"Tr0ub4dor&3xK\";",
            "password: 'P@ssw0rd!2024x'",
            "\"client_secret\": \"9a8b7c6d5e4f3a2b1c\"",
            "self.api_key = \"a8f5f167f44f4964e6c998dee827110c\"",
        ] {
            assert_eq!(rules("a.js", line), vec!["secrets:hardcoded-credential".to_string()], "{line}");
        }
        assert_eq!(rules(".env", "DB_PASSWORD=Tr0ub4dor3xKq"), vec!["secrets:hardcoded-credential".to_string()]);
    }

    #[test]
    fn ordinary_code_is_not_flagged() {
        for line in [
            "const token = getToken(req);",
            "password: string;",
            "const password = process.env.DB_PASSWORD;",
            "password = os.environ[\"DB_PASSWORD\"]",
            "const tokenType = \"Bearer\";",
            "const secretName = \"my-app-database-secret\";",
            "throw new Error(\"Invalid token provided\");",
            "const password = \"changeme\";",
            "apiKey: \"<your-api-key>\"",
            "DB_PASSWORD=${DB_PASSWORD}",
            "const authUrl = \"https://login.example.com/oauth/token\";",
            "if (token === expected) { return true; }",
        ] {
            assert!(rules("a.ts", line).is_empty(), "{line}");
        }
        // Tırnaksız değerler yalnızca konfigürasyon dosyalarında değerlendirilir.
        assert!(rules("a.js", "let secret = computeSecretFromSeed").is_empty());
    }

    #[tokio::test]
    async fn binary_and_missing_files_are_out_of_scope() {
        let dir = std::env::temp_dir().join(format!("qa-secrets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("img.bin"), [0xffu8, 0xfe, 0x00, 0x81]).unwrap();
        std::fs::write(dir.join("ok.js"), "const x = 1;\n").unwrap();
        let req = AnalysisRequest {
            session_id: None,
            snapshot_id: SnapshotId("s".into()),
            root: dir.to_string_lossy().into(),
            files: vec!["img.bin".into(), "ok.js".into(), "gone.js".into()],
            base_ref: None,
        };
        let r = SecretsProvider::new().analyze(&req).await.unwrap();
        assert!(r.completed);
        assert_eq!(r.analyzed_files, vec!["ok.js".to_string()]);
        assert!(r.skipped_files.iter().all(|s| s.not_applicable));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
