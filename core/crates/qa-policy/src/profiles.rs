//! Hazır policy profilleri (platform §16.2).
//!
//! Profil, bir katmanın `profile` alanıyla seçilen başlangıç konfigürasyonudur. Profilin
//! değerleri o katmanın kendi açık değerlerinden **önce** uygulanır; böylece bir repository
//! `profile: strict-enterprise` seçip yalnızca `maxRepairLoops` değerini değiştirebilir.
//! Önceki bir katmanın kilitlediği alanlara profil dokunmaz: profil seçmek bir kilidi
//! gevşetmenin yolu olamaz.
//!
//! Henüz uygulanmamış kontroller (build, test, SCA, coverage) profillerde yer almaz;
//! ilgili provider'lar geldiğinde `required_providers` listelerine eklenecektir.

use crate::policy::{BaselineUnavailable, NewIssuePolicy, PolicyOverrides};
use qa_domain::{AssuranceLevel, EnforcementMode, Severity};

pub const FAST_FEEDBACK: &str = "fast-feedback";
pub const STANDARD: &str = "standard";
pub const STRICT_ENTERPRISE: &str = "strict-enterprise";

/// Bilinen profil adları, belgelendirme ve hata mesajları için.
pub const PROFILES: &[&str] = &[FAST_FEEDBACK, STANDARD, STRICT_ENTERPRISE];

/// Profilin varsayılanlarını döner; bilinmeyen adlar için `None`.
pub fn preset(name: &str) -> Option<PolicyOverrides> {
    match name {
        // Günlük geliştirme hızı: yalnızca önemli bulgular engeller, döngü kısa tutulur.
        // Kayıtlı bütün provider'lar çalışır (secret taraması + Sonar).
        FAST_FEEDBACK => Some(PolicyOverrides {
            new_issue_policy: Some(NewIssuePolicy::ZeroNewIssues),
            blocking_severity: Some(Severity::Major),
            max_repair_loops: Some(3),
            gate_timeout_seconds: Some(120),
            ..Default::default()
        }),
        // Platform varsayılanları: yeni sorun sıfır, bütün önem dereceleri engeller
        // (`Info` en düşük derecedir; daha önceki bir katmanın eşiğini sıfırlar).
        STANDARD => Some(PolicyOverrides {
            new_issue_policy: Some(NewIssuePolicy::ZeroNewIssues),
            blocking_severity: Some(Severity::Info),
            max_repair_loops: Some(5),
            ..Default::default()
        }),
        // Zorunlu kalite kapısı: Sonar, secret taraması ve SAST zorunludur; biri kayıtlı değilse
        // ya da sonuç üretmezse karar UNKNOWN olur. Dokunulan dosyalardaki mevcut sorunlar
        // da engeller ve doğrulanmamış değişiklik elle onaylanamaz.
        STRICT_ENTERPRISE => Some(PolicyOverrides {
            new_issue_policy: Some(NewIssuePolicy::ZeroIssuesInTouchedFiles),
            required_providers: Some(vec!["sonarqube-ide".into(), "secrets".into(), "sast".into()]),
            requested_mode: Some(EnforcementMode::Strict),
            minimum_assurance: Some(AssuranceLevel::IdeLocal),
            baseline_unavailable: Some(BaselineUnavailable::BlockUntilBaseline),
            allow_unverified_override: Some(false),
            blocking_severity: Some(Severity::Info),
            max_repair_loops: Some(5),
            require_waiver_approver: Some(true),
            waiver_max_days: Some(30),
            ..Default::default()
        }),
        _ => None,
    }
}
