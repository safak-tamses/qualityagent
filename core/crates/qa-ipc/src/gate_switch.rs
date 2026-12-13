//! Workspace başına Quality Gate anahtarı (VS Code eklentisinin basit arayüzü yazar).
//!
//! Dosya: `<repo>/.qualityagent/gate.json`, ör. `{"enabled": true, "agent": "claude"}`.
//! - Dosya yoksa eski davranış geçerlidir: kurulu hook'lar ve gateway her zaman gate'ten geçer.
//! - `enabled: false` ise hiçbir agent olayı engellenmez (hook'lar ve gateway geçirgen olur).
//! - `agent` verilmişse yalnızca o seçeneğin adapter'ları gate'ten geçer; diğer agent'ların
//!   (kurulu kalmış) hook'ları etkisizdir.
//!
//! Candidate worktree'leri `<repo>/.qualityagent/sessions/<id>/candidate` altında olduğu için
//! dosya, çalışma dizininden yukarı doğru aranır.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SWITCH_FILE: &str = ".qualityagent/gate.json";

/// Arayüzdeki üç seçenek.
pub const AGENT_COPILOT: &str = "copilot";
pub const AGENT_CLAUDE: &str = "claude";
pub const AGENT_LOCAL_LLM: &str = "local-llm";
pub const AGENT_CURSOR: &str = "cursor";
pub const AGENT_ACP: &str = "acp";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GateSwitch {
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

impl GateSwitch {
    /// Bu adapter'ın olayları gate'ten geçmeli mi?
    pub fn gates(&self, adapter: &str) -> bool {
        if !self.enabled {
            return false;
        }
        match self.agent.as_deref() {
            None => true,
            Some(AGENT_COPILOT) => adapter.starts_with("copilot"),
            Some(AGENT_CLAUDE) => adapter == "claude-code",
            Some(AGENT_LOCAL_LLM) => adapter == "llm-gateway",
            Some(AGENT_CURSOR) => adapter == "cursor",
            Some(AGENT_ACP) => adapter == "acp",
            // Bilinmeyen seçenek: güvenli taraf, gate açık.
            Some(_) => true,
        }
    }
}

/// `cwd`'den yukarı doğru ilk anahtar dosyasını bulur.
pub fn find_switch_file(cwd: &Path) -> Option<PathBuf> {
    cwd.ancestors().map(|a| a.join(SWITCH_FILE)).find(|p| p.is_file())
}

/// Anahtarı okur. Dosya yok ya da okunamıyorsa `None` (eski davranış: gate açık).
pub fn read_switch(cwd: &Path) -> Option<GateSwitch> {
    let p = find_switch_file(cwd)?;
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// `adapter`'ın `cwd`'deki olayları gate'ten geçmeli mi? Anahtar yoksa evet.
pub fn gate_applies(cwd: &Path, adapter: &str) -> bool {
    read_switch(cwd).is_none_or(|s| s.gates(adapter))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn write(root: &Path, v: &str) {
        std::fs::create_dir_all(root.join(".qualityagent")).unwrap();
        std::fs::write(root.join(SWITCH_FILE), v).unwrap();
    }

    #[test]
    fn no_switch_file_keeps_the_gate_on() {
        let d = tempfile::tempdir().unwrap();
        assert!(gate_applies(d.path(), "claude-code"));
    }

    #[test]
    fn off_switch_lets_every_agent_through() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), r#"{"enabled":false,"agent":"claude"}"#);
        for a in ["claude-code", "copilot-vscode", "copilot-cli", "llm-gateway"] {
            assert!(!gate_applies(d.path(), a), "{a}");
        }
    }

    #[test]
    fn on_switch_gates_only_the_selected_agent() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), r#"{"enabled":true,"agent":"copilot"}"#);
        assert!(gate_applies(d.path(), "copilot-vscode"));
        assert!(gate_applies(d.path(), "copilot-cli"));
        assert!(!gate_applies(d.path(), "claude-code"));
        assert!(!gate_applies(d.path(), "llm-gateway"));
        write(d.path(), r#"{"enabled":true,"agent":"local-llm"}"#);
        assert!(gate_applies(d.path(), "llm-gateway"));
        assert!(!gate_applies(d.path(), "copilot-vscode"));
    }

    #[test]
    fn candidate_worktree_finds_the_repo_switch() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), r#"{"enabled":false}"#);
        let cand = d.path().join(".qualityagent/sessions/qs_1/candidate/src");
        std::fs::create_dir_all(&cand).unwrap();
        assert!(!gate_applies(&cand, "claude-code"));
    }

    #[test]
    fn unreadable_switch_falls_back_to_gate_on() {
        let d = tempfile::tempdir().unwrap();
        write(d.path(), "not json");
        assert!(gate_applies(d.path(), "claude-code"));
    }
}
