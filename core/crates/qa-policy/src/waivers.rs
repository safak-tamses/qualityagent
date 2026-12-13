//! Bulgu istisnaları (waiver, platform §15).
//!
//! Bir waiver, belirli bir kuralın belirli yollarda bilinçli olarak kabul edildiğini, gerekçesi,
//! onaylayanı ve son kullanma tarihiyle kaydeder. Waiver'lar depo kökündeki
//! [`WAIVERS_FILE`] dosyasında tutulur ve **taban commit'ten** okunur (oturumun başlangıç
//! commit'i, CI'da birleşme tabanı). Böylece:
//!
//! - agent, kendi bulgusunu bir waiver yazarak geçemez: oturumda değiştirilen dosya etkili olmaz;
//! - bir waiver ancak code review'dan geçip hedef dala birleştikten sonra etkili olur
//!   (onay = birleştirme);
//! - süresi dolan waiver kendiliğinden etkisini yitirir ve bulgu yeniden engeller.
//!
//! Waiver gate kararını değiştirir: engelleyen bulguların tamamı waiver'la karşılanıyorsa karar
//! `WAIVED` olur (PASS gibi aktarılır, audit'te ayrıdır). Kanıt eksikliğini (UNKNOWN) kapatmaz.

use globset::{Glob, GlobMatcher};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::{Date, OffsetDateTime, format_description::well_known::Iso8601};

pub const WAIVERS_FILE: &str = ".qualityagent-waivers.yaml";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Waiver {
    /// Kararlı kimlik (audit ve mesajlarda görünür), ör. `W-2026-001`.
    pub id: String,
    /// Kural kimliği ya da glob (ör. `javascript:S4790`, `qa.weak-hash.*`).
    pub rule: String,
    /// Yol glob'u (depo köküne göre). Varsayılan: bütün dosyalar.
    #[serde(default = "all_paths")]
    pub path: String,
    /// Neden kabul edildiği. Boş olamaz.
    pub reason: String,
    /// Onaylayan kişi ya da ekip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    /// Son geçerlilik günü (`YYYY-MM-DD`, o gün dahil).
    pub expires: String,
}

fn all_paths() -> String {
    "**".into()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WaiverFile {
    #[serde(default)]
    pub waivers: Vec<Waiver>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WaiverStatus {
    Active,
    Expired,
    /// Policy'ye uymayan ya da hatalı kayıt; etkisizdir.
    Invalid(String),
}

/// Policy'nin waiver kuralları.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WaiverRules {
    pub allowed: bool,
    pub max_days: u32,
    pub require_approver: bool,
    /// Waiver onaylayabilecek kişi ya da gruplar (glob, ör. `security-team`, `*@acme.com`).
    /// Boş = herkes (yalnızca `require_approver` uygulanır).
    pub approvers: Vec<String>,
}

pub fn today() -> Date {
    OffsetDateTime::now_utc().date()
}

fn parse_date(s: &str) -> Option<Date> {
    Date::parse(s.trim(), &Iso8601::DATE).ok()
}

impl Waiver {
    /// `today` gününe göre durum. Geçerlilik süresi `max_days`'i aşan kayıtlar geçersizdir:
    /// süresiz waiver kalıcı bir istisnaya dönüşür.
    pub fn status(&self, rules: &WaiverRules, today: Date) -> WaiverStatus {
        if !rules.allowed {
            return WaiverStatus::Invalid("waivers are disabled by policy".into());
        }
        if self.id.trim().is_empty() || self.reason.trim().is_empty() {
            return WaiverStatus::Invalid("id and reason are required".into());
        }
        let approver = self.approved_by.as_deref().map(str::trim).filter(|a| !a.is_empty());
        if (rules.require_approver || !rules.approvers.is_empty()) && approver.is_none() {
            return WaiverStatus::Invalid("approvedBy is required by policy".into());
        }
        if let Some(a) = approver
            && !rules.approvers.is_empty()
            && !rules.approvers.iter().any(|g| Glob::new(g).is_ok_and(|g| g.compile_matcher().is_match(a)))
        {
            return WaiverStatus::Invalid(format!("approvedBy '{a}' is not an allowed waiver approver ({})", rules.approvers.join(", ")));
        }
        if Glob::new(&self.rule).is_err() || Glob::new(&self.path).is_err() {
            return WaiverStatus::Invalid("rule or path is not a valid glob".into());
        }
        let Some(exp) = parse_date(&self.expires) else {
            return WaiverStatus::Invalid(format!("expires '{}' is not a YYYY-MM-DD date", self.expires));
        };
        if exp < today {
            return WaiverStatus::Expired;
        }
        if (exp - today).whole_days() > i64::from(rules.max_days) {
            return WaiverStatus::Invalid(format!("expires more than {} days ahead", rules.max_days));
        }
        WaiverStatus::Active
    }
}

/// Etkin waiver'lar için derlenmiş eşleyici.
pub struct WaiverSet {
    entries: Vec<(Waiver, GlobMatcher, GlobMatcher)>,
}

impl WaiverSet {
    pub fn empty() -> Self {
        Self { entries: vec![] }
    }

    /// Yalnızca `Active` durumdaki kayıtları alır.
    pub fn active(file: &WaiverFile, rules: &WaiverRules, today: Date) -> Self {
        let entries = file
            .waivers
            .iter()
            .filter(|w| w.status(rules, today) == WaiverStatus::Active)
            .filter_map(|w| {
                let r = Glob::new(&w.rule).ok()?.compile_matcher();
                let p = Glob::new(&w.path).ok()?.compile_matcher();
                Some((w.clone(), r, p))
            })
            .collect();
        Self { entries }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Bulguyu karşılayan ilk waiver.
    pub fn find(&self, rule_id: &str, path: &str) -> Option<&Waiver> {
        self.entries.iter().find(|(_, r, p)| r.is_match(rule_id) && p.is_match(path)).map(|(w, _, _)| w)
    }
}

pub fn parse(yaml: &str) -> Result<WaiverFile, String> {
    if yaml.trim().is_empty() {
        return Ok(WaiverFile::default());
    }
    serde_yaml::from_str(yaml).map_err(|e| e.to_string())
}

pub fn to_yaml(f: &WaiverFile) -> Result<String, String> {
    serde_yaml::to_string(f).map_err(|e| e.to_string())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use time::macros::date;

    #[allow(non_snake_case)]
    fn RULES() -> WaiverRules {
        WaiverRules { allowed: true, max_days: 90, require_approver: false, approvers: vec![] }
    }

    fn w(rule: &str, path: &str, expires: &str) -> Waiver {
        Waiver {
            id: "W-1".into(),
            rule: rule.into(),
            path: path.into(),
            reason: "legacy".into(),
            approved_by: None,
            expires: expires.into(),
        }
    }

    #[test]
    fn status_rules() {
        let t = date!(2026 - 12 - 13);
        assert_eq!(w("r", "**", "2026-12-13").status(&RULES(), t), WaiverStatus::Active, "son gün dahil");
        assert_eq!(w("r", "**", "2026-12-12").status(&RULES(), t), WaiverStatus::Expired);
        assert!(matches!(w("r", "**", "2028-01-01").status(&RULES(), t), WaiverStatus::Invalid(_)), "süre sınırı");
        assert!(matches!(w("r", "**", "soon").status(&RULES(), t), WaiverStatus::Invalid(_)));
        let strict = WaiverRules { require_approver: true, ..RULES() };
        assert!(matches!(w("r", "**", "2027-01-01").status(&strict, t), WaiverStatus::Invalid(_)));
        let rbac = WaiverRules { approvers: vec!["security-team".into(), "*@acme.com".into()], ..RULES() };
        let mut ok = w("r", "**", "2026-12-20");
        assert!(matches!(ok.status(&rbac, t), WaiverStatus::Invalid(_)), "onaylayan zorunlu");
        ok.approved_by = Some("eve@evil.com".into());
        assert!(matches!(ok.status(&rbac, t), WaiverStatus::Invalid(m) if m.contains("not an allowed")));
        ok.approved_by = Some("ali@acme.com".into());
        assert_eq!(ok.status(&rbac, t), WaiverStatus::Active);
        ok.approved_by = Some("security-team".into());
        assert_eq!(ok.status(&rbac, t), WaiverStatus::Active);
        let off = WaiverRules { allowed: false, ..RULES() };
        assert!(matches!(w("r", "**", "2027-01-01").status(&off, t), WaiverStatus::Invalid(_)));
    }

    #[test]
    fn matching_uses_rule_and_path_globs() {
        let t = date!(2026 - 12 - 13);
        let f = WaiverFile { waivers: vec![w("qa.weak-hash.*", "legacy/**", "2027-01-31"), w("x", "**", "2026-01-01")] };
        let set = WaiverSet::active(&f, &RULES(), t);
        assert_eq!(set.find("qa.weak-hash.js", "legacy/crypto.js").map(|w| w.id.as_str()), Some("W-1"));
        assert!(set.find("qa.weak-hash.js", "src/crypto.js").is_none());
        assert!(set.find("x", "a.js").is_none(), "süresi dolan kayıt etkisiz");
    }

    #[test]
    fn yaml_round_trip() {
        let y = "waivers:\n  - id: W-2026-001\n    rule: 'javascript:S4790'\n    path: 'legacy/**'\n    reason: Interop with a legacy system\n    approvedBy: security-team\n    expires: '2027-01-31'\n";
        let f = parse(y).unwrap();
        assert_eq!(f.waivers[0].approved_by.as_deref(), Some("security-team"));
        assert_eq!(parse(&to_yaml(&f).unwrap()).unwrap(), f);
        assert!(parse("waivers:\n  - id: x\n    unknown: 1\n").is_err());
        assert_eq!(parse("").unwrap(), WaiverFile::default());
    }
}
