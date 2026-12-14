//! `qualityagent provenance`: artifact kanıtı.
//!
//! Bir build çıktısı için iki in-toto Statement v1 üretir. İkisi de Ed25519 ile DSSE zarfında
//! imzalanır ve JSON Lines (`.intoto.jsonl`) olarak yazılır:
//!
//! - SLSA Provenance v1 (`https://slsa.dev/provenance/v1`): artifact hangi depo/commit'ten, hangi
//!   builder'da üretildi.
//! - Kalite gate'i (`QUALITY_PREDICATE`): aynı commit `qualityagent ci`'dan hangi kararla geçti.
//!
//! `verify`, imzayı, artifact özetini, commit'i ve gate kararını birlikte doğrular.

use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const STATEMENT_TYPE: &str = "https://in-toto.io/Statement/v1";
pub const SLSA_PREDICATE: &str = "https://slsa.dev/provenance/v1";
pub const QUALITY_PREDICATE: &str = "https://github.com/safak-tamses/qualityagent/attestation/quality-gate/v1";
pub const PAYLOAD_TYPE: &str = "application/vnd.in-toto+json";
const BUILD_TYPE: &str = "https://github.com/safak-tamses/qualityagent/provenance/build/v1";

/// DSSE ön-kimlik doğrulama kodlaması (PAE).
fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut v = format!("DSSEv1 {} {} {} ", payload_type.len(), payload_type, payload.len()).into_bytes();
    v.extend_from_slice(payload);
    v
}

pub fn envelope(statement: &Value, private_hex: &str) -> Result<Value> {
    let payload = serde_json::to_vec(statement)?;
    let (key, sig) = qa_plugin::sign_bytes(private_hex, &pae(PAYLOAD_TYPE, &payload))?;
    Ok(json!({
        "payloadType": PAYLOAD_TYPE,
        "payload": B64.encode(&payload),
        "signatures": [{"keyid": key, "sig": B64.encode(sig)}],
    }))
}

/// İmzayı doğrular ve Statement'ı döndürür.
pub fn open(envelope: &Value, trusted: &[String]) -> Result<Value> {
    if envelope["payloadType"] != PAYLOAD_TYPE {
        bail!("unsupported payloadType {}", envelope["payloadType"]);
    }
    let payload = B64.decode(envelope["payload"].as_str().context("payload missing")?).context("payload is not base64")?;
    let sigs = envelope["signatures"].as_array().context("signatures missing")?;
    let mut last = anyhow::anyhow!("envelope has no signatures");
    for s in sigs {
        let (Some(key), Some(sig)) = (s["keyid"].as_str(), s["sig"].as_str()) else { continue };
        let sig = B64.decode(sig).context("signature is not base64")?;
        match qa_plugin::verify_bytes(key, &pae(PAYLOAD_TYPE, &payload), &sig, trusted) {
            Ok(()) => {
                let st: Value = serde_json::from_slice(&payload).context("payload is not JSON")?;
                if st["_type"] != STATEMENT_TYPE {
                    bail!("not an in-toto Statement v1");
                }
                return Ok(st);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn sha256_file(p: &Path) -> Result<String> {
    let mut h = Sha256::new();
    let mut f = std::fs::File::open(p).with_context(|| p.display().to_string())?;
    std::io::copy(&mut f, &mut h)?;
    Ok(hex::encode(h.finalize()))
}

fn subjects(artifacts: &[PathBuf]) -> Result<Vec<Value>> {
    artifacts
        .iter()
        .map(|a| {
            let name = a.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| a.display().to_string());
            Ok(json!({"name": name, "digest": {"sha256": sha256_file(a)?}}))
        })
        .collect()
}

/// Builder kimliği: CI çalıştırmasının adresi; yerelde `qualityagent-cli`.
fn builder_id(env: &dyn Fn(&str) -> Option<String>) -> String {
    let get = |k: &str| env(k).filter(|v| !v.is_empty());
    if let (Some(s), Some(r), Some(id)) = (get("GITHUB_SERVER_URL"), get("GITHUB_REPOSITORY"), get("GITHUB_RUN_ID")) {
        return format!("{s}/{r}/actions/runs/{id}");
    }
    get("CI_JOB_URL")
        .or_else(|| get("BUILD_URL"))
        .or_else(|| {
            let (a, b, c) = (get("SYSTEM_COLLECTIONURI")?, get("SYSTEM_TEAMPROJECT")?, get("BUILD_BUILDID")?);
            Some(format!("{a}{b}/_build/results?buildId={c}"))
        })
        .unwrap_or_else(|| "qualityagent-cli".into())
}

/// Bir depo uzak adresinin kullanıcı bilgisi olmadan hali.
fn clean_remote(url: &str) -> String {
    let Some((scheme, rest)) = url.split_once("://") else { return url.to_owned() };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if path.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}/{path}") }
}

pub struct AttestInput<'a> {
    pub root: &'a Path,
    pub artifacts: &'a [PathBuf],
    /// `qualityagent ci --json` çıktısı.
    pub gate: &'a Value,
    pub private_hex: &'a str,
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub started: String,
}

/// İki imzalı zarf: SLSA provenance ve kalite gate'i.
pub fn attest(i: &AttestInput<'_>) -> Result<Vec<Value>> {
    let git = qa_workspace::Git::new(i.root);
    let head = git.head().context("HEAD")?;
    let gate_head = i.gate["headCommit"].as_str().context("gate report has no headCommit (use `qualityagent ci --json`)")?;
    if gate_head != head {
        bail!("gate report is for {gate_head}, but HEAD is {head}");
    }
    let subject = subjects(i.artifacts)?;
    let remote = std::process::Command::new("git")
        .arg("-C")
        .arg(i.root)
        .args(["remote", "get-url", "origin"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| clean_remote(String::from_utf8_lossy(&o.stdout).trim()))
        .unwrap_or_default();
    let reference = std::process::Command::new("git")
        .arg("-C")
        .arg(i.root)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default();
    let finished = qa_domain::Timestamp::now().0;
    let slsa = json!({
        "_type": STATEMENT_TYPE,
        "subject": subject,
        "predicateType": SLSA_PREDICATE,
        "predicate": {
            "buildDefinition": {
                "buildType": BUILD_TYPE,
                "externalParameters": {"repository": remote, "ref": reference, "commit": head},
                "resolvedDependencies": [{"uri": format!("git+{remote}@{reference}"), "digest": {"gitCommit": head}}],
            },
            "runDetails": {
                "builder": {"id": builder_id(i.env)},
                "metadata": {"invocationId": (i.env)("GITHUB_RUN_ID").or_else(|| (i.env)("CI_JOB_ID")).or_else(|| (i.env)("BUILD_ID")).unwrap_or_default(), "startedOn": i.started, "finishedOn": finished},
            },
        },
    });
    let d = &i.gate["decision"];
    let blocking = i.gate["findings"].as_array().map_or(0, |f| f.iter().filter(|x| x["blocking"] == true).count());
    let quality = json!({
        "_type": STATEMENT_TYPE,
        "subject": subject,
        "predicateType": QUALITY_PREDICATE,
        "predicate": {
            "commit": head,
            "baseCommit": i.gate["baseCommit"],
            "outcome": d["outcome"],
            "profile": i.gate["profile"],
            "reasons": d["reasons"],
            "blockingFindings": blocking,
            "changedFiles": i.gate["changedFiles"].as_array().map_or(0, Vec::len),
            "validators": i.gate["providers"],
            "decisionDigest": format!("sha256:{}", hex::encode(Sha256::digest(serde_json::to_vec(d)?))),
            "evaluatedAt": d["evaluatedAt"],
            "qualityagentVersion": env!("CARGO_PKG_VERSION"),
        },
    });
    Ok(vec![envelope(&slsa, i.private_hex)?, envelope(&quality, i.private_hex)?])
}

/// Doğrulama sonucu: her artifact için commit ve gate kararı.
#[derive(Debug, serde::Serialize)]
pub struct Verified {
    pub artifact: String,
    pub sha256: String,
    pub commit: String,
    pub outcome: String,
    pub builder: String,
}

/// `envelopes` içinde, her artifact'ı kapsayan güvenilir bir SLSA provenance'ı ve geçen bir gate
/// kanıtı olmalıdır; ikisi aynı commit'i göstermeli. `commit` verilirse o da eşleşmelidir.
pub fn verify(envelopes: &[Value], artifacts: &[PathBuf], trusted: &[String], commit: Option<&str>) -> Result<Vec<Verified>> {
    let statements: Vec<Value> = envelopes.iter().map(|e| open(e, trusted)).collect::<Result<_>>()?;
    let covers = |st: &Value, digest: &str| st["subject"].as_array().is_some_and(|s| s.iter().any(|x| x["digest"]["sha256"] == digest));
    let mut out = vec![];
    for a in artifacts {
        let digest = sha256_file(a)?;
        let name = a.display().to_string();
        let slsa = statements
            .iter()
            .find(|s| s["predicateType"] == SLSA_PREDICATE && covers(s, &digest))
            .with_context(|| format!("{name}: no trusted SLSA provenance covers sha256:{digest}"))?;
        let q = statements
            .iter()
            .find(|s| s["predicateType"] == QUALITY_PREDICATE && covers(s, &digest))
            .with_context(|| format!("{name}: no trusted quality gate attestation covers sha256:{digest}"))?;
        let built = slsa["predicate"]["buildDefinition"]["externalParameters"]["commit"].as_str().unwrap_or_default();
        let gated = q["predicate"]["commit"].as_str().unwrap_or_default();
        if built.is_empty() || built != gated {
            bail!("{name}: built from {built} but the quality gate covers {gated}");
        }
        if let Some(c) = commit
            && !built.starts_with(c)
        {
            bail!("{name}: built from {built}, expected {c}");
        }
        let outcome = q["predicate"]["outcome"].as_str().unwrap_or("UNKNOWN").to_owned();
        if !matches!(outcome.as_str(), "PASS" | "WAIVED") {
            bail!("{name}: quality gate outcome is {outcome}");
        }
        out.push(Verified {
            artifact: name,
            sha256: digest,
            commit: built.to_owned(),
            outcome,
            builder: slsa["predicate"]["runDetails"]["builder"]["id"].as_str().unwrap_or_default().to_owned(),
        });
    }
    Ok(out)
}

pub fn read_bundle(path: &Path) -> Result<Vec<Value>> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).context("bundle line is not JSON")).collect()
}

pub fn write_bundle(path: &Path, envelopes: &[Value]) -> Result<()> {
    let mut s = String::new();
    for e in envelopes {
        s.push_str(&serde_json::to_string(e)?);
        s.push('\n');
    }
    std::fs::write(path, s).with_context(|| path.display().to_string())
}

/// Bu dizindeki policy'nin güvendiği kanıt anahtarları ve `--trust` ile verilenler.
pub fn trusted_keys(home: &Path, root: &Path, extra: &[String]) -> Result<Vec<String>> {
    let (_, mut layers) = crate::policy_cmd::base_layers(home)?;
    layers.push(qa_policy::ProjectConfig::load(root)?.to_layer());
    let mut keys = qa_policy::resolve(&layers)?.trusted_attestation_keys;
    keys.extend(extra.iter().cloned());
    Ok(keys)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn sh(dir: &Path, args: &[&str]) {
        let o = std::process::Command::new("git").arg("-C").arg(dir).args(args).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }

    fn repo() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        sh(d.path(), &["init", "-q", "-b", "main"]);
        sh(d.path(), &["remote", "add", "origin", "https://user:secret@example.com/acme/app.git"]);
        std::fs::write(d.path().join("a.txt"), "a").unwrap();
        sh(d.path(), &["add", "-A"]);
        sh(d.path(), &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "init"]);
        d
    }

    fn gate(head: &str, outcome: &str) -> Value {
        json!({"headCommit": head, "baseCommit": "b", "profile": "standard", "changedFiles": ["a.txt"],
               "decision": {"outcome": outcome, "reasons": [], "evaluatedAt": "2026-12-14T00:00:00.000000000Z"},
               "findings": [], "providers": [{"id": "secrets", "health": "HEALTHY"}]})
    }

    #[test]
    fn attest_then_verify_and_reject_tampering() {
        let r = repo();
        let head = qa_workspace::Git::new(r.path()).head().unwrap();
        let art = r.path().join("app.tar.gz");
        std::fs::write(&art, b"release bytes").unwrap();
        let (private, public) = qa_plugin::keygen().unwrap();
        let env = |k: &str| match k {
            "GITHUB_SERVER_URL" => Some("https://github.com".to_owned()),
            "GITHUB_REPOSITORY" => Some("acme/app".to_owned()),
            "GITHUB_RUN_ID" => Some("42".to_owned()),
            _ => None,
        };
        let g = gate(&head, "PASS");
        let arts = [art.clone()];
        let input = AttestInput { root: r.path(), artifacts: &arts, gate: &g, private_hex: &private, env: &env, started: "s".into() };
        let envs = attest(&input).unwrap();
        assert_eq!(envs.len(), 2);
        let slsa = open(&envs[0], std::slice::from_ref(&public)).unwrap();
        assert_eq!(slsa["predicate"]["runDetails"]["builder"]["id"], "https://github.com/acme/app/actions/runs/42");
        assert_eq!(slsa["predicate"]["buildDefinition"]["externalParameters"]["repository"], "https://example.com/acme/app.git");
        assert!(!serde_json::to_string(&envs).unwrap().contains("secret"), "remote credentials are not recorded");

        let v = verify(&envs, &arts, std::slice::from_ref(&public), Some(&head[..8])).unwrap();
        assert_eq!(v[0].outcome, "PASS");
        assert_eq!(v[0].commit, head);

        // Değişen artifact, güvenilmeyen anahtar, oynanmış payload ve başka commit reddedilir.
        let (_, other) = qa_plugin::keygen().unwrap();
        assert!(verify(&envs, &arts, &[other], None).unwrap_err().to_string().contains("not a trusted key"));
        assert!(verify(&envs, &arts, std::slice::from_ref(&public), Some("deadbeef")).is_err());
        let mut forged = envs.clone();
        let mut st = open(&forged[1], std::slice::from_ref(&public)).unwrap();
        st["predicate"]["outcome"] = "PASS".into();
        st["predicate"]["commit"] = "0000".into();
        forged[1]["payload"] = B64.encode(serde_json::to_vec(&st).unwrap()).into();
        assert!(verify(&forged, &arts, std::slice::from_ref(&public), None).unwrap_err().to_string().contains("signature is invalid"));
        std::fs::write(&art, b"tampered").unwrap();
        assert!(verify(&envs, &arts, std::slice::from_ref(&public), None).unwrap_err().to_string().contains("no trusted SLSA provenance"));

        // FAIL kararlı bir gate kanıtı imzalanabilir ama doğrulamadan geçmez.
        std::fs::write(&art, b"release bytes").unwrap();
        let g = gate(&head, "FAIL");
        let envs = attest(&AttestInput { gate: &g, ..input }).unwrap();
        assert!(verify(&envs, &arts, &[public], None).unwrap_err().to_string().contains("outcome is FAIL"));
        // Başka bir commit için alınmış gate raporu kabul edilmez.
        let g = gate("0123", "PASS");
        assert!(
            attest(&AttestInput { gate: &g, root: r.path(), artifacts: &arts, private_hex: &private, env: &env, started: "s".into() })
                .is_err()
        );
    }

    #[test]
    fn pae_matches_the_dsse_specification() {
        // DSSE spesifikasyonundaki örnek.
        assert_eq!(
            pae("http://example.com/HelloWorld", b"hello world"),
            b"DSSEv1 29 http://example.com/HelloWorld 11 hello world".to_vec()
        );
    }
}
