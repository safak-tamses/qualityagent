//! Kurum policy'si (platform §11 "enterprise" katmanı): kurumun bütün geliştirici makinelerine
//! ve CI'a dağıttığı, kilitli alanlar içerebilen tek dosya.
//!
//! Arama sırası (ilk bulunan kullanılır):
//! 1. `QUALITYAGENT_ORG_POLICY` ortam değişkenindeki yol,
//! 2. sistem yolu (MDM ile dağıtılır, yalnızca yönetici yazabilir):
//!    macOS `/Library/Application Support/QualityAgent/policy.yaml`,
//!    Linux `/etc/qualityagent/policy.yaml`, Windows `%ProgramData%\QualityAgent\policy.yaml`,
//! 3. `~/.qualityagent/org-policy.yaml` (`qualityagent policy pull` ile indirilen kopya).
//!
//! Sistem yolu agent'ın ve kullanıcının değiştiremediği tek konumdur; kilitlerin gerçekten
//! zorlanması bu yolla dağıtıma bağlıdır. Dosya bulunur ama okunamaz ya da geçersizse hata
//! döner (fail-closed): kurum policy'si sessizce yok sayılmaz.

use crate::policy::{POLICY_FIELDS, PolicyLayer, PolicyOverrides};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub const ENV_VAR: &str = "QUALITYAGENT_ORG_POLICY";
pub const LAYER_NAME: &str = "enterprise";
pub const PULLED_FILE: &str = "org-policy.yaml";

/// Kurum policy dosyası.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OrgPolicyFile {
    /// Policy'nin adı (audit ve `doctor` çıktısında görünür), ör. `acme-secure-coding`.
    pub name: String,
    /// Sürüm etiketi, ör. `2026.12`.
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub policy: PolicyOverrides,
    /// Depo ve kullanıcı katmanlarının değiştiremeyeceği alanlar.
    #[serde(default)]
    pub locked: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgPolicy {
    pub file: OrgPolicyFile,
    pub source: PathBuf,
    /// Dosya içeriğinin SHA-256'sı: hangi policy sürümünün uygulandığının kanıtı.
    pub sha256: String,
}

impl OrgPolicy {
    pub fn layer(&self) -> PolicyLayer {
        PolicyLayer { name: LAYER_NAME.into(), overrides: self.file.policy.clone(), locked: self.file.locked.clone() }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum OrgPolicyError {
    #[error("{path}: {msg}")]
    Invalid { path: String, msg: String },
}

pub fn parse(text: &str, source: &Path) -> Result<OrgPolicy, OrgPolicyError> {
    let invalid = |msg: String| OrgPolicyError::Invalid { path: source.display().to_string(), msg };
    let file: OrgPolicyFile = serde_yaml::from_str(text).map_err(|e| invalid(e.to_string()))?;
    if file.name.trim().is_empty() {
        return Err(invalid("`name` is required".into()));
    }
    if let Some(f) = file.locked.iter().find(|f| !POLICY_FIELDS.contains(&f.as_str())) {
        return Err(invalid(format!("unknown locked field `{f}` (valid: {})", POLICY_FIELDS.join(", "))));
    }
    // Geçerliliği tek başına çözümlenerek doğrulanır (profil adı, glob, sınırlar).
    crate::policy::resolve(&[PolicyLayer { name: LAYER_NAME.into(), overrides: file.policy.clone(), locked: file.locked.clone() }])
        .map_err(|e| invalid(e.to_string()))?;
    let sha256 = hex::encode(Sha256::digest(text.as_bytes()));
    Ok(OrgPolicy { file, source: source.to_owned(), sha256 })
}

/// Sistem genelindeki (yönetilen) policy yolu.
pub fn managed_path() -> PathBuf {
    if cfg!(target_os = "macos") {
        PathBuf::from("/Library/Application Support/QualityAgent/policy.yaml")
    } else if cfg!(windows) {
        let base = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
        base.join("QualityAgent").join("policy.yaml")
    } else {
        PathBuf::from("/etc/qualityagent/policy.yaml")
    }
}

/// Aranacak yollar, öncelik sırasıyla.
pub fn candidates(home: &Path) -> Vec<PathBuf> {
    let mut v = vec![];
    if let Some(p) = std::env::var_os(ENV_VAR).filter(|p| !p.is_empty()) {
        v.push(PathBuf::from(p));
    }
    v.push(managed_path());
    v.push(home.join(PULLED_FILE));
    v
}

/// İlk bulunan kurum policy'si; hiçbiri yoksa `Ok(None)`.
pub fn load(home: &Path) -> Result<Option<OrgPolicy>, OrgPolicyError> {
    load_from(&candidates(home))
}

pub fn load_from(paths: &[PathBuf]) -> Result<Option<OrgPolicy>, OrgPolicyError> {
    for p in paths {
        match std::fs::read_to_string(p) {
            Ok(text) => return parse(&text, p).map(Some),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(OrgPolicyError::Invalid { path: p.display().to_string(), msg: e.to_string() }),
        }
    }
    Ok(None)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const ORG: &str = "name: acme-secure-coding\nversion: '2026.12'\npolicy:\n  requiredProviders: [secrets, sast, sca]\n  allowWaivers: true\n  requireWaiverApprover: true\n  waiverMaxDays: 30\n  allowUnverifiedOverride: false\nlocked: [requiredProviders, requireWaiverApprover, waiverMaxDays, allowUnverifiedOverride]\n";

    #[test]
    fn org_policy_parses_and_locks_repository_layer() {
        let org = parse(ORG, Path::new("/etc/qualityagent/policy.yaml")).unwrap();
        assert_eq!(org.file.name, "acme-secure-coding");
        assert_eq!(org.sha256.len(), 64);
        let repo = |o: PolicyOverrides| PolicyLayer { name: "repository".into(), overrides: o, locked: Default::default() };
        let ok = crate::policy::resolve(&[
            org.layer(),
            repo(PolicyOverrides {
                required_providers: Some(vec!["secrets".into(), "sast".into(), "sca".into(), "build".into()]),
                ..Default::default()
            }),
        ])
        .unwrap();
        assert_eq!(ok.waiver_max_days, 30);
        assert!(ok.require_waiver_approver);
        let relaxed = crate::policy::resolve(&[org.layer(), repo(PolicyOverrides { waiver_max_days: Some(365), ..Default::default() })]);
        assert!(relaxed.is_err(), "depo kurumun kilitlediği süreyi uzatamaz");
    }

    #[test]
    fn invalid_org_policy_is_an_error_not_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("policy.yaml");
        for bad in ["name: x\nlocked: [requiredProvider]\n", "policy: {}\n", "name: x\npolicy:\n  profile: nope\n", "name: x\nunknown: 1\n"]
        {
            std::fs::write(&p, bad).unwrap();
            assert!(load_from(std::slice::from_ref(&p)).is_err(), "{bad}");
        }
        assert!(load_from(&[dir.path().join("missing.yaml")]).unwrap().is_none());
        // İlk bulunan kullanılır.
        std::fs::write(&p, ORG).unwrap();
        let got = load_from(&[dir.path().join("missing.yaml"), p.clone()]).unwrap().unwrap();
        assert_eq!(got.source, p);
    }
}
