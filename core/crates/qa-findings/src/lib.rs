//! Finding fingerprint ve baseline karşılaştırma (MVP §7, platform §12).
//!
//! Satır numarasına güvenilmez: AI kod eklediğinde satırlar kayar. Kimlik;
//! kural + yol + maskelenmiş mesaj + satır içeriği + ±2 satır bağlamından
//! üretilir. Karşılaştırma iki aşamalıdır (tam / gevşek) ve çoklu küme
//! (multiset) mantığıyla yapılır: aynı kuraldan iki issue varken biri
//! eklendiyse fazlası "yeni" sayılır.

pub mod compliance;

use qa_domain::{BaselineMatch, ChangeSet, Finding};
use qa_policy::{BaselineUnavailable, NewIssuePolicy, QualityPolicy};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::LazyLock;

pub const CONTEXT_RADIUS: usize = 2;

static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"'[^']*'|"[^"]*"|`[^`]*`"#).expect("regex"));
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("regex"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").expect("regex"));

/// Mesajdaki değişken kısımları (tırnaklı isimler, sayılar) maskeler.
pub fn normalize_message(m: &str) -> String {
    let m = QUOTED.replace_all(m, "?");
    let m = NUMBERS.replace_all(&m, "#");
    SPACES.replace_all(m.trim(), " ").into_owned()
}

fn norm_line(l: &str) -> String {
    SPACES.replace_all(l.trim(), " ").into_owned()
}

fn sha(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0x1f]);
    }
    hex::encode(h.finalize())
}

/// Fingerprint bileşenleri. `loose_key` gevşek eşleşme için kullanılır.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    pub id: String,
    pub loose_key: String,
}

/// `content`: bulgunun dosyasının içeriği (analiz edilen sürüm). Yoksa satır
/// bileşenleri boş kalır ve eşleşme yalnızca kural+yol+mesaja dayanır.
pub fn fingerprint(f: &Finding, path: &str, content: Option<&str>) -> Fingerprint {
    let msg = normalize_message(&f.message);
    let (line_hash, ctx_hash) = match (content, f.location.start_line) {
        (Some(c), Some(line)) if line > 0 => {
            let lines: Vec<&str> = c.lines().collect();
            let i = (line as usize).saturating_sub(1).min(lines.len().saturating_sub(1));
            let lh = lines.get(i).map(|l| sha(&[&norm_line(l)])).unwrap_or_default();
            let lo = i.saturating_sub(CONTEXT_RADIUS);
            let hi = (i + CONTEXT_RADIUS + 1).min(lines.len());
            let ctx: Vec<String> = lines.get(lo..hi).unwrap_or(&[]).iter().map(|l| norm_line(l)).collect();
            (lh, sha(&[&ctx.join("\n")]))
        }
        _ => (String::new(), String::new()),
    };
    let rule = &f.source.rule_id;
    let loose_key = sha(&[rule, path, &msg, &line_hash]);
    let id = format!("fp:{}", &sha(&[rule, path, &msg, &line_hash, &ctx_hash])[..32]);
    Fingerprint { id, loose_key }
}

/// Bir bulgunun sınıflandırılmış hali.
#[derive(Clone, Debug, PartialEq)]
pub struct Classified {
    pub finding: Finding,
    pub blocking: bool,
    /// Engelleyiciyse nedeni (feedback ve audit için).
    pub reason: Option<String>,
}

/// Bir dosyanın baseline bilgisi.
#[derive(Clone, Debug, Default)]
pub struct FileBaseline {
    /// Başlangıç sürümündeki bulgular. `None` = baseline üretilemedi.
    pub findings: Option<Vec<Finding>>,
    /// Başlangıç sürümünün içeriği (fingerprint için).
    pub content: Option<String>,
}

/// Proje düzeyindeki kontroller (build, test, coverage) için baseline: her değişen dosyanın
/// tabanında bulgu yoktur. Bu kontrollerin dosyaya bağlı bulguları (ör. coverage'ı eksik yeni
/// satırlar) tanımı gereği değişikliğe aittir ve engeller.
pub fn empty_baselines(files: &[String]) -> BTreeMap<String, FileBaseline> {
    files.iter().map(|f| (f.clone(), FileBaseline { findings: Some(vec![]), content: None })).collect()
}

#[derive(Clone, Debug, Default)]
pub struct Comparison {
    pub classified: Vec<Classified>,
    /// Waiver'la engellemesi kaldırılan bulgular: (bulgu kimliği, waiver kimliği).
    pub waived: Vec<(String, String)>,
    /// Baseline üretilemeyen ve `BlockUntilBaseline` nedeniyle karar verilemeyen dosyalar.
    pub baseline_missing: Vec<String>,
    /// Kademeli zorlama: engelleyecekken yalnızca raporlanan bulgular.
    pub reported: Vec<Finding>,
}

/// `*` jokerli eşleşme.
fn wildcard(pattern: &str, s: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == s;
    }
    let mut rest = s;
    for (i, p) in parts.iter().enumerate() {
        if i == 0 {
            let Some(r) = rest.strip_prefix(p) else { return false };
            rest = r;
        } else if i == parts.len() - 1 {
            return rest.ends_with(p);
        } else {
            let Some(at) = rest.find(p) else { return false };
            rest = &rest[at + p.len()..];
        }
    }
    true
}

/// Bulgu `reportOnly` listesindeki bir sağlayıcıya ya da kurala mı ait.
pub fn report_only(patterns: &[String], f: &Finding) -> bool {
    patterns.iter().any(|p| *p == f.source.provider || wildcard(p, &f.source.rule_id))
}

impl Comparison {
    pub fn blocking(&self) -> impl Iterator<Item = &Classified> {
        self.classified.iter().filter(|c| c.blocking)
    }

    /// Etkin waiver'larla karşılanan engelleyen bulguların engelini kaldırır.
    /// `reportOnly` kapsamındaki engelleyici bulguları raporlanan bulgulara taşır.
    pub fn apply_report_only(&mut self, patterns: &[String]) {
        if patterns.is_empty() {
            return;
        }
        for c in self.classified.iter_mut().filter(|c| c.blocking) {
            if report_only(patterns, &c.finding) {
                c.blocking = false;
                c.reason = Some("report-only".into());
                self.reported.push(c.finding.clone());
            }
        }
    }

    pub fn apply_waivers(&mut self, set: &qa_policy::waivers::WaiverSet) {
        if set.is_empty() {
            return;
        }
        for c in self.classified.iter_mut().filter(|c| c.blocking) {
            if let Some(w) = set.find(&c.finding.source.rule_id, &c.finding.location.path) {
                c.blocking = false;
                c.reason = Some(format!("waived:{}", w.id));
                self.waived.push((c.finding.id.clone(), w.id.clone()));
            }
        }
    }
}

/// Candidate bulgularını baseline ile karşılaştırır ve policy'ye göre engelleyici
/// olanları işaretler.
///
/// - `candidate`: candidate snapshot'ındaki bulgular (dosya yolu → içerik ile).
/// - `baselines`: değişen her dosyanın *yeni* yolu → başlangıç sürümü bilgisi.
///   Yeni eklenen dosyalar için boş bulgu listesi verilmelidir.
pub fn compare(
    candidate: &[Finding],
    candidate_content: &BTreeMap<String, String>,
    baselines: &BTreeMap<String, FileBaseline>,
    changes: &ChangeSet,
    policy: &QualityPolicy,
) -> Comparison {
    let mut out = Comparison::default();
    let mut missing: BTreeSet<String> = BTreeSet::new();

    // Baseline çoklu kümeleri: (yeni yol) → exact/loose sayaçları.
    let mut exact: HashMap<(String, String), usize> = HashMap::new();
    let mut loose: HashMap<(String, String), usize> = HashMap::new();
    for (path, b) in baselines {
        if let Some(fs) = &b.findings {
            for f in fs {
                // Rename edilmiş dosyada baseline bulgusu yeni yol adıyla eşlenir.
                let fp = fingerprint(f, path, b.content.as_deref());
                *exact.entry((path.clone(), fp.id)).or_default() += 1;
                *loose.entry((path.clone(), fp.loose_key)).or_default() += 1;
            }
        }
    }

    for f in candidate {
        let path = f.location.path.clone();
        let fp = fingerprint(f, &path, candidate_content.get(&path).map(String::as_str));
        let mut finding = f.clone();
        finding.id = fp.id.clone();
        let changed = changes.get(&path);
        let touched = changed.is_some();
        let sev_blocks = policy.is_blocking_severity(f.severity);

        let baseline = baselines.get(&path);
        let has_baseline = baseline.is_some_and(|b| b.findings.is_some());

        // Proje kapsamlı bulgu (derleme/test hatası): değişiklik sonrası geçmesi gerekir; taban da
        // kırıksa waiver ile kabul edilir.
        let project = path == qa_domain::PROJECT_SCOPE;
        let m = if project {
            BaselineMatch::None
        } else if !touched {
            // Değişmemiş dosyadaki bulgu: oturum getirmedi.
            BaselineMatch::Exact
        } else if !has_baseline {
            BaselineMatch::Unknown
        } else if take(&mut exact, &path, &fp.id) {
            // Tam eşleşmede gevşek sayaç da düşülür ki aynı baseline bulgusu iki kez kullanılmasın.
            take(&mut loose, &path, &fp.loose_key);
            BaselineMatch::Exact
        } else if take(&mut loose, &path, &fp.loose_key) {
            BaselineMatch::Fuzzy
        } else {
            BaselineMatch::None
        };
        finding.baseline_match = m;
        finding.is_new = m == BaselineMatch::None;

        let in_changed_region = changed.is_some_and(|c| f.location.start_line.is_some_and(|l| c.line_changed(l)));

        let (blocking, reason) = match policy.new_issue_policy {
            _ if project => (true, Some("project-check-failed".into())),
            NewIssuePolicy::ZeroIssuesInTouchedFiles if touched => (true, Some("touched-file".into())),
            _ => match m {
                BaselineMatch::None => (true, Some("introduced-by-session".into())),
                BaselineMatch::Fuzzy if in_changed_region => (true, Some("persists-in-changed-region".into())),
                BaselineMatch::Unknown => match policy.baseline_unavailable {
                    BaselineUnavailable::FallbackToTouchedFiles => (true, Some("baseline-unavailable-fallback".into())),
                    BaselineUnavailable::BlockUntilBaseline => {
                        missing.insert(path.clone());
                        (false, None)
                    }
                },
                _ => (false, None),
            },
        };
        let blocking = blocking && sev_blocks && f.remediation.allowed;
        out.classified.push(Classified { finding, blocking, reason: if blocking { reason } else { None } });
    }

    // Baseline'ı olmayan ama bulgusu da olmayan değişmiş dosyalar: BlockUntilBaseline'da yine eksik kanıt.
    if policy.baseline_unavailable == BaselineUnavailable::BlockUntilBaseline && policy.new_issue_policy == NewIssuePolicy::ZeroNewIssues {
        for c in changes.analyzable() {
            if baselines.get(&c.path).is_none_or(|b| b.findings.is_none()) {
                missing.insert(c.path.clone());
            }
        }
    }
    out.baseline_missing = missing.into_iter().collect();
    out
}

fn take(m: &mut HashMap<(String, String), usize>, path: &str, key: &str) -> bool {
    match m.get_mut(&(path.to_owned(), key.to_owned())) {
        Some(n) if *n > 0 => {
            *n -= 1;
            true
        }
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use qa_domain::*;

    fn finding(rule: &str, path: &str, line: u32, msg: &str) -> Finding {
        Finding {
            id: String::new(),
            source: FindingSource { provider: "p".into(), tool: "t".into(), engine_version: None, rule_id: rule.into() },
            category: FindingCategory::Bug,
            severity: Severity::Major,
            confidence: Confidence::High,
            status: FindingStatus::Open,
            is_new: false,
            baseline_match: BaselineMatch::Unknown,
            location: Location { path: path.into(), start_line: Some(line), end_line: None },
            message: msg.into(),
            snapshot_id: None,
            provider_issue_id: None,
            remediation: RemediationHint::default(),
            raw: None,
        }
    }

    fn changes(path: &str, hunks: Vec<LineRange>) -> ChangeSet {
        ChangeSet { base_ref: "b".into(), files: vec![ChangedFile { path: path.into(), change: ChangeKind::Modified, hunks }] }
    }

    const BASE: &str = "a\nb\nlegacy();\nc\nd\n";
    // AI iki satır ekledi; legacy() satırı 3 → 5 kaydı, yeni sorunlu satır eklendi.
    const CAND: &str = "a\nnew1\nbad();\nb\nlegacy();\nc\nd\n";

    fn setup() -> (BTreeMap<String, String>, BTreeMap<String, FileBaseline>) {
        let cc = BTreeMap::from([("A.java".to_string(), CAND.to_string())]);
        let bl = BTreeMap::from([(
            "A.java".to_string(),
            FileBaseline { findings: Some(vec![finding("r1", "A.java", 3, "Remove 'legacy' call")]), content: Some(BASE.into()) },
        )]);
        (cc, bl)
    }

    #[test]
    fn message_masking() {
        assert_eq!(normalize_message("Rename 'foo'  to match 42"), "Rename ? to match #");
    }

    #[test]
    fn shifted_legacy_issue_is_not_new_but_added_issue_is() {
        // AT-09: değişiklik dışı eski issue ZERO_NEW_ISSUES altında engellemez.
        let (cc, bl) = setup();
        let cand = vec![finding("r1", "A.java", 5, "Remove 'legacy' call"), finding("r2", "A.java", 3, "Bad call")];
        let cmp = compare(&cand, &cc, &bl, &changes("A.java", vec![LineRange { start: 2, end: 3 }]), &QualityPolicy::default());
        let legacy = &cmp.classified[0];
        // Satır 3 → 5 kaydı ve ±2 bağlama yeni satır girdi: gevşek eşleşme; değişen hunk dışında olduğu için engellemez.
        assert_eq!(legacy.finding.baseline_match, BaselineMatch::Fuzzy);
        assert!(!legacy.blocking);
        let added = &cmp.classified[1];
        assert!(added.finding.is_new && added.blocking);
        assert!(cmp.baseline_missing.is_empty());
    }

    #[test]
    fn far_shift_keeps_exact_match() {
        let base = "l1\nl2\nl3\nl4\nlegacy();\nl6\nl7\n";
        let cand = "new\nl1\nl2\nl3\nl4\nlegacy();\nl6\nl7\n";
        let cc = BTreeMap::from([("A".to_string(), cand.to_string())]);
        let bl = BTreeMap::from([(
            "A".to_string(),
            FileBaseline { findings: Some(vec![finding("r", "A", 5, "m")]), content: Some(base.into()) },
        )]);
        let cmp =
            compare(&[finding("r", "A", 6, "m")], &cc, &bl, &changes("A", vec![LineRange { start: 1, end: 1 }]), &QualityPolicy::default());
        assert_eq!(cmp.classified[0].finding.baseline_match, BaselineMatch::Exact);
        assert!(!cmp.classified[0].blocking);
    }

    #[test]
    fn duplicate_rule_extra_occurrence_is_new() {
        let base = "x();\n";
        let cand = "x();\nx();\n";
        let cc = BTreeMap::from([("A".to_string(), cand.to_string())]);
        let bl = BTreeMap::from([(
            "A".to_string(),
            FileBaseline { findings: Some(vec![finding("r", "A", 1, "m")]), content: Some(base.into()) },
        )]);
        let cmp = compare(
            &[finding("r", "A", 1, "m"), finding("r", "A", 2, "m")],
            &cc,
            &bl,
            &changes("A", vec![LineRange { start: 2, end: 2 }]),
            &QualityPolicy::default(),
        );
        assert_eq!(cmp.blocking().count(), 1);
    }

    #[test]
    fn touched_files_policy_blocks_legacy_issue() {
        // AT-10
        let (cc, bl) = setup();
        let p = QualityPolicy { new_issue_policy: NewIssuePolicy::ZeroIssuesInTouchedFiles, ..Default::default() };
        let cmp = compare(&[finding("r1", "A.java", 5, "Remove 'legacy' call")], &cc, &bl, &changes("A.java", vec![]), &p);
        assert!(cmp.classified[0].blocking);
    }

    #[test]
    fn missing_baseline_is_reported_not_assumed_clean() {
        let cc = BTreeMap::from([("A".to_string(), "x\n".to_string())]);
        let bl = BTreeMap::from([("A".to_string(), FileBaseline { findings: None, content: None })]);
        let cmp = compare(&[], &cc, &bl, &changes("A", vec![]), &QualityPolicy::default());
        assert_eq!(cmp.baseline_missing, vec!["A".to_string()]);

        let p = QualityPolicy { baseline_unavailable: BaselineUnavailable::FallbackToTouchedFiles, ..Default::default() };
        let cmp = compare(&[finding("r", "A", 1, "m")], &cc, &bl, &changes("A", vec![]), &p);
        assert!(cmp.classified[0].blocking);
    }

    #[test]
    fn severity_threshold_filters_blocking() {
        let (cc, bl) = setup();
        let p = QualityPolicy { blocking_severity: Some(Severity::Critical), ..Default::default() };
        let cmp = compare(&[finding("r2", "A.java", 3, "Bad")], &cc, &bl, &changes("A.java", vec![]), &p);
        assert!(!cmp.classified[0].blocking);
        assert!(cmp.classified[0].finding.is_new);
    }

    #[test]
    fn fuzzy_match_in_changed_region_blocks() {
        let base = "a\nlegacy();\nb\n";
        let cand = "a\nlegacy();\nCHANGED\n";
        let cc = BTreeMap::from([("A".to_string(), cand.to_string())]);
        let bl = BTreeMap::from([(
            "A".to_string(),
            FileBaseline { findings: Some(vec![finding("r", "A", 2, "m")]), content: Some(base.into()) },
        )]);
        let cmp =
            compare(&[finding("r", "A", 2, "m")], &cc, &bl, &changes("A", vec![LineRange { start: 2, end: 3 }]), &QualityPolicy::default());
        assert_eq!(cmp.classified[0].finding.baseline_match, BaselineMatch::Fuzzy);
        assert!(cmp.classified[0].blocking);
    }
}
