//! Uyum eşlemesi (platform §6.1 "Compliance & Evidence Agent"): bulgu → CWE → OWASP Top 10 (2021)
//! ve OWASP Top 10 for LLM Applications (2025). Eşleme deterministik bir tablodur; kaynak:
//! SonarSource kural açıklamalarındaki CWE alanları, MITRE CWE ve OWASP'ın CWE eşlemeleri.
//! OWASP 2021 listesinden sonra tanımlanan CWE'ler (CWE-1395, CWE-1357, CWE-1427) kapsadıkları
//! kategoriye göre atanmıştır; bu atamalar resmi eşleme değildir.

use qa_domain::Finding;

/// Kural kimliği (ya da öneki) → CWE.
const RULES: &[(&str, &str)] = &[
    // SonarQube (javascript:, typescript:, python:, java:… öneki atılarak karşılaştırılır)
    ("S1523", "CWE-95"),
    ("S4790", "CWE-328"),
    ("S2068", "CWE-798"),
    ("S6418", "CWE-798"),
    ("S3649", "CWE-89"),
    ("S2077", "CWE-89"),
    ("S5131", "CWE-79"),
    ("S5247", "CWE-79"),
    ("S2076", "CWE-78"),
    ("S4721", "CWE-78"),
    ("S5332", "CWE-319"),
    ("S4423", "CWE-326"),
    ("S4426", "CWE-326"),
    ("S5542", "CWE-327"),
    ("S5547", "CWE-327"),
    ("S2245", "CWE-338"),
    ("S5144", "CWE-918"),
    ("S2083", "CWE-22"),
    ("S6096", "CWE-22"),
    ("S4830", "CWE-295"),
    ("S5527", "CWE-297"),
    ("S2612", "CWE-732"),
    ("S4507", "CWE-489"),
    ("S5146", "CWE-601"),
    ("S2631", "CWE-1333"),
    ("S5852", "CWE-1333"),
    ("S5042", "CWE-409"),
    ("S2755", "CWE-611"),
    ("S5135", "CWE-502"),
    ("S4502", "CWE-352"),
    ("S5122", "CWE-942"),
    // QualityAgent kuralları
    ("qa:sql-injection", "CWE-89"),
    ("qa:no-eval", "CWE-95"),
    ("secrets:", "CWE-798"),
    ("osv:malicious-package", "CWE-506"),
    ("osv:", "CWE-1395"),
    ("dependency:typosquat", "CWE-1357"),
    ("dependency:not-found", "CWE-1357"),
    ("dependency:too-new", "CWE-1357"),
    ("dependency:not-allowed", "CWE-1357"),
    ("dependency:denied", "CWE-1357"),
    ("agent-guard:hidden-unicode", "CWE-1007"),
    ("agent-guard:suspicious-instruction", "CWE-1427"),
    ("agent-guard:control-file", "CWE-269"),
    ("agent-guard:mcp-server-not-allowed", "CWE-829"),
    ("agent-guard:model-endpoint-not-allowed", "CWE-359"),
    ("iac:", "CWE-16"),
];

/// CWE → OWASP Top 10 (2021) kategorisi.
const OWASP: &[(&str, &str)] = &[
    ("CWE-22", "A01:2021 Broken Access Control"),
    ("CWE-269", "A01:2021 Broken Access Control"),
    ("CWE-352", "A01:2021 Broken Access Control"),
    ("CWE-359", "A01:2021 Broken Access Control"),
    ("CWE-601", "A01:2021 Broken Access Control"),
    ("CWE-732", "A01:2021 Broken Access Control"),
    ("CWE-295", "A02:2021 Cryptographic Failures"),
    ("CWE-297", "A02:2021 Cryptographic Failures"),
    ("CWE-319", "A02:2021 Cryptographic Failures"),
    ("CWE-326", "A02:2021 Cryptographic Failures"),
    ("CWE-327", "A02:2021 Cryptographic Failures"),
    ("CWE-328", "A02:2021 Cryptographic Failures"),
    ("CWE-338", "A02:2021 Cryptographic Failures"),
    ("CWE-78", "A03:2021 Injection"),
    ("CWE-79", "A03:2021 Injection"),
    ("CWE-89", "A03:2021 Injection"),
    ("CWE-95", "A03:2021 Injection"),
    ("CWE-1007", "A04:2021 Insecure Design"),
    ("CWE-16", "A05:2021 Security Misconfiguration"),
    ("CWE-489", "A05:2021 Security Misconfiguration"),
    ("CWE-611", "A05:2021 Security Misconfiguration"),
    ("CWE-942", "A05:2021 Security Misconfiguration"),
    ("CWE-1395", "A06:2021 Vulnerable and Outdated Components"),
    ("CWE-1357", "A06:2021 Vulnerable and Outdated Components"),
    ("CWE-798", "A07:2021 Identification and Authentication Failures"),
    ("CWE-502", "A08:2021 Software and Data Integrity Failures"),
    ("CWE-506", "A08:2021 Software and Data Integrity Failures"),
    ("CWE-829", "A08:2021 Software and Data Integrity Failures"),
    ("CWE-918", "A10:2021 Server-Side Request Forgery"),
];

/// CWE → OWASP Top 10 for LLM Applications (2025).
const OWASP_LLM: &[(&str, &str)] = &[
    ("CWE-1427", "LLM01:2025 Prompt Injection"),
    ("CWE-1007", "LLM01:2025 Prompt Injection"),
    ("CWE-359", "LLM02:2025 Sensitive Information Disclosure"),
    ("CWE-1357", "LLM03:2025 Supply Chain"),
    ("CWE-829", "LLM03:2025 Supply Chain"),
    ("CWE-269", "LLM06:2025 Excessive Agency"),
];

/// Bulgunun CWE'si: önce sağlayıcının verdiği (SAST `raw.cwe`), sonra kural tablosu.
pub fn cwe(f: &Finding) -> Option<String> {
    if let Some(c) = f.raw.as_ref().and_then(|r| r["cwe"].as_str()).filter(|c| c.starts_with("CWE-")) {
        return Some(c.to_owned());
    }
    let rule = f.source.rule_id.as_str();
    let short = rule.rsplit(':').next().unwrap_or(rule);
    RULES
        .iter()
        .find(|(k, _)| *k == rule || (k.starts_with('S') && *k == short) || (k.ends_with(':') && rule.starts_with(k)))
        .map(|(_, c)| (*c).to_owned())
}

pub fn owasp(cwe: &str) -> Option<&'static str> {
    OWASP.iter().find(|(c, _)| *c == cwe).map(|(_, o)| *o)
}

pub fn owasp_llm(cwe: &str) -> Option<&'static str> {
    OWASP_LLM.iter().find(|(c, _)| *c == cwe).map(|(_, o)| *o)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_domain::*;

    fn f(rule: &str, raw: Option<serde_json::Value>) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: "p".into(), tool: "t".into(), engine_version: None, rule_id: rule.into() },
            category: FindingCategory::Vulnerability,
            severity: Severity::Critical,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: true,
            baseline_match: BaselineMatch::None,
            location: Location { path: "a".into(), start_line: None, end_line: None },
            message: String::new(),
            snapshot_id: None,
            provider_issue_id: None,
            remediation: RemediationHint::default(),
            raw,
        }
    }

    #[test]
    fn rules_map_to_cwe_and_owasp() {
        assert_eq!(cwe(&f("javascript:S4790", None)).as_deref(), Some("CWE-328"));
        assert_eq!(cwe(&f("python:S2068", None)).as_deref(), Some("CWE-798"));
        assert_eq!(cwe(&f("osv:GHSA-xxxx", None)).as_deref(), Some("CWE-1395"));
        assert_eq!(cwe(&f("osv:malicious-package", None)).as_deref(), Some("CWE-506"));
        assert_eq!(cwe(&f("semgrep.rule", Some(serde_json::json!({"cwe": "CWE-78"})))).as_deref(), Some("CWE-78"));
        assert_eq!(cwe(&f("javascript:S1186", None)), None, "maintainability rules have no CWE");
        assert_eq!(owasp("CWE-89"), Some("A03:2021 Injection"));
        assert_eq!(owasp_llm(&cwe(&f("agent-guard:suspicious-instruction", None)).unwrap()), Some("LLM01:2025 Prompt Injection"));
        // ReDoS ve sıkıştırma bombası OWASP Top 10'da bir kategoriye eşlenmez; diğer her kural bir
        // OWASP (web ya da LLM) kategorisine eşlenir.
        for (_, c) in RULES.iter().filter(|(_, c)| !["CWE-1333", "CWE-409"].contains(c)) {
            assert!(owasp(c).is_some() || owasp_llm(c).is_some(), "{c}");
        }
    }
}
