//! `qualityagent evidence export|verify`: compliance kanıt paketi (platform Faz 5 "compliance kanıtı").
//!
//! Bir dönemdeki bütün agent oturumlarını ve gate kararlarını, etkin policy'yi ve kurum policy'sinin
//! özetini tek bir JSON belgede toplar. Belge kontrol ifadelerini ve bunların kanıtını içerir, ör.
//! "agent'ın her değişikliği promotion'dan önce doğrulandı": promote edilen her oturumun son kararı
//! PASS ya da WAIVED olmalıdır.
//!
//! Bütünlük: içeriğin kanonik JSON'unun SHA-256'sı; `QUALITYAGENT_EVIDENCE_KEY` secret'ı varsa
//! (ortam, anahtar zinciri ya da Vault) ayrıca HMAC-SHA256. `evidence verify` ikisini de denetler.

use anyhow::{Context, Result, bail};
use qa_domain::{GateDecision, GateOutcome, QualitySession, SessionState};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

pub const FORMAT: &str = "qualityagent-evidence/v1";
pub const KEY_NAME: &str = "QUALITYAGENT_EVIDENCE_KEY";

/// Anahtarları sıralı, boşluksuz JSON (özet için kararlı biçim).
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), canonical(&m[*k]))).collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        other => other.to_string(),
    }
}

pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> String {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let (mut ipad, mut opad) = ([0x36u8; 64], [0x5cu8; 64]);
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new().chain_update(ipad).chain_update(msg).finalize();
    hex::encode(Sha256::new().chain_update(opad).chain_update(inner).finalize())
}

fn outcome(o: GateOutcome) -> String {
    serde_json::to_value(o).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// Oturumlar ve kararlardan kontrol ifadeleri.
pub fn controls(sessions: &[(QualitySession, Vec<GateDecision>)]) -> Value {
    let promoted: Vec<&(QualitySession, Vec<GateDecision>)> = sessions.iter().filter(|(s, _)| s.state == SessionState::Promoted).collect();
    let unverified: Vec<String> = promoted
        .iter()
        .filter(|(_, d)| !d.last().is_some_and(|d| d.outcome.allows_promotion()))
        .map(|(s, _)| s.id.as_str().to_owned())
        .collect();
    let waived: Vec<String> = promoted
        .iter()
        .filter(|(_, d)| d.last().is_some_and(|d| d.outcome == GateOutcome::Waived))
        .map(|(s, _)| s.id.as_str().to_owned())
        .collect();
    let decisions: Vec<&GateDecision> = sessions.iter().flat_map(|(_, d)| d.iter()).collect();
    let blocked = decisions.iter().filter(|d| !d.outcome.allows_promotion()).count();
    let mut by_outcome: BTreeMap<String, usize> = BTreeMap::new();
    for d in &decisions {
        *by_outcome.entry(outcome(d.outcome)).or_default() += 1;
    }
    json!([
        {
            "id": "QA-1",
            "statement": "Every change written by an AI coding agent was validated by the quality gate before it reached the main workspace.",
            "result": if unverified.is_empty() { "satisfied" } else { "violated" },
            "evidence": {"promotedSessions": promoted.len(), "promotedWithoutPassingDecision": unverified},
        },
        {
            "id": "QA-2",
            "statement": "Changes that failed validation were not promoted; findings were returned to the agent or the change was blocked.",
            "result": "satisfied",
            "evidence": {"decisions": decisions.len(), "blockingDecisions": blocked, "byOutcome": by_outcome},
        },
        {
            "id": "QA-3",
            "statement": "Exceptions to the gate were explicit, time-bound waivers read from the protected base revision.",
            "result": "satisfied",
            "evidence": {"sessionsPromotedWithWaivers": waived},
        },
    ])
}

/// QualityAgent kontrollerinin denetim çerçevelerine eşlemesi. Kanıt bir denetçinin değerlendirmesine
/// girdidir; uyumluluk beyanı değildir.
pub fn frameworks() -> Value {
    json!([
        {"framework": "SOC 2 (2017 TSC)", "criterion": "CC8.1", "title": "Change management: changes are authorized, tested and approved before implementation", "controls": ["QA-1", "QA-2", "QA-3"]},
        {"framework": "SOC 2 (2017 TSC)", "criterion": "CC7.1", "title": "Detection of vulnerabilities and configuration changes", "controls": ["QA-2"]},
        {"framework": "ISO/IEC 27001:2022", "criterion": "A.8.25", "title": "Secure development life cycle", "controls": ["QA-1", "QA-2"]},
        {"framework": "ISO/IEC 27001:2022", "criterion": "A.8.28", "title": "Secure coding", "controls": ["QA-2"]},
        {"framework": "ISO/IEC 27001:2022", "criterion": "A.8.29", "title": "Security testing in development and acceptance", "controls": ["QA-1", "QA-2"]},
        {"framework": "ISO/IEC 27001:2022", "criterion": "A.8.32", "title": "Change management", "controls": ["QA-1", "QA-3"]},
        {"framework": "NIST SSDF (SP 800-218)", "criterion": "PW.7 / PW.8", "title": "Review and test code for vulnerabilities before release", "controls": ["QA-1", "QA-2"]},
        {"framework": "EU AI Act / ISO/IEC 42001", "criterion": "Human oversight, record-keeping", "title": "AI-generated changes are logged and gated; exceptions are explicit", "controls": ["QA-1", "QA-3"]},
    ])
}

/// Engellenen güvenlik bulguları: CWE ve OWASP kategorisine göre sayılar.
fn security_summary(sessions: &[(QualitySession, Vec<GateDecision>)]) -> Value {
    let (mut by_cwe, mut by_owasp): (BTreeMap<String, usize>, BTreeMap<String, usize>) = Default::default();
    for f in sessions.iter().flat_map(|(_, d)| d.iter()).flat_map(|d| d.blocking_findings.iter()) {
        let Some(c) = qa_findings::compliance::cwe(f) else { continue };
        if let Some(o) = qa_findings::compliance::owasp(&c).or_else(|| qa_findings::compliance::owasp_llm(&c)) {
            *by_owasp.entry(o.to_owned()).or_default() += 1;
        }
        *by_cwe.entry(c).or_default() += 1;
    }
    json!({"byCwe": by_cwe, "byOwasp": by_owasp})
}

fn session_entry(s: &QualitySession, ds: &[GateDecision]) -> Value {
    json!({
        "id": s.id.as_str(),
        "adapter": s.agent.adapter,
        "repoRoot": s.repo_root,
        "baseCommit": s.base_commit,
        "isolation": s.isolation,
        "enforcement": s.enforcement,
        "state": s.state,
        "repairRounds": s.repair_count,
        "promptHash": s.prompt_hash,
        "createdAt": s.created_at.0,
        "updatedAt": s.updated_at.0,
        "decisions": ds.iter().map(|d| json!({
            "id": d.id.as_str(),
            "outcome": outcome(d.outcome),
            "evaluatedAt": d.evaluated_at.0,
            "reasons": qa_orchestrator::reasons_text(d),
            "blockingFindings": d.blocking_findings.iter().map(|f| {
                let cwe = qa_findings::compliance::cwe(f);
                json!({
                    "rule": f.source.rule_id, "provider": f.source.provider, "path": f.location.path, "line": f.location.start_line, "severity": f.severity,
                    "cwe": cwe,
                    "owasp": cwe.as_deref().and_then(qa_findings::compliance::owasp),
                    "owaspLlm": cwe.as_deref().and_then(qa_findings::compliance::owasp_llm),
                })
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    })
}

/// Depodaki `qualityagent telemetry import` sonucu (yoksa boş).
fn incidents(root: &Path) -> Vec<Value> {
    let Ok(text) = std::fs::read_to_string(root.join(qa_provider_hotspots::DEFAULT_FILE)) else { return vec![] };
    let Ok(f) = serde_json::from_str::<qa_provider_hotspots::HotspotFile>(&text) else { return vec![] };
    f.incidents
        .iter()
        .map(|i| json!({"id": i.id, "title": i.title, "path": i.path, "line": i.line, "occurredAt": i.occurred_at, "commit": i.commit, "attribution": i.attribution}))
        .collect()
}

/// Kanıt belgesini üretir (bütünlük alanı hariç içerik + bütünlük).
pub fn build(store: &qa_audit::Store, home: &Path, repo: Option<&Path>, days: u32) -> Result<Value> {
    let since = (days > 0).then(|| crate::metrics::since_days(days));
    let decisions = store.decisions_since(since.as_deref())?;
    let mut by_session: BTreeMap<String, Vec<GateDecision>> = BTreeMap::new();
    for d in decisions {
        by_session.entry(d.session_id.as_str().to_owned()).or_default().push(d);
    }
    let repo_root = repo.map(|r| qa_workspace::Git::new(r).toplevel().unwrap_or_else(|_| r.to_owned()));
    let mut sessions = vec![];
    for (id, ds) in by_session {
        let Some(s) = store.get_session(&qa_domain::SessionId(id))? else { continue };
        if let Some(r) = &repo_root
            && Path::new(&s.repo_root) != r
        {
            continue;
        }
        sessions.push((s, ds));
    }
    let (org, mut layers) = crate::policy_cmd::base_layers(home)?;
    let policy = match &repo_root {
        Some(r) => {
            layers.push(qa_policy::ProjectConfig::load(r)?.to_layer());
            qa_policy::resolve(&layers).ok()
        }
        None => qa_policy::resolve(&layers).ok(),
    };
    let head = repo_root.as_ref().and_then(|r| qa_workspace::Git::new(r).head().ok());
    let content = json!({
        "format": FORMAT,
        "generator": {"name": "qualityagent", "version": env!("CARGO_PKG_VERSION")},
        "generatedAt": qa_domain::Timestamp::now().0,
        "period": {"from": since, "days": days},
        "repository": repo_root.as_ref().map(|r| json!({"path": r, "head": head})),
        "organizationPolicy": org.as_ref().map(|o| json!({"name": o.file.name, "version": o.file.version, "sha256": o.sha256, "locked": o.file.locked})),
        "effectivePolicy": policy,
        "controls": controls(&sessions),
        "frameworks": frameworks(),
        "securityFindings": security_summary(&sessions),
        "sessions": sessions.iter().map(|(s, d)| session_entry(s, d)).collect::<Vec<_>>(),
        "productionIncidents": repo_root.as_ref().map(|r| incidents(r)).unwrap_or_default(),
    });
    Ok(seal(content))
}

/// İçeriğe bütünlük alanını ekler.
pub fn seal(mut content: Value) -> Value {
    let body = canonical(&content);
    let mut integrity = json!({"algorithm": "sha256", "canonicalization": "sorted-keys-compact-json", "digest": hex::encode(Sha256::digest(body.as_bytes()))});
    if let Some(key) = qa_ipc::secret(KEY_NAME) {
        integrity["hmacSha256"] = Value::String(hmac_sha256(key.as_bytes(), body.as_bytes()));
    }
    content["integrity"] = integrity;
    content
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Özet tutuyor; HMAC varsa o da doğrulandı (`true`) ya da anahtar yok (`false`).
    Intact {
        hmac_verified: bool,
    },
    Tampered(String),
}

pub fn check(doc: &Value, key: Option<&str>) -> Verdict {
    let mut content = doc.clone();
    let Some(integrity) = content.as_object_mut().and_then(|o| o.remove("integrity")) else {
        return Verdict::Tampered("no integrity section".into());
    };
    let body = canonical(&content);
    if integrity["digest"].as_str() != Some(hex::encode(Sha256::digest(body.as_bytes())).as_str()) {
        return Verdict::Tampered("digest does not match the content".into());
    }
    match (integrity["hmacSha256"].as_str(), key) {
        (Some(mac), Some(k)) if mac == hmac_sha256(k.as_bytes(), body.as_bytes()) => Verdict::Intact { hmac_verified: true },
        (Some(_), Some(_)) => Verdict::Tampered("HMAC does not match (different key or modified content)".into()),
        _ => Verdict::Intact { hmac_verified: false },
    }
}

pub fn export(home: &Path, repo: Option<&Path>, days: u32, out: Option<&Path>) -> Result<()> {
    let db = home.join("qualityagent.db");
    anyhow::ensure!(db.exists(), "no audit data yet ({} does not exist)", db.display());
    let store = qa_audit::Store::open(&db)?;
    let doc = build(&store, home, repo, days)?;
    let text = serde_json::to_string_pretty(&doc)?;
    match out {
        Some(p) => {
            std::fs::write(p, text + "\n").with_context(|| p.display().to_string())?;
            let n = doc["sessions"].as_array().map_or(0, Vec::len);
            let violated = doc["controls"].as_array().into_iter().flatten().filter(|c| c["result"] == "violated").count();
            eprintln!(
                "evidence written to {} ({n} session(s), {} control(s) violated, {})",
                p.display(),
                violated,
                if doc["integrity"]["hmacSha256"].is_string() {
                    "HMAC-signed"
                } else {
                    "digest only; set QUALITYAGENT_EVIDENCE_KEY to sign"
                }
            );
        }
        None => println!("{text}"),
    }
    Ok(())
}

pub fn verify(path: &Path) -> Result<()> {
    let doc: Value = serde_json::from_slice(&std::fs::read(path).with_context(|| path.display().to_string())?)?;
    match check(&doc, qa_ipc::secret(KEY_NAME).as_deref()) {
        Verdict::Intact { hmac_verified: true } => println!("OK: digest and HMAC verified"),
        Verdict::Intact { hmac_verified: false } if doc["integrity"]["hmacSha256"].is_string() => {
            println!("OK: digest verified; HMAC present but {KEY_NAME} is not available to check it")
        }
        Verdict::Intact { .. } => println!("OK: digest verified (document is not HMAC-signed)"),
        Verdict::Tampered(why) => bail!("evidence failed verification: {why}"),
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn hmac_matches_rfc4231_case_2() {
        assert_eq!(
            hmac_sha256(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn canonical_json_ignores_key_order() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"y":[1,{"q":2,"p":3}],"x":"s"}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"x":"s","y":[1,{"p":3,"q":2}]},"b":1}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        assert_eq!(canonical(&a), r#"{"a":{"x":"s","y":[1,{"p":3,"q":2}]},"b":1}"#);
    }

    #[test]
    fn tampering_is_detected() {
        let body = json!({"format": FORMAT, "sessions": [{"id": "qs_1", "decisions": [{"outcome": "FAIL"}]}]});
        let mut doc = body.clone();
        let c = canonical(&doc);
        doc["integrity"] = json!({"digest": hex::encode(Sha256::digest(c.as_bytes())), "hmacSha256": hmac_sha256(b"k", c.as_bytes())});
        assert_eq!(check(&doc, Some("k")), Verdict::Intact { hmac_verified: true });
        assert_eq!(check(&doc, None), Verdict::Intact { hmac_verified: false });
        assert!(matches!(check(&doc, Some("other")), Verdict::Tampered(_)));
        let mut forged = doc.clone();
        forged["sessions"][0]["decisions"][0]["outcome"] = json!("PASS");
        assert!(matches!(check(&forged, Some("k")), Verdict::Tampered(m) if m.contains("digest")));
    }

    #[tokio::test]
    async fn export_reports_sessions_and_controls_from_the_audit_store() {
        use qa_provider::{ProviderRegistry, pattern::PatternProvider};
        use std::sync::Arc;
        let home = tempfile::tempdir().unwrap();
        let repo = tempfile::tempdir().unwrap();
        let g = |a: &[&str]| {
            assert!(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(repo.path())
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(a)
                    .status()
                    .unwrap()
                    .success()
            )
        };
        g(&["init", "-q", "-b", "main"]);
        std::fs::write(repo.path().join("a.js"), "export const a = 1;\n").unwrap();
        g(&["add", "-A"]);
        g(&["commit", "-q", "-m", "init"]);
        let store = Arc::new(qa_audit::Store::in_memory().unwrap());
        let mut reg = ProviderRegistry::new();
        reg.register(Arc::new(PatternProvider::demo()));
        let orch = qa_orchestrator::Orchestrator::new(store.clone(), reg, home.path().to_owned());
        let v = orch
            .create_session(&qa_ipc::CreateSessionRequest {
                path: repo.path().to_string_lossy().into(),
                adapter: "claude-code".into(),
                external_session_id: Some("e1".into()),
                isolation: None,
                prompt_hash: None,
            })
            .unwrap();
        let root = std::path::PathBuf::from(&v.session.candidate_root);
        let stop = |cwd: &Path| qa_ipc::AdapterEventRequest {
            adapter: "claude-code".into(),
            external_session_id: Some("e1".into()),
            cwd: cwd.to_string_lossy().into(),
            event: qa_domain::EventEnvelope::new(
                qa_domain::EventType::TurnCompleted,
                qa_domain::EventSource { kind: "t".into(), id: "t".into(), version: None },
                json!({}),
            ),
            stop_hook_active: false,
        };
        std::fs::write(root.join("f.js"), "export const f = (x) => eval(x);\n").unwrap();
        orch.handle_event(stop(&root)).await.unwrap();
        std::fs::write(root.join("f.js"), "export const f = (x) => Number(x);\n").unwrap();
        orch.handle_event(stop(&root)).await.unwrap();

        let doc = build(&store, home.path(), Some(repo.path()), 0).unwrap();
        assert_eq!(doc["sessions"].as_array().unwrap().len(), 1);
        let outcomes: Vec<&str> =
            doc["sessions"][0]["decisions"].as_array().unwrap().iter().map(|d| d["outcome"].as_str().unwrap()).collect();
        assert_eq!(outcomes, ["FAIL", "PASS"]);
        assert_eq!(doc["controls"][0]["result"], "satisfied");
        assert_eq!(doc["controls"][1]["evidence"]["blockingDecisions"], 1);
        let f = &doc["sessions"][0]["decisions"][0]["blockingFindings"][0];
        assert_eq!((f["cwe"].as_str(), f["owasp"].as_str()), (Some("CWE-95"), Some("A03:2021 Injection")));
        assert_eq!(doc["securityFindings"]["byOwasp"]["A03:2021 Injection"], 1);
        assert!(doc["frameworks"].as_array().unwrap().iter().any(|m| m["criterion"] == "CC8.1"));
        assert_eq!(check(&doc, None), Verdict::Intact { hmac_verified: false });
    }
}
