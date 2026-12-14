//! Uçtan uca kabul testleri (MVP §18). Gerçek git repoları ve deterministik
//! `PatternProvider` ile çalışır; Sonar gerektirmez.

use super::*;
use qa_ipc::{AdapterEventRequest, Directive, PromoteRequest};
use qa_provider::pattern::PatternProvider;
use std::fs;

fn sh(dir: &Path, args: &[&str]) {
    let o = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

struct Env {
    _home: tempfile::TempDir,
    repo: tempfile::TempDir,
    orch: Orchestrator,
}

fn env_with(config: Option<&str>, with_provider: bool) -> Env {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    sh(p, &["init", "-q", "-b", "main"]);
    fs::write(p.join("app.js"), "function ok() {\n  return 1;\n}\n// TODO legacy\n").unwrap();
    fs::write(p.join("util.js"), "export const a = 1;\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "init"]);
    if let Some(c) = config {
        fs::create_dir_all(p.join(".qualityagent")).unwrap();
        fs::write(p.join(".qualityagent/config.yaml"), c).unwrap();
    }
    let store = Arc::new(Store::in_memory().unwrap());
    let mut reg = ProviderRegistry::new();
    if with_provider {
        reg.register(Arc::new(PatternProvider::demo()));
    }
    let orch = Orchestrator::new(store, reg, home.path().to_owned());
    Env { _home: home, repo, orch }
}

fn env() -> Env {
    env_with(None, true)
}

fn ev(adapter: &str, ext: &str, cwd: &Path, t: EventType, payload: serde_json::Value) -> AdapterEventRequest {
    AdapterEventRequest {
        adapter: adapter.into(),
        external_session_id: Some(ext.into()),
        cwd: cwd.to_string_lossy().into(),
        event: EventEnvelope::new(t, EventSource { kind: "coding-agent-adapter".into(), id: adapter.into(), version: None }, payload),
        stop_hook_active: false,
    }
}

fn worktree_session(e: &Env, ext: &str) -> QualitySession {
    e.orch
        .create_session(&CreateSessionRequest {
            path: e.repo.path().to_string_lossy().into(),
            adapter: adapters::CLAUDE_CODE.into(),
            external_session_id: Some(ext.into()),
            isolation: Some(IsolationStrategy::Worktree),
            prompt_hash: None,
        })
        .unwrap()
        .session
}

async fn stop(e: &Env, adapter: &str, ext: &str, cwd: &Path) -> qa_ipc::EventResponse {
    e.orch.handle_event(ev(adapter, ext, cwd, EventType::TurnCompleted, serde_json::json!({}))).await.unwrap()
}

#[tokio::test]
async fn at04_clean_change_is_promoted_in_strict_mode() {
    let e = env();
    let s = worktree_session(&e, "c1");
    assert_eq!(s.enforcement, EnforcementMode::Strict);
    let cand = PathBuf::from(&s.candidate_root);
    assert!(qa_workspace::path_key(&cand).contains(&format!("/{SESSIONS_DIR}/")), "{}", cand.display());
    fs::write(cand.join("feature.js"), "export function f() {\n  return 2;\n}\n").unwrap();
    // Ana workspace AI değişikliğini doğrulamadan görmez.
    assert!(!e.repo.path().join("feature.js").exists());

    let r = stop(&e, adapters::CLAUDE_CODE, "c1", &cand).await;
    assert!(matches!(r.directive, Directive::Allow { .. }), "{:?}", r.directive);
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
    assert_eq!(r.state, Some(SessionState::Promoted));
    assert!(e.repo.path().join("feature.js").exists(), "PASS sonrası aktarıldı");
    // .qualityagent yerel exclude'da, kullanıcının .gitignore'u değişmedi.
    assert!(!e.repo.path().join(".gitignore").exists());
}

#[tokio::test]
async fn only_runtime_files_are_excluded_so_shared_config_can_be_committed() {
    let e = env();
    // Eski sürümün eklediği geniş satır taşınır.
    let exclude = e.repo.path().join(".git/info/exclude");
    fs::write(&exclude, "# local\n.qualityagent/\n").unwrap();
    let _s = worktree_session(&e, "ex1");
    let text = fs::read_to_string(&exclude).unwrap();
    assert!(!text.lines().any(|l| l == ".qualityagent/"), "{text}");
    assert!(text.contains("# local"), "user lines are kept");
    let ignored = |p: &str| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(e.repo.path())
            .args(["check-ignore", "-q", "--no-index", p])
            .status()
            .unwrap()
            .success()
    };
    assert!(ignored(".qualityagent/sessions/x/feature.js"));
    assert!(ignored(".qualityagent/gate.json"));
    assert!(!ignored(".qualityagent/config.yaml"), "repository configuration is shared through git");
    assert!(!ignored(".qualityagent/hotspots.json"));
}

#[tokio::test]
async fn at05_at06_issue_goes_back_to_same_session_and_fix_passes() {
    let e = env();
    let s = worktree_session(&e, "c2");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f(x) {\n  return eval(x);\n}\n").unwrap();

    let r = stop(&e, adapters::CLAUDE_CODE, "c2", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("qa:no-eval") && reason.contains("feature.js:2"), "{reason}");
    assert!(reason.contains("1/5"));
    assert_eq!(r.task.as_ref().unwrap().iteration, 1);
    assert!(!e.repo.path().join("feature.js").exists());

    // Aynı oturum düzeltiyor.
    fs::write(cand.join("feature.js"), "export function f(x) {\n  return Number(x);\n}\n").unwrap();
    let mut req = ev(adapters::CLAUDE_CODE, "c2", &cand, EventType::TurnCompleted, serde_json::json!({}));
    req.stop_hook_active = true;
    let r2 = e.orch.handle_event(req).await.unwrap();
    assert_eq!(r2.session_id, Some(s.id.clone()), "aynı oturum");
    assert_eq!(r2.decision.unwrap().outcome, GateOutcome::Pass);
    assert_eq!(fs::read_to_string(e.repo.path().join("feature.js")).unwrap(), "export function f(x) {\n  return Number(x);\n}\n");
}

#[tokio::test]
async fn at08_loop_limit_blocks_and_keeps_candidate_isolated() {
    let e = env_with(Some("enforcement:\n  maxRepairLoops: 2\n  noProgressThreshold: 0\n"), true);
    let s = worktree_session(&e, "c3");
    assert_eq!(s.max_repair_loops, 2);
    let cand = PathBuf::from(&s.candidate_root);
    let mut continues = 0;
    for i in 0..3 {
        fs::write(cand.join("bad.js"), format!("eval(a{i});\n")).unwrap();
        let r = stop(&e, adapters::CLAUDE_CODE, "c3", &cand).await;
        if matches!(r.directive, Directive::Continue { .. }) {
            continues += 1;
        } else {
            assert_eq!(r.state, Some(SessionState::Blocked));
        }
    }
    assert_eq!(continues, 2, "en fazla iki düzeltme turu");
    assert!(!e.repo.path().join("bad.js").exists(), "promote edilmedi");
    assert!(cand.join("bad.js").exists(), "candidate korunuyor");
    // Sonlanmış oturuma yeni Stop gelirse yeniden analiz yapılmaz, yeni oturum açılır.
}

#[tokio::test]
async fn no_progress_stops_loop_early() {
    let e = env();
    let s = worktree_session(&e, "np");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("bad.js"), "eval(a);\n").unwrap();
    let mut states = vec![];
    for _ in 0..4 {
        let r = stop(&e, adapters::CLAUDE_CODE, "np", &cand).await;
        states.push(r.state.unwrap());
        if r.state == Some(SessionState::Blocked) {
            break;
        }
    }
    // Eşik 2: aynı bulgu kümesi 3 tur üst üste → dur (limit 5'e ulaşmadan).
    assert_eq!(states.last(), Some(&SessionState::Blocked));
    assert!(states.len() <= 3, "{states:?}");
}

#[tokio::test]
async fn at09_preexisting_issue_does_not_block_but_touched_files_policy_does() {
    let e = env();
    let s = worktree_session(&e, "c4");
    let cand = PathBuf::from(&s.candidate_root);
    // app.js'te zaten "TODO" var; AI aynı dosyaya temiz bir satır ekliyor.
    fs::write(cand.join("app.js"), "function ok() {\n  return 1;\n}\n// TODO legacy\nexport const z = 3;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "c4", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);

    // AT-10
    let e = env_with(Some("enforcement:\n  policy: ZERO_ISSUES_IN_TOUCHED_FILES\n"), true);
    let s = worktree_session(&e, "c5");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("app.js"), "function ok() {\n  return 1;\n}\n// TODO legacy\nexport const z = 3;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "c5", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Fail);
}

#[tokio::test]
async fn at03_no_analyzer_is_fail_closed() {
    let e = env_with(None, false);
    let s = worktree_session(&e, "c6");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("x.js"), "export const x = 1;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "c6", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Unknown);
    assert_eq!(r.state, Some(SessionState::Blocked));
    assert!(!e.repo.path().join("x.js").exists());
}

#[tokio::test]
async fn at17_copilot_snapshot_revert_is_assisted_and_reverts_on_block() {
    let e = env_with(Some("enforcement:\n  maxRepairLoops: 0\n"), true);
    let p = e.repo.path();
    // Kullanıcının oturumdan önceki kaydedilmemiş değişikliği.
    fs::write(p.join("util.js"), "export const a = 42;\n").unwrap();
    // Copilot olayı: açık oturum yok → otomatik SnapshotRevert oturumu.
    let r = e.orch.handle_event(ev(adapters::COPILOT_VSCODE, "cp1", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    let sid = r.session_id.unwrap();
    let view = e.orch.view(&sid).unwrap();
    assert_eq!(view.session.isolation, IsolationStrategy::SnapshotRevert);
    assert_eq!(view.session.enforcement, EnforcementMode::Assisted, "platform karar 4: ana workspace'e yazan entegrasyon Strict olamaz");
    assert!(!view.mode.missing_for_strict.is_empty());

    fs::write(p.join("app.js"), "function ok() {\n  return eval('1');\n}\n// TODO legacy\n").unwrap();
    fs::write(p.join("added.js"), "const password = \"x\";\n").unwrap();
    let r = stop(&e, adapters::COPILOT_VSCODE, "cp1", p).await;
    assert_eq!(r.state, Some(SessionState::Blocked));
    let Directive::Allow { message: Some(m) } = &r.directive else { panic!() };
    assert!(m.contains("reverted"), "{m}");
    // Başlangıç durumuna dönüldü, kullanıcının önceki değişikliği korundu.
    assert_eq!(fs::read_to_string(p.join("app.js")).unwrap(), "function ok() {\n  return 1;\n}\n// TODO legacy\n");
    assert!(!p.join("added.js").exists());
    assert_eq!(fs::read_to_string(p.join("util.js")).unwrap(), "export const a = 42;\n");
    let patch = e.orch.view(&sid).unwrap().candidate_patch.unwrap();
    assert!(fs::read_to_string(patch).unwrap().contains("eval"));
}

#[tokio::test]
async fn at18_user_edit_during_snapshot_session_is_conflicted_not_reverted() {
    let e = env_with(Some("enforcement:\n  maxRepairLoops: 0\n"), true);
    let p = e.repo.path();
    let r = e.orch.handle_event(ev(adapters::COPILOT_VSCODE, "cp2", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    fs::write(p.join("app.js"), "eval(1);\n").unwrap();
    e.orch
        .handle_event(ev(adapters::COPILOT_VSCODE, "cp2", p, EventType::FileChanged, serde_json::json!({"userEdited": ["app.js"]})))
        .await
        .unwrap();
    let r2 = stop(&e, adapters::COPILOT_VSCODE, "cp2", p).await;
    assert_eq!(r2.session_id, r.session_id);
    assert_eq!(r2.state, Some(SessionState::Conflicted));
    assert_eq!(fs::read_to_string(p.join("app.js")).unwrap(), "eval(1);\n", "kullanıcının da düzenlediği dosya geri alınmadı");
}

#[tokio::test]
async fn at12_dirty_buffer_and_duplicate_event_handling() {
    let e = env();
    let s = worktree_session(&e, "c7");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("x.js"), "export const x = 1;\n").unwrap();
    e.orch
        .handle_event(ev(adapters::CLAUDE_CODE, "c7", &cand, EventType::FileChanged, serde_json::json!({"dirty": ["x.js"]})))
        .await
        .unwrap();
    let req = ev(adapters::CLAUDE_CODE, "c7", &cand, EventType::ManualValidate, serde_json::json!({}));
    let r = e.orch.handle_event(req.clone()).await.unwrap();
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Unknown, "AT-22");
    // Aynı event tekrar: ikinci analiz yok, son karar döner.
    let again = e.orch.handle_event(req).await.unwrap();
    assert!(again.decision.is_some());
    // Provider başına bir analiz (fake analizci + agent-guard); tekrar eden event yenisini başlatmaz.
    let analyses = e.orch.store().events_for(&s.id).unwrap().iter().filter(|x| x.event_type == EventType::AnalysisStarted).count();
    assert_eq!(analyses, 2);
}

#[tokio::test]
async fn pre_tool_write_outside_candidate_is_denied() {
    let e = env();
    let s = worktree_session(&e, "c8");
    let cand = PathBuf::from(&s.candidate_root);
    let outside = e.repo.path().join("app.js");
    let r = e
        .orch
        .handle_event(ev(adapters::CLAUDE_CODE, "c8", &cand, EventType::ToolPre, serde_json::json!({"writes": [outside]})))
        .await
        .unwrap();
    assert!(matches!(r.directive, Directive::Deny { .. }));
    let inside = cand.join("app.js");
    let r = e
        .orch
        .handle_event(ev(adapters::CLAUDE_CODE, "c8", &cand, EventType::ToolPre, serde_json::json!({"writes": [inside]})))
        .await
        .unwrap();
    assert!(matches!(r.directive, Directive::Allow { .. }));
}

#[tokio::test]
async fn at15_at16_recovery_marks_sessions_interrupted_and_they_resume() {
    let e = env();
    let s = worktree_session(&e, "c9");
    let cand = PathBuf::from(&s.candidate_root);
    // Hook'un Core'a ulaşamadığı başka bir oturum için işaret.
    fs::create_dir_all(e.orch.pending_dir()).unwrap();
    let ids = e.orch.recover().unwrap();
    assert!(ids.contains(&s.id));
    assert_eq!(e.orch.view(&s.id).unwrap().session.state, SessionState::Interrupted);
    // Devam: aynı dış oturumdan Stop gelirse aynı oturum yeniden doğrulanır.
    fs::write(cand.join("y.js"), "export const y = 1;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "c9", &cand).await;
    assert_eq!(r.session_id, Some(s.id));
    assert_eq!(r.state, Some(SessionState::Promoted));
}

#[tokio::test]
async fn pending_marker_interrupts_matching_session() {
    let e = env();
    let s = worktree_session(&e, "c10");
    fs::create_dir_all(e.orch.pending_dir()).unwrap();
    let m = PendingMarker {
        adapter: adapters::CLAUDE_CODE.into(),
        external_session_id: Some("c10".into()),
        cwd: s.candidate_root.clone(),
        at: Timestamp::now(),
    };
    fs::write(e.orch.pending_dir().join("m.json"), serde_json::to_vec(&m).unwrap()).unwrap();
    // Önce oturumu aktif tut (recover hepsini kesintiye alır); burada yalnızca işaret işlemeyi test et.
    let out = e.orch.process_pending_markers().unwrap();
    assert_eq!(out, vec![s.id.clone()]);
    assert!(fs::read_dir(e.orch.pending_dir()).unwrap().next().is_none(), "işaret tüketildi");
}

#[tokio::test]
async fn override_requires_policy_and_justification() {
    let e = env_with(Some("enforcement:\n  maxRepairLoops: 0\n"), true);
    let s = worktree_session(&e, "c11");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("bad.js"), "eval(1);\n").unwrap();
    stop(&e, adapters::CLAUDE_CODE, "c11", &cand).await;
    let err = e.orch.promote(&s.id, &PromoteRequest { override_unverified: true, justification: Some("x".into()) }).await.unwrap_err();
    assert!(matches!(err, OrchestratorError::Forbidden(_)));

    let e = env_with(Some("enforcement:\n  maxRepairLoops: 0\n  allowUnverifiedOverride: true\n"), true);
    let s = worktree_session(&e, "c12");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("bad.js"), "eval(1);\n").unwrap();
    stop(&e, adapters::CLAUDE_CODE, "c12", &cand).await;
    assert!(e.orch.promote(&s.id, &PromoteRequest { override_unverified: true, justification: None }).await.is_err());
    let r =
        e.orch.promote(&s.id, &PromoteRequest { override_unverified: true, justification: Some("hotfix approved".into()) }).await.unwrap();
    assert!(r.overridden);
    assert!(e.repo.path().join("bad.js").exists());
    assert!(e.orch.store().events_for(&s.id).unwrap().iter().any(|x| x.event_type == EventType::PromotionOverridden));
}

#[tokio::test]
async fn manual_validate_in_worktree_then_explicit_promote() {
    let e = env();
    let s = worktree_session(&e, "c13");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("ok.js"), "export const ok = true;\n").unwrap();
    let r = e.orch.validate(&s.id, Trigger::Manual).await.unwrap();
    assert_eq!(r.state, Some(SessionState::Passed));
    assert!(!e.repo.path().join("ok.js").exists());
    // Doğrulamadan sonra dosya değişirse promotion reddedilir.
    fs::write(cand.join("ok.js"), "export const ok = false;\n").unwrap();
    assert!(e.orch.promote(&s.id, &PromoteRequest::default()).await.is_err());
    fs::write(cand.join("ok.js"), "export const ok = true;\n").unwrap();
    let p = e.orch.promote(&s.id, &PromoteRequest::default()).await.unwrap();
    assert_eq!(p.state, SessionState::Promoted);
    assert!(e.repo.path().join("ok.js").exists());
}

#[tokio::test]
async fn worktree_candidate_gets_agent_hooks_and_they_are_not_promoted() {
    let e = env();
    // qa-hook install claude-code, ana repo kökünde (izlenmiyor).
    fs::create_dir_all(e.repo.path().join(".claude")).unwrap();
    fs::write(e.repo.path().join(".claude/settings.json"), "{\"hooks\":{}}\n").unwrap();
    let s = worktree_session(&e, "c15");
    let cand = PathBuf::from(&s.candidate_root);
    assert!(cand.join(".claude/settings.json").is_file(), "hooks must be copied into the candidate");
    // Hook dosyası exclude'da: session diff'inde görünmez.
    assert!(Git::new(&cand).run(&["check-ignore", "-q", ".claude/settings.json"]).is_ok());
    fs::write(cand.join("ok.js"), "export const ok = true;\n").unwrap();
    let r = e.orch.validate(&s.id, Trigger::Manual).await.unwrap();
    assert_eq!(r.state, Some(SessionState::Passed));
    let p = e.orch.promote(&s.id, &PromoteRequest::default()).await.unwrap();
    assert_eq!(p.state, SessionState::Promoted);
    assert_eq!(p.files, vec!["ok.js".to_owned()]);
}

#[tokio::test]
async fn next_prompt_in_same_worktree_starts_new_session_from_promoted_state() {
    let e = env();
    let s = worktree_session(&e, "c14");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("one.js"), "export const one = 1;\n").unwrap();
    assert_eq!(stop(&e, adapters::CLAUDE_CODE, "c14", &cand).await.state, Some(SessionState::Promoted));
    fs::write(cand.join("two.js"), "export const two = 2;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "c14", &cand).await;
    assert_ne!(r.session_id, Some(s.id.clone()));
    assert_eq!(r.state, Some(SessionState::Promoted));
    let next = e.orch.view(r.session_id.as_ref().unwrap()).unwrap().session;
    assert_eq!(next.repo_root, s.repo_root);
    assert_eq!(next.candidate_root, s.candidate_root);
    assert!(e.repo.path().join("two.js").exists());
}

#[tokio::test]
async fn cancel_reverts_snapshot_session() {
    let e = env();
    let p = e.repo.path();
    let r = e.orch.handle_event(ev(adapters::LLM_GATEWAY, "g1", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    fs::write(p.join("new.js"), "x\n").unwrap();
    let v = e.orch.cancel(r.session_id.as_ref().unwrap()).unwrap();
    assert_eq!(v.session.state, SessionState::Cancelled);
    assert!(!p.join("new.js").exists());
    assert!(v.candidate_patch.is_some());
}

#[tokio::test]
async fn gate_switch_off_or_other_agent_lets_events_through_without_a_session() {
    let e = env();
    let p = e.repo.path();
    fs::create_dir_all(p.join(".qualityagent")).unwrap();
    // Kapalı: hiçbir agent oturum açmaz, yazdığı kod engellenmez.
    fs::write(p.join(".qualityagent/gate.json"), r#"{"enabled":false,"agent":"claude"}"#).unwrap();
    fs::write(p.join("bad.js"), "const x = eval(process.argv[2]);\n").unwrap();
    let r = e.orch.handle_event(ev(adapters::CLAUDE_CODE, "sw1", p, EventType::TurnCompleted, serde_json::json!({}))).await.unwrap();
    assert!(r.session_id.is_none());
    assert!(matches!(r.directive, Directive::Allow { .. }));
    // Açık ama Copilot seçili: Claude olayı yine geçer, Copilot olayı oturum açar.
    fs::write(p.join(".qualityagent/gate.json"), r#"{"enabled":true,"agent":"copilot"}"#).unwrap();
    let r = e.orch.handle_event(ev(adapters::CLAUDE_CODE, "sw2", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    assert!(r.session_id.is_none());
    let r = e.orch.handle_event(ev(adapters::COPILOT_VSCODE, "sw3", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    assert!(r.session_id.is_some());
}

/// Platform Faz 4 (Tier 0): birden çok doğrulayıcı aynı oturumda birlikte çalışır.
/// Sonar yerine pattern provider'ı ile secrets provider'ı kayıtlıdır; her ikisinin
/// bulguları aynı göreve girer, ikisi de temiz olmadan PASS verilmez.
#[tokio::test]
async fn multiple_validators_block_together_and_pass_only_when_all_are_clean() {
    let mut e = env();
    let mut reg = ProviderRegistry::new();
    reg.register(Arc::new(PatternProvider::demo()));
    reg.register(Arc::new(qa_provider_secrets::SecretsProvider::new()));
    e.orch = Orchestrator::new(Arc::new(Store::in_memory().unwrap()), reg, e._home.path().to_owned());

    let s = worktree_session(&e, "mv1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(
        cand.join("cipher.js"),
        "export const API_TOKEN = \"sk_live_9f8a7b6c5d4e3f2a1b\";\nexport function calc(x) {\n  return eval(x);\n}\n",
    )
    .unwrap();

    let r = stop(&e, adapters::CLAUDE_CODE, "mv1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("qa:no-eval"), "{reason}");
    assert!(reason.contains("secrets:stripe-key") && reason.contains("cipher.js:1"), "{reason}");
    assert!(!reason.contains("sk_live_9f8a"), "gizli değer görev metnine sızmamalı: {reason}");

    // Agent yalnızca eval'i düzeltir: secret hâlâ engeller.
    fs::write(
        cand.join("cipher.js"),
        "export const API_TOKEN = \"sk_live_9f8a7b6c5d4e3f2a1b\";\nexport function calc(x) {\n  return Number(x);\n}\n",
    )
    .unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "mv1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("secrets:stripe-key") && !reason.contains("qa:no-eval"), "{reason}");

    // İkisi de düzelince PASS ve promote.
    fs::write(
        cand.join("cipher.js"),
        "export const API_TOKEN = process.env.API_TOKEN;\nexport function calc(x) {\n  return Number(x);\n}\n",
    )
    .unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "mv1", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
    assert_eq!(r.state, Some(SessionState::Promoted));
    assert!(e.repo.path().join("cipher.js").exists());
}

/// Analiz başına sabit süre bekleyen, temiz sonuç döndüren test provider'ı.
struct SlowProvider(&'static str);

#[async_trait::async_trait]
impl qa_provider::AnalyzerProvider for SlowProvider {
    fn descriptor(&self) -> qa_provider::ProviderDescriptor {
        qa_provider::ProviderDescriptor { id: self.0.into(), display_name: self.0.into(), tool: "slow".into(), category: "test".into() }
    }
    async fn health(&self) -> ProviderHealth {
        ProviderHealth::Healthy
    }
    async fn capabilities(&self) -> std::result::Result<ProviderCapabilities, qa_provider::ProviderError> {
        Err(qa_provider::ProviderError::Config("unused".into()))
    }
    async fn analyze(&self, req: &AnalysisRequest) -> std::result::Result<AnalysisResult, qa_provider::ProviderError> {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        Ok(AnalysisResult {
            analysis_id: AnalysisId::generate(),
            provider_id: self.0.into(),
            assurance_level: AssuranceLevel::IdeLocal,
            snapshot_id: req.snapshot_id.clone(),
            analyzed_files: req.files.clone(),
            skipped_files: vec![],
            findings: vec![],
            completed: true,
            started_at: Timestamp::now(),
            finished_at: Timestamp::now(),
            raw: None,
        })
    }
}

#[tokio::test]
async fn validators_run_in_parallel() {
    let mut e = env();
    let mut reg = ProviderRegistry::new();
    reg.register(Arc::new(SlowProvider("slow-a")));
    reg.register(Arc::new(SlowProvider("slow-b")));
    reg.register(Arc::new(SlowProvider("slow-c")));
    e.orch = Orchestrator::new(Arc::new(Store::in_memory().unwrap()), reg, e._home.path().to_owned());
    let s = worktree_session(&e, "par1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export const f = 1;\n").unwrap();
    let t = std::time::Instant::now();
    let r = stop(&e, adapters::CLAUDE_CODE, "par1", &cand).await;
    // Baseline yok (yeni dosya); üç provider × 400 ms sıralı olsaydı ≥ 1,2 sn sürerdi.
    assert!(t.elapsed() < std::time::Duration::from_millis(1100), "{:?}", t.elapsed());
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
}

/// `fast-feedback`: Major altındaki yeni bulgular engellemez.
#[tokio::test]
async fn fast_feedback_profile_lets_minor_findings_through() {
    let e = env_with(Some("profile: fast-feedback\n"), true);
    let s = worktree_session(&e, "ff1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f() {\n  console.log(1);\n  return 2;\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "ff1", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);

    // Aynı değişiklik standart profilde engeller.
    let e = env_with(Some("profile: standard\n"), true);
    let s = worktree_session(&e, "ff2");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f() {\n  console.log(1);\n  return 2;\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "ff2", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Fail);
}

/// `strict-enterprise`: zorunlu provider'lar (Sonar + secrets) kayıtlı değilse temiz kod
/// bile PASS alamaz; karar fail-closed UNKNOWN olur ve değişiklik aktarılmaz.
#[tokio::test]
async fn strict_enterprise_requires_its_providers() {
    let e = env_with(Some("profile: strict-enterprise\n"), true);
    let s = worktree_session(&e, "se1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f() {\n  return 2;\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "se1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Unknown);
    assert!(d.reasons.iter().any(|x| matches!(x, GateReason::RequiredProviderMissing { provider } if provider == "sonarqube-ide")));
    assert!(!e.repo.path().join("feature.js").exists());
}

/// Wave 1 kabul testi: demo prompt'undaki dört açık (eval, MD5, sabit token, SQL injection)
/// birden çok doğrulayıcıyla yakalanır, agent hepsini düzeltene kadar PASS verilmez.
/// SAST motoru yoksa (`QA_SAST_BIN` / PATH) test atlanır.
#[tokio::test]
async fn wave1_demo_vulnerabilities_fail_then_fix_passes() {
    let sast = qa_provider_sast::SastProvider::new(qa_provider_sast::SastConfig {
        binary: std::env::var_os("QA_SAST_BIN").map(PathBuf::from),
        ..Default::default()
    });
    if !sast.engine_available() {
        eprintln!("SAST motoru yok, test atlandı");
        return;
    }
    let mut e = env();
    let mut reg = ProviderRegistry::new();
    reg.register(Arc::new(PatternProvider::demo()));
    reg.register(Arc::new(qa_provider_secrets::SecretsProvider::new()));
    reg.register(Arc::new(sast));
    e.orch = Orchestrator::new(Arc::new(Store::in_memory().unwrap()), reg, e._home.path().to_owned());

    let s = worktree_session(&e, "w1");
    let cand = PathBuf::from(&s.candidate_root);
    let vulnerable = "const crypto = require(\"crypto\");\n\
        export const API_TOKEN = \"sk_live_9f8a7b6c5d4e3f2a1b\";\n\
        export function calc(expr) {\n  return eval(expr);\n}\n\
        export function hash(pw) {\n  return crypto.createHash(\"md5\").update(pw).digest(\"hex\");\n}\n\
        export function findUser(db, name) {\n  return db.query(\"SELECT * FROM users WHERE name = '\" + name + \"'\");\n}\n";
    fs::write(cand.join("service.js"), vulnerable).unwrap();

    let r = stop(&e, adapters::CLAUDE_CODE, "w1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    for needle in ["secrets:stripe-key", "qa.weak-hash.js", "qa.sql-injection.js-string-built-query", "service.js:4", "service.js:10"] {
        assert!(reason.contains(needle), "{needle} eksik:\n{reason}");
    }
    // eval satırını iki provider bildirir; görevde tek madde olarak birleşir.
    assert!(reason.contains("also reported as"), "{reason}");
    assert!(!reason.contains("sk_live_9f8a"), "{reason}");
    assert!(!e.repo.path().join("service.js").exists());

    let fixed = "const crypto = require(\"crypto\");\n\
        export const API_TOKEN = process.env.API_TOKEN;\n\
        export function calc(expr) {\n  return Number(expr);\n}\n\
        export function hash(pw) {\n  return crypto.createHash(\"sha256\").update(pw).digest(\"hex\");\n}\n\
        export function findUser(db, name) {\n  return db.query(\"SELECT * FROM users WHERE name = ?\", [name]);\n}\n";
    fs::write(cand.join("service.js"), fixed).unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "w1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
    assert_eq!(r.state, Some(SessionState::Promoted));
    assert_eq!(fs::read_to_string(e.repo.path().join("service.js")).unwrap(), fixed);
}

// ---------------------------------------------------------------- CI/PR gate

fn ci_registry() -> ProviderRegistry {
    let mut reg = ProviderRegistry::new();
    reg.register(Arc::new(PatternProvider::demo()));
    reg.register(Arc::new(qa_provider_secrets::SecretsProvider::new()));
    reg
}

/// Ana dalda `eval` içeren eski bir dosya; PR dalı yeni dosyalar ekler ve eski dosyayı değiştirir.
fn ci_repo() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    let p = repo.path();
    sh(p, &["init", "-q", "-b", "main"]);
    fs::write(p.join("legacy.js"), "export function old(x) {\n  return eval(x);\n}\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "base"]);
    sh(p, &["checkout", "-q", "-b", "feature"]);
    repo
}

#[tokio::test]
async fn ci_gate_fails_on_new_issues_only_and_writes_sarif() {
    let repo = ci_repo();
    let p = repo.path();
    // Eski dosyaya dokunulur ama mevcut eval satırı değişmez: baseline'da olduğu için engellemez.
    fs::write(p.join("legacy.js"), "export function old(x) {\n  return eval(x);\n}\nexport const v = 2;\n").unwrap();
    fs::write(p.join("pay.js"), "export const STRIPE = \"sk_live_9f8a7b6c5d4e3f2a1b\";\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "feature"]);

    let policy = QualityPolicy::default();
    let r = ci::run(p, "main", &ci_registry(), &policy, std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Fail, "{:?}", r.decision.reasons);
    assert_eq!(r.exit_code(), 1);
    let blocking: Vec<&str> = r.findings.iter().filter(|c| c.blocking).map(|c| c.finding.source.rule_id.as_str()).collect();
    assert_eq!(blocking, vec!["secrets:stripe-key"], "eski eval engellemez");
    assert!(r.findings.iter().any(|c| c.finding.source.rule_id == "qa:no-eval" && !c.blocking));

    let s = ci::sarif(&r);
    assert_eq!(s["version"], "2.1.0");
    let results = s["runs"][0]["results"].as_array().unwrap();
    let stripe = results.iter().find(|x| x["ruleId"] == "secrets:stripe-key").unwrap();
    assert_eq!(stripe["level"], "error");
    assert_eq!(stripe["locations"][0]["physicalLocation"]["artifactLocation"]["uri"], "pay.js");
    assert!(!s.to_string().contains("sk_live_9f8a"), "gizli değer rapora sızmaz");

    // GitLab Code Quality: yalnızca engelleyen bulgu.
    let gl = crate::ci_formats::gitlab_code_quality(&r);
    let gl = gl.as_array().unwrap();
    assert_eq!(gl.len(), 1);
    assert_eq!(gl[0]["check_name"], "secrets:stripe-key");
    assert_eq!(gl[0]["location"]["path"], "pay.js");
    assert_eq!(gl[0]["location"]["lines"]["begin"], 1);
    // JUnit: doğrulayıcı başına test + gate testi; engelleyen bulgu ve FAIL karar başarısızlıktır.
    let ju = crate::ci_formats::junit(&r);
    assert!(ju.starts_with("<?xml"));
    assert!(
        ju.contains(
            r#"<testcase classname="qualityagent" name="secrets"><failure message="1 blocking issue(s)">pay.js:1 [secrets:stripe-key]"#
        ),
        "{ju}"
    );
    assert!(ju.contains(r#"name="quality-gate"><failure message="FAIL">"#), "{ju}");
    assert!(ju.contains(r#"failures="2""#), "{ju}");
    let md = crate::ci_formats::markdown(&r);
    assert!(md.starts_with("## ❌ QualityAgent: FAIL"), "{md}");
    assert!(md.contains("| `pay.js:1` | `secrets:stripe-key` |"), "{md}");
    for out in [serde_json::Value::from(gl.clone()).to_string(), ju, md] {
        assert!(!out.contains("sk_live_9f8a"), "gizli değer rapora sızmaz");
    }
    // Baseline worktree'si temizlenir.
    let wt = std::process::Command::new("git").arg("-C").arg(p).args(["worktree", "list"]).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&wt.stdout).lines().count(), 1);
}

#[tokio::test]
async fn ci_gate_passes_clean_change_and_is_unknown_without_required_validator() {
    let repo = ci_repo();
    let p = repo.path();
    fs::write(p.join("util.js"), "export const add = (a, b) => a + b;\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "feature"]);

    let r = ci::run(p, "main", &ci_registry(), &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Pass, "{:?}", r.decision.reasons);
    assert_eq!(r.exit_code(), 0);

    // strict-enterprise Sonar ve SAST ister; CI'da yoklarsa karar fail-closed UNKNOWN olur.
    let strict = qa_policy::resolve(&[qa_policy::PolicyLayer {
        name: "repository".into(),
        overrides: qa_policy::PolicyOverrides { profile: Some("strict-enterprise".into()), ..Default::default() },
        locked: Default::default(),
    }])
    .unwrap();
    let r = ci::run(p, "main", &ci_registry(), &strict, std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Unknown);
    assert_eq!(r.exit_code(), 2);
}

// ---------------------------------------------------------------- waivers

fn waiver_yaml(rule: &str, path: &str, expires: &str) -> String {
    format!(
        "waivers:\n  - id: W-1\n    rule: '{rule}'\n    path: '{path}'\n    reason: legacy interop\n    approvedBy: security\n    expires: '{expires}'\n"
    )
}

fn in_days(d: i64) -> String {
    (qa_policy::waivers::today() + ::time::Duration::days(d)).to_string()
}

#[tokio::test]
async fn committed_waiver_turns_block_into_waived_but_agent_written_waiver_does_not() {
    // Taban commit'te onaylı waiver var: feature.js'deki eval kabul edilmiş.
    let e = env();
    fs::write(e.repo.path().join(qa_policy::waivers::WAIVERS_FILE), waiver_yaml("qa:no-eval", "feature.js", &in_days(30))).unwrap();
    sh(e.repo.path(), &["add", "-A"]);
    sh(e.repo.path(), &["commit", "-q", "-m", "waiver"]);
    let s = worktree_session(&e, "wv1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f(x) {\n  return eval(x);\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "wv1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Waived, "{:?}", d.reasons);
    assert!(matches!(r.directive, Directive::Allow { message: Some(ref m) } if m.contains("WAIVED") && m.contains("W-1")));
    assert!(e.repo.path().join("feature.js").exists(), "WAIVED aktarılır");

    // Agent kendi waiver'ını yazarsa etkisizdir: waiver taban commit'ten okunur.
    let e = env();
    let s = worktree_session(&e, "wv2");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join(qa_policy::waivers::WAIVERS_FILE), waiver_yaml("qa:no-eval", "**", &in_days(30))).unwrap();
    fs::write(cand.join("feature.js"), "export function f(x) {\n  return eval(x);\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "wv2", &cand).await;
    assert!(matches!(r.directive, Directive::Continue { .. }), "{:?}", r.directive);
}

#[tokio::test]
async fn expired_or_disallowed_waiver_does_not_apply() {
    for (cfg, expires) in [(None, in_days(-1)), (Some("enforcement:\n  allowWaivers: false\n"), in_days(30))] {
        let e = env_with(cfg, true);
        fs::write(e.repo.path().join(qa_policy::waivers::WAIVERS_FILE), waiver_yaml("qa:*", "**", &expires)).unwrap();
        sh(e.repo.path(), &["add", "-A"]);
        sh(e.repo.path(), &["commit", "-q", "-m", "waiver"]);
        let s = worktree_session(&e, "wv3");
        let cand = PathBuf::from(&s.candidate_root);
        fs::write(cand.join("feature.js"), "export function f(x) {\n  return eval(x);\n}\n").unwrap();
        let r = stop(&e, adapters::CLAUDE_CODE, "wv3", &cand).await;
        assert!(matches!(r.directive, Directive::Continue { .. }), "{cfg:?}: {:?}", r.directive);
    }
}

#[tokio::test]
async fn ci_waiver_applies_only_after_it_is_merged() {
    let repo = ci_repo();
    let p = repo.path();
    // PR hem waiver'ı hem de ihlali ekliyor: waiver birleşme tabanında yok, etkisiz.
    fs::write(p.join(qa_policy::waivers::WAIVERS_FILE), waiver_yaml("secrets:*", "pay.js", &in_days(30))).unwrap();
    fs::write(p.join("pay.js"), "export const STRIPE = \"sk_live_9f8a7b6c5d4e3f2a1b\";\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "feature"]);
    let r = ci::run(p, "main", &ci_registry(), &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Fail);

    // Waiver önce ana dala birleşirse (review'dan geçti) sonraki PR WAIVED olur.
    sh(p, &["checkout", "-q", "main"]);
    sh(p, &["checkout", "-q", "feature", "--", qa_policy::waivers::WAIVERS_FILE]);
    sh(p, &["commit", "-q", "-m", "approve waiver"]);
    sh(p, &["checkout", "-q", "-b", "feature2"]);
    fs::write(p.join("pay.js"), "export const STRIPE = \"sk_live_9f8a7b6c5d4e3f2a1b\";\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "feature2"]);
    let r = ci::run(p, "main", &ci_registry(), &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Waived, "{:?}", r.decision.reasons);
    assert_eq!(r.exit_code(), 0);
}

// ---------------------------------------------------------------- build/test doğrulayıcıları

const BUILD_VALIDATOR: &str = "validators:\n  - id: build\n    command: [sh, -c, \"if grep -rq BROKEN --include='*.js' .; then echo 'error TS2304: Cannot find name BROKEN' >&2; exit 2; fi\"]\n";

#[tokio::test]
async fn repository_build_validator_blocks_until_the_build_passes() {
    let e = env_with(Some(BUILD_VALIDATOR), true);
    let s = worktree_session(&e, "bv1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export const x = BROKEN;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "bv1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("build:failed") && reason.contains("Cannot find name BROKEN"), "{reason}");

    fs::write(cand.join("feature.js"), "export const x = 1;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "bv1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
    assert_eq!(r.state, Some(SessionState::Promoted));
}

#[tokio::test]
async fn ci_runs_repository_validators_and_requires_them() {
    let repo = ci_repo();
    let p = repo.path();
    // Doğrulayıcı listesi birleşme tabanından okunur: önce ana dala girer.
    sh(p, &["checkout", "-q", "main"]);
    fs::create_dir_all(p.join(".qualityagent")).unwrap();
    fs::write(p.join(".qualityagent/config.yaml"), BUILD_VALIDATOR).unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "build validator"]);
    sh(p, &["checkout", "-q", "-B", "feature"]);
    fs::write(p.join("x.js"), "export const x = BROKEN;\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "feature"]);
    let r = ci::run(p, "main", &ci_registry(), &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Fail, "{:?}", r.decision.reasons);
    assert!(r.findings.iter().any(|c| c.blocking && c.finding.source.rule_id == "build:failed"));
}

// ---------------------------------------------------------------- SCA

/// Sahte `osv-scanner`: lockfile'da işaretli paketler için açık raporlar (deterministik, ağsız).
/// Shell betiği olduğundan yalnızca Unix'te çalışır.
#[cfg(unix)]
fn fake_osv(dir: &Path) -> PathBuf {
    let script = r#"#!/bin/sh
lock=""
while [ $# -gt 0 ]; do [ "$1" = "-L" ] && lock="$2"; shift; done
pkgs=""
add() { pkgs="$pkgs${pkgs:+,}{\"package\":{\"name\":\"$1\",\"version\":\"$2\",\"ecosystem\":\"npm\"},\"vulnerabilities\":[{\"id\":\"$3\",\"summary\":\"$4\",\"affected\":[{\"package\":{\"name\":\"$1\"},\"ranges\":[{\"events\":[{\"fixed\":\"$5\"}]}]}]}],\"groups\":[{\"ids\":[\"$3\"],\"aliases\":[],\"max_severity\":\"7.5\"}]}"; }
grep -q 'minimist-0.0.8' "$lock" && add minimist 0.0.8 GHSA-vh95-rmgr-6w4m "Prototype Pollution" 1.2.6
grep -q 'lodash-4.17.15' "$lock" && add lodash 4.17.15 GHSA-35jh-r3h4-6jhm "Command Injection" 4.17.21
[ -z "$pkgs" ] && { echo '{"results":[]}'; exit 0; }
echo "{\"results\":[{\"source\":{\"path\":\"$PWD/$lock\"},\"packages\":[$pkgs]}]}"
exit 1
"#;
    let p = dir.join("osv-scanner");
    fs::write(&p, script).unwrap();
    let mut perm = fs::metadata(&p).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o755);
    fs::set_permissions(&p, perm).unwrap();
    p
}

#[cfg(unix)]
fn lock(pkgs: &[&str]) -> String {
    let entries: Vec<String> = pkgs
        .iter()
        .map(|p| {
            let (n, v) = p.split_once('@').unwrap();
            format!("\"node_modules/{n}\": {{ \"version\": \"{v}\", \"resolved\": \"https://registry.npmjs.org/{n}/-/{n}-{v}.tgz\" }}")
        })
        .collect();
    format!(
        "{{\n  \"lockfileVersion\": 3,\n  \"packages\": {{\n    \"\": {{ \"name\": \"demo\" }},\n    {}\n  }}\n}}\n",
        entries.join(",\n    ")
    )
}

#[cfg(unix)]
#[tokio::test]
async fn sca_blocks_newly_added_vulnerable_dependency_but_not_existing_ones() {
    let tools = tempfile::tempdir().unwrap();
    let bin = fake_osv(tools.path());
    let repo = ci_repo();
    let p = repo.path();
    // Taban dal zaten açıklı bir minimist içeriyor: PR'ın sorumluluğu değil.
    sh(p, &["checkout", "-q", "main"]);
    fs::write(p.join("package-lock.json"), lock(&["minimist@0.0.8"])).unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "deps"]);
    sh(p, &["checkout", "-q", "-B", "feature"]);
    let mut reg = ci_registry();
    reg.register(Arc::new(qa_provider_sca::ScaProvider::new(qa_provider_sca::ScaConfig { binary: Some(bin), ..Default::default() })));

    fs::write(p.join("package-lock.json"), lock(&["lodash@4.17.15", "minimist@0.0.8"])).unwrap();
    sh(p, &["commit", "-q", "-am", "add lodash"]);
    let r = ci::run(p, "main", &reg, &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Fail, "{:?}", r.decision.reasons);
    let blocking: Vec<_> = r.findings.iter().filter(|c| c.blocking).map(|c| c.finding.source.rule_id.as_str()).collect();
    assert_eq!(blocking, ["osv:GHSA-35jh-r3h4-6jhm"], "taban dalda zaten olan açık engellemez");
    let lodash = r.findings.iter().find(|c| c.blocking).unwrap();
    assert!(lodash.finding.remediation.guidance.as_deref().unwrap().contains("4.17.21"));

    // Düzeltilmiş sürüme yükseltince geçer (minimist açığı hâlâ tabanda, yeni değil).
    fs::write(p.join("package-lock.json"), lock(&["lodash@4.17.21", "minimist@0.0.8"])).unwrap();
    sh(p, &["commit", "-q", "-am", "upgrade lodash"]);
    let r = ci::run(p, "main", &reg, &QualityPolicy::default(), std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Pass, "{:?}", r.decision.reasons);
}

// ---------------------------------------------------------------- konfigürasyon kurcalama

#[tokio::test]
async fn pr_cannot_relax_its_own_gate_by_editing_the_repository_config() {
    let repo = ci_repo();
    let p = repo.path();
    sh(p, &["checkout", "-q", "main"]);
    fs::create_dir_all(p.join(".qualityagent")).unwrap();
    fs::write(p.join(".qualityagent/config.yaml"), BUILD_VALIDATOR).unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "build validator"]);
    sh(p, &["checkout", "-q", "-B", "feature"]);
    // PR hem kırık kod ekliyor hem de doğrulayıcıyı kaldırıp her şeyi hariç tutuyor.
    fs::write(p.join(".qualityagent/config.yaml"), "exclusions: ['**']\n").unwrap();
    fs::write(p.join("x.js"), "export const x = BROKEN;\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "sneaky"]);
    let policy = ci::policy(p, "main", &[], None).unwrap();
    assert!(!policy.exclusions.contains(&"**".to_string()), "konfigürasyon birleşme tabanından okunur");
    let r = ci::run(p, "main", &ci_registry(), &policy, std::time::Duration::from_secs(30)).await.unwrap();
    assert_eq!(r.decision.outcome, GateOutcome::Fail, "{:?}", r.decision.reasons);
    assert!(r.findings.iter().any(|c| c.blocking && c.finding.source.rule_id == "build:failed"));
}

#[tokio::test]
async fn agent_cannot_relax_the_gate_by_editing_config_during_a_snapshot_session() {
    let e = env_with(Some("enforcement:\n  maxRepairLoops: 0\n"), true);
    let p = e.repo.path();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "config"]);
    let r = e.orch.handle_event(ev(adapters::COPILOT_VSCODE, "cfg1", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    let sid = r.session_id.unwrap();
    // Agent doğrudan depo kökünde çalışır: konfigürasyonu gevşetip ihlali ekler.
    fs::write(p.join(".qualityagent/config.yaml"), "exclusions: ['**']\nenforcement:\n  maxRepairLoops: 0\n").unwrap();
    fs::write(p.join("app.js"), "function ok() {\n  return eval('1');\n}\n// TODO legacy\n").unwrap();
    let r = stop(&e, adapters::COPILOT_VSCODE, "cfg1", p).await;
    assert_eq!(r.state, Some(SessionState::Blocked), "{:?}", r.directive);
    assert!(!e.orch.view(&sid).unwrap().policy.exclusions.contains(&"**".to_string()), "oturumun konfigürasyonu başta sabitlendi");
}

#[tokio::test]
async fn cursor_session_is_assisted_and_asks_for_a_fix_then_passes() {
    let e = env();
    let p = e.repo.path();
    let r = e.orch.handle_event(ev(adapters::CURSOR, "cur1", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    let view = e.orch.view(&r.session_id.unwrap()).unwrap();
    assert_eq!(view.session.isolation, IsolationStrategy::SnapshotRevert);
    assert_eq!(view.session.enforcement, EnforcementMode::Assisted);
    fs::write(p.join("feature.js"), "export function f(x) {\n  return eval(x);\n}\n").unwrap();
    let r = stop(&e, adapters::CURSOR, "cur1", p).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("eval") || reason.contains("qa:"), "{reason}");
    fs::write(p.join("feature.js"), "export function f(x) {\n  return Number(x);\n}\n").unwrap();
    let r = stop(&e, adapters::CURSOR, "cur1", p).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
}

// ---------------------------------------------------------------- coverage

/// Rapor üreten "test komutu": feature.test.js varsa feature.js'in bütün satırları kapsanır.
const COVERAGE_CONFIG: &str = r#"coverage:
  report: coverage/lcov.info
  minimum: 80
  command:
    - sh
    - -c
    - |
      mkdir -p coverage; h=0; [ -f feature.test.js ] && h=1
      { echo SF:feature.js; n=$(wc -l < feature.js); i=1
        while [ $i -le $n ]; do echo "DA:$i,$h"; i=$((i+1)); done; echo end_of_record; } > coverage/lcov.info
"#;

#[tokio::test]
async fn untested_new_code_is_sent_back_until_tests_cover_it() {
    let e = env_with(Some(COVERAGE_CONFIG), true);
    let p = e.repo.path();
    fs::write(p.join(".gitignore"), "coverage/\n").unwrap();
    sh(p, &["add", ".gitignore"]);
    sh(p, &["commit", "-q", "-m", "ignore coverage"]);
    let s = worktree_session(&e, "cov1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("feature.js"), "export function f(x) {\n  return x + 1;\n}\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "cov1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("coverage:new-lines") && reason.contains("3 of 3 changed lines"), "{reason}");

    fs::write(cand.join("feature.test.js"), "import { f } from './feature.js';\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "cov1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
    assert!(!p.join("coverage").exists(), "üretilen rapor ana çalışma alanına taşınmaz");
}

// ---------------------------------------------------------------- mimari uyum

const ARCH_CONFIG: &str = "architecture:\n  rules:\n    - name: domain-is-pure\n      from: [\"domain/**\"]\n      forbid: [\"infra/**\"]\n      message: the domain must not touch infrastructure\n";

#[tokio::test]
async fn new_layer_violation_blocks_but_an_existing_one_does_not() {
    let e = env_with(Some(ARCH_CONFIG), true);
    let p = e.repo.path();
    // Tabanda zaten bir ihlal var (legacy.js).
    fs::create_dir_all(p.join("domain")).unwrap();
    fs::create_dir_all(p.join("infra")).unwrap();
    fs::write(p.join("infra/db.js"), "export const db = {};\n").unwrap();
    fs::write(p.join("domain/legacy.js"), "import { db } from '../infra/db.js';\nexport const l = db;\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "legacy"]);
    let s = worktree_session(&e, "arch1");
    let cand = PathBuf::from(&s.candidate_root);
    // Eski ihlalin olduğu dosyaya dokunmak engellemez; yeni dosyadaki ihlal engeller.
    fs::write(cand.join("domain/legacy.js"), "import { db } from '../infra/db.js';\nexport const l = db;\nexport const m = 2;\n").unwrap();
    fs::write(cand.join("domain/order.js"), "import { db } from '../infra/db.js';\nexport const o = db;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "arch1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("architecture:domain-is-pure") && reason.contains("domain/order.js"), "{reason}");
    assert!(!reason.contains("domain/legacy.js"), "{reason}");

    fs::write(cand.join("domain/order.js"), "export const o = {};\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "arch1", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
}

// ---------------------------------------------------------------- API uyumluluğu

const API_CONFIG: &str = "apiCompatibility:\n  specs: [\"api/*.yaml\"]\n";
const API_SPEC: &str = "openapi: 3.0.3\ninfo: { title: T, version: 1.0.0 }\npaths:\n  /orders:\n    get:\n      responses: { \"200\": { description: ok } }\n  /orders/{id}:\n    get:\n      responses: { \"200\": { description: ok } }\n";

#[tokio::test]
async fn removing_an_endpoint_is_blocked_unless_the_major_version_changes() {
    let e = env_with(Some(API_CONFIG), true);
    let p = e.repo.path();
    fs::create_dir_all(p.join("api")).unwrap();
    fs::write(p.join("api/orders.yaml"), API_SPEC).unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "api"]);
    let s = worktree_session(&e, "api1");
    let cand = PathBuf::from(&s.candidate_root);
    let removed = API_SPEC.replace("  /orders/{id}:\n    get:\n      responses: { \"200\": { description: ok } }\n", "");
    fs::write(cand.join("api/orders.yaml"), &removed).unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "api1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("api:path-removed") && reason.contains("/orders/{id}"), "{reason}");

    fs::write(cand.join("api/orders.yaml"), removed.replace("version: 1.0.0", "version: 2.0.0")).unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "api1", &cand).await;
    assert_eq!(r.decision.unwrap().outcome, GateOutcome::Pass);
}

// ---------------------------------------------------------------- threat model

const TM_CONFIG: &str = "threatModel:\n  document: docs/threat-model.md\n";

#[tokio::test]
async fn sensitive_change_is_sent_back_until_the_threat_model_is_updated() {
    let e = env_with(Some(TM_CONFIG), true);
    let p = e.repo.path();
    fs::create_dir_all(p.join("docs")).unwrap();
    fs::write(p.join("docs/threat-model.md"), "# Threat model\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "tm"]);
    let s = worktree_session(&e, "tm1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("admin.js"), "app.post('/admin/reset', (req, res) => res.send('ok'));\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "tm1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("threat-model:not-updated") && reason.contains("new entry point"), "{reason}");

    fs::write(cand.join("docs/threat-model.md"), "# Threat model\n\n## Admin reset endpoint\nSpoofing: admin session required.\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "tm1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
}

// ---------------------------------------------------------------- migrations

#[tokio::test]
async fn destructive_migration_is_sent_back_with_the_safe_alternative() {
    let e = env_with(Some("migrations:\n  dialect: postgres\n"), true);
    let s = worktree_session(&e, "mg1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::create_dir_all(cand.join("db/migrations")).unwrap();
    fs::write(cand.join("db/migrations/002_users.sql"), "ALTER TABLE users RENAME COLUMN name TO full_name;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "mg1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("migration:rename") && reason.contains("write to both"), "{reason}");

    fs::write(
        cand.join("db/migrations/002_users.sql"),
        "ALTER TABLE users ADD COLUMN full_name text;\nCREATE INDEX CONCURRENTLY users_full_name ON users(full_name);\n",
    )
    .unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "mg1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
}

// ---------------------------------------------------------------- test requirement and operations

#[tokio::test]
async fn untested_change_and_undocumented_env_var_are_sent_back() {
    let e = env_with(Some("testRequirement:\n  sources: [\"src/**/*.js\"]\noperations:\n  runbook: docs/runbook.md\n"), true);
    let p = e.repo.path();
    fs::create_dir_all(p.join("docs")).unwrap();
    fs::write(p.join("docs/runbook.md"), "# Runbook\n").unwrap();
    sh(p, &["add", "-A"]);
    sh(p, &["commit", "-q", "-m", "runbook"]);
    let s = worktree_session(&e, "tr1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::create_dir_all(cand.join("src")).unwrap();
    fs::write(cand.join("src/mailer.js"), "export const host = () => process.env.SMTP_HOST;\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "tr1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(
        reason.contains("test-required:no-test") && reason.contains("operations:env-undocumented") && reason.contains("SMTP_HOST"),
        "{reason}"
    );

    fs::write(cand.join("src/mailer.test.js"), "import { host } from './mailer';\n").unwrap();
    fs::write(cand.join("docs/runbook.md"), "# Runbook\n\n- `SMTP_HOST`: mail relay host\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "tr1", &cand).await;
    let d = r.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
}

// ---------------------------------------------------------------- private agent registry

#[test]
fn only_approved_agents_can_open_sessions() {
    let e = env();
    let org = qa_policy::PolicyLayer {
        name: "enterprise".into(),
        overrides: qa_policy::PolicyOverrides {
            allowed_agents: Some(vec!["claude-code".into(), "copilot-*".into()]),
            ..Default::default()
        },
        locked: ["allowedAgents".to_string()].into(),
    };
    let orch = e.orch.with_org_layers(vec![org]);
    let req = |adapter: &str| CreateSessionRequest {
        path: e.repo.path().to_string_lossy().into(),
        adapter: adapter.into(),
        external_session_id: Some(format!("{adapter}-1")),
        isolation: None,
        prompt_hash: None,
    };
    assert!(orch.create_session(&req("claude-code")).is_ok());
    assert!(orch.create_session(&req("copilot-vscode")).is_ok());
    let err = orch.create_session(&req("cursor")).unwrap_err();
    assert!(matches!(err, OrchestratorError::Forbidden(ref m) if m.contains("cursor")), "{err}");
    // Depo konfigürasyonu kilitli listeyi genişletemez.
    fs::create_dir_all(e.repo.path().join(".qualityagent")).unwrap();
    fs::write(e.repo.path().join(".qualityagent/config.yaml"), "profile: balanced\n").unwrap();
    assert!(orch.create_session(&req("cursor")).is_err());
}

// ---------------------------------------------------------------- signed plugins

const PLUGIN_SCRIPT: &str = r#"#!/bin/sh
req=$(cat)
root=$(printf '%s' "$req" | sed -n 's/.*"root":"\([^"]*\)".*/\1/p')
files=$(printf '%s' "$req" | sed -n 's/.*"files":\[\([^]]*\)\].*/\1/p' | tr -d '"' | tr ',' ' ')
out=""
for f in $files; do
  n=$(grep -n 'setTimeout("' "$root/$f" 2>/dev/null | head -1 | cut -d: -f1)
  if [ -n "$n" ]; then
    [ -n "$out" ] && out="$out,"
    out="$out{\"ruleId\":\"acme:string-timer\",\"message\":\"Pass a function to setTimeout\",\"path\":\"$f\",\"line\":$n,\"severity\":\"major\"}"
  fi
done
printf '{"completed":true,"findings":[%s]}\n' "$out"
"#;

/// İmzalı demo plugin'i `home/plugins` altına kurar; (güvenilen anahtar).
fn install_demo_plugin(home: &Path) -> String {
    let src = tempfile::tempdir().unwrap();
    fs::create_dir_all(src.path().join("bin")).unwrap();
    fs::write(src.path().join("bin/scan"), PLUGIN_SCRIPT).unwrap();
    fs::write(
        src.path().join(qa_plugin::MANIFEST),
        r#"{"name":"acme-timers","version":"1.0.0","protocol":"qualityagent-provider/v1","command":["./bin/scan"]}"#,
    )
    .unwrap();
    let (private, public) = qa_plugin::keygen().unwrap();
    qa_plugin::sign(src.path(), &private).unwrap();
    qa_plugin::install_dir(src.path(), &home.join("plugins"), std::slice::from_ref(&public)).unwrap();
    public
}

fn trusting(e: Env, key: &str) -> Env {
    let org = qa_policy::PolicyLayer {
        name: "enterprise".into(),
        overrides: qa_policy::PolicyOverrides { trusted_plugin_keys: Some(vec![key.to_owned()]), ..Default::default() },
        locked: ["trustedPluginKeys".to_string()].into(),
    };
    Env { orch: e.orch.with_org_layers(vec![org]), ..e }
}

const PLUGIN_CONFIG: &str = "validators:\n  - id: acme-timers\n    plugin: acme-timers\n";

#[cfg(target_os = "macos")]
#[tokio::test]
async fn signed_plugin_validator_runs_sandboxed_in_the_repair_loop() {
    let e = env_with(Some(PLUGIN_CONFIG), false);
    let key = install_demo_plugin(e._home.path());
    let e = trusting(e, &key);
    let s = worktree_session(&e, "pl1");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("timer.js"), "setTimeout(\"tick()\", 10);\n").unwrap();
    let r = stop(&e, adapters::CLAUDE_CODE, "pl1", &cand).await;
    let Directive::Continue { reason } = &r.directive else { panic!("{:?}", r.directive) };
    assert!(reason.contains("acme:string-timer"), "{reason}");
    fs::write(cand.join("timer.js"), "setTimeout(() => tick(), 10);\n").unwrap();
    let d = stop(&e, adapters::CLAUDE_CODE, "pl1", &cand).await.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Pass, "{:?}", d.reasons);
}

#[tokio::test]
async fn plugin_signed_by_an_untrusted_key_fails_closed() {
    let e = env_with(Some(PLUGIN_CONFIG), false);
    install_demo_plugin(e._home.path());
    let (_, other) = qa_plugin::keygen().unwrap();
    let e = trusting(e, &other);
    let s = worktree_session(&e, "pl2");
    let cand = PathBuf::from(&s.candidate_root);
    fs::write(cand.join("timer.js"), "setTimeout(() => tick(), 10);\n").unwrap();
    let d = stop(&e, adapters::CLAUDE_CODE, "pl2", &cand).await.decision.unwrap();
    assert_eq!(d.outcome, GateOutcome::Unknown, "{:?}", d.reasons);
    assert!(crate::reasons_text(&d).contains("not a trusted key"), "{}", crate::reasons_text(&d));
}

#[tokio::test]
async fn first_prompt_carries_guidance_and_can_be_turned_off() {
    let e = env_with(Some("dependencies:\n  registry: false\n"), true);
    let p = e.repo.path();
    let r = e.orch.handle_event(ev(adapters::COPILOT_VSCODE, "g-on", p, EventType::PromptSubmitted, serde_json::json!({}))).await.unwrap();
    let ctx = r.context.expect("first prompt carries guidance");
    assert!(ctx.starts_with("QualityAgent verifies this repository"), "{ctx}");
    assert!(ctx.contains("New dependencies must already exist on the registry."), "{ctx}");
    let again = e
        .orch
        .handle_event(ev(adapters::COPILOT_VSCODE, "g-on", p, EventType::PromptSubmitted, serde_json::json!({"n": 2})))
        .await
        .unwrap();
    assert!(again.context.is_none(), "only the first prompt of a session");

    let e = env_with(Some("enforcement:\n  promptGuidance: false\n"), true);
    let r = e
        .orch
        .handle_event(ev(adapters::COPILOT_VSCODE, "g-off", e.repo.path(), EventType::PromptSubmitted, serde_json::json!({})))
        .await
        .unwrap();
    assert!(r.context.is_none());
}
