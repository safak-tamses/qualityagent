//! `qa-hook`: agent hook'larından çağrılan durumsuz köprü.
//!
//!   qa-hook --adapter claude-code        (stdin: hook JSON, stdout: karar JSON)
//!   qa-hook install claude-code [PATH]   (.claude/settings.json'a hook ekler)
//!   qa-hook install copilot [PATH]       (.github/hooks/qualityagent.json yazar)
//!
//! Core'a ulaşılamazsa agent'ın durmasına izin verilir (sonsuz döngü yok) ama
//! kalıcı bir "doğrulanmadı" işareti bırakılır; Core açılınca oturum INTERRUPTED olur
//! ve değişiklik promote edilmez (MVP §9.1.1).

use qa_hook::*;
use qa_ipc::{EventResponse, RuntimeInfo, home_dir, read_runtime, write_private};
use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(Some(timeout)).build().into()
}

fn healthy(info: &RuntimeInfo) -> bool {
    agent(Duration::from_secs(2)).get(&format!("{}/v1/health", info.base_url())).call().is_ok_and(|r| r.status().is_success())
}

/// Daemon çalışmıyorsa başlatmayı dener (`QUALITYAGENT_NO_AUTOSTART` ile kapatılır).
fn runtime(home: &Path) -> Option<RuntimeInfo> {
    if let Ok(i) = read_runtime(home)
        && healthy(&i)
    {
        return Some(i);
    }
    if std::env::var_os("QUALITYAGENT_NO_AUTOSTART").is_some() {
        return None;
    }
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("qualityagent")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("qualityagent"));
    std::fs::create_dir_all(home).ok()?;
    let log = std::fs::OpenOptions::new().create(true).append(true).open(home.join("daemon.log")).ok()?;
    std::process::Command::new(exe)
        .arg("serve")
        .stdin(std::process::Stdio::null())
        .stdout(log.try_clone().ok()?)
        .stderr(log)
        .spawn()
        .ok()?;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(200));
        if let Ok(i) = read_runtime(home)
            && healthy(&i)
        {
            return Some(i);
        }
    }
    None
}

fn pending_marker(home: &Path, req: &qa_ipc::AdapterEventRequest) {
    let dir = home.join("pending");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let m = json!({"adapter": req.adapter, "externalSessionId": req.external_session_id, "cwd": req.cwd, "at": req.event.occurred_at});
    let _ = write_private(&dir.join(format!("{}.json", req.event.event_id)), m.to_string().as_bytes());
}

fn run_hook(adapter: &str, event_arg: Option<&str>) -> i32 {
    let mut buf = String::new();
    let _ = std::io::stdin().read_to_string(&mut buf);
    let mut input: Value = serde_json::from_str(&buf).unwrap_or(Value::Null);
    // Bazı agent'lar (Copilot CLI) olay adını girdiye koymaz; hook komutundaki `--event` kullanılır.
    if event_name(&input).is_empty()
        && let (Some(e), Some(obj)) = (event_arg, input.as_object_mut())
    {
        obj.insert("hookEventName".into(), Value::String(e.to_owned()));
    }
    let event = event_name(&input);
    let Some(req) = to_request(adapter, &input) else {
        println!("{{}}");
        return 0;
    };
    let home = home_dir();
    let is_stop = req.event.event_type == qa_domain::EventType::TurnCompleted;
    let timeout = std::env::var("QUALITYAGENT_HOOK_TIMEOUT").ok().and_then(|s| s.parse().ok()).unwrap_or(290);

    let resp: Result<EventResponse, String> = runtime(&home).ok_or_else(|| "daemon unavailable".to_string()).and_then(|info| {
        let mut r = agent(Duration::from_secs(timeout))
            .post(&format!("{}/v1/adapter-events", info.base_url()))
            .header("authorization", &format!("Bearer {}", info.token))
            .send_json(&req)
            .map_err(|e| e.to_string())?;
        let status = r.status().as_u16();
        let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        if status >= 300 {
            return Err(format!("HTTP {status}: {text}"));
        }
        serde_json::from_str(&text).map_err(|e| e.to_string())
    });
    match resp {
        Ok(r) => println!("{}", to_output(&event, &r.directive)),
        Err(e) => {
            eprintln!("qa-hook: {e}");
            if is_stop {
                pending_marker(&home, &req);
                println!("{}", json!({"systemMessage": UNAVAILABLE_MESSAGE}));
            } else {
                println!("{{}}");
            }
        }
    }
    0
}

fn hook_cmd(adapter: &str) -> String {
    format!("qa-hook --adapter {adapter}")
}

fn has_qa_hook(v: &Value) -> bool {
    v.to_string().contains("qa-hook")
}

fn install_claude(root: &Path) -> std::io::Result<PathBuf> {
    let p = root.join(".claude/settings.json");
    let mut cfg: Value = std::fs::read_to_string(&p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}));
    let cmd = hook_cmd(CLAUDE_CODE);
    let entry = |matcher: Option<&str>, timeout: u32| {
        let mut e = json!({"hooks": [{"type": "command", "command": cmd, "timeout": timeout}]});
        if let Some(m) = matcher {
            e["matcher"] = json!(m);
        }
        e
    };
    let writes = "Write|Edit|MultiEdit|NotebookEdit";
    for (ev, e) in [
        ("SessionStart", entry(None, 30)),
        ("UserPromptSubmit", entry(None, 30)),
        ("PreToolUse", entry(Some(writes), 30)),
        ("PostToolUse", entry(Some(writes), 30)),
        ("Stop", entry(None, 300)),
    ] {
        let list = cfg["hooks"][ev].as_array().cloned().unwrap_or_default();
        if list.iter().any(has_qa_hook) {
            continue;
        }
        let mut list = list;
        list.push(e);
        cfg["hooks"][ev] = Value::Array(list);
    }
    std::fs::create_dir_all(root.join(".claude"))?;
    std::fs::write(&p, serde_json::to_string_pretty(&cfg).unwrap_or_default() + "\n")?;
    Ok(p)
}

/// Copilot CLI hook biçimi: camelCase olay adları, `bash` komutu ve `timeoutSec`.
/// Copilot CLI yalnızca güvenilen klasörlerde repo hook'larını çalıştırır (`trustedFolders`).
fn install_copilot_cli(root: &Path) -> std::io::Result<PathBuf> {
    let p = root.join(".github/hooks/qualityagent-copilot-cli.json");
    let h = |event: &str, timeout: u32| {
        json!([{"type": "command", "bash": format!("{} --event {event}", hook_cmd(COPILOT_VSCODE)), "timeoutSec": timeout}])
    };
    let cfg = json!({"version": 1, "hooks": {
        "sessionStart": h("sessionStart", 30),
        "agentStop": h("agentStop", 300)
    }});
    std::fs::create_dir_all(root.join(".github/hooks"))?;
    std::fs::write(&p, serde_json::to_string_pretty(&cfg).unwrap_or_default() + "\n")?;
    Ok(p)
}

fn install_copilot(root: &Path) -> std::io::Result<PathBuf> {
    let p = root.join(".github/hooks/qualityagent.json");
    let cmd = hook_cmd(COPILOT_VSCODE);
    let h = |timeout: u32| json!([{"type": "command", "command": cmd, "timeout": timeout}]);
    let cfg = json!({"hooks": {
        "SessionStart": h(30), "UserPromptSubmit": h(30), "PreToolUse": h(30), "PostToolUse": h(30), "Stop": h(300)
    }});
    std::fs::create_dir_all(root.join(".github/hooks"))?;
    std::fs::write(&p, serde_json::to_string_pretty(&cfg).unwrap_or_default() + "\n")?;
    Ok(p)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--version" | "-V"] => {
            println!("qa-hook {}", env!("CARGO_PKG_VERSION"));
            0
        }
        ["install", target, rest @ ..] => {
            let root = rest.first().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
            let r = match *target {
                "claude-code" | "claude" => install_claude(&root),
                "copilot" | "copilot-vscode" | "vscode" => install_copilot(&root),
                "copilot-cli" => install_copilot_cli(&root),
                o => {
                    eprintln!("unknown target {o} (claude-code | copilot | copilot-cli)");
                    std::process::exit(2);
                }
            };
            match r {
                Ok(p) => {
                    println!("installed {}", p.display());
                    0
                }
                Err(e) => {
                    eprintln!("{e}");
                    1
                }
            }
        }
        ["--adapter", a, "--event", e] => run_hook(a, Some(e)),
        ["--adapter", a] => run_hook(a, None),
        [] => run_hook(CLAUDE_CODE, None),
        _ => {
            eprintln!("usage: qa-hook [--adapter claude-code|copilot-vscode] | qa-hook install claude-code|copilot [PATH]");
            2
        }
    };
    std::process::exit(code);
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn install_is_idempotent_and_preserves_existing_hooks() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".claude")).unwrap();
        std::fs::write(
            d.path().join(".claude/settings.json"),
            r#"{"model":"x","hooks":{"Stop":[{"hooks":[{"type":"command","command":"other"}]}]}}"#,
        )
        .unwrap();
        install_claude(d.path()).unwrap();
        install_claude(d.path()).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.path().join(".claude/settings.json")).unwrap()).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"].as_array().unwrap().len(), 2);
        assert_eq!(v["hooks"]["PreToolUse"][0]["matcher"], "Write|Edit|MultiEdit|NotebookEdit");
        let p = install_copilot(d.path()).unwrap();
        assert!(std::fs::read_to_string(p).unwrap().contains("copilot-vscode"));
    }
}
