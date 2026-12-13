//! Adapter kataloğu: her coding agent entegrasyonunun bildirdiği yetenekler
//! (platform §8.7, MVP §9.6). Yeni bir agent eklemek = buraya bir kayıt +
//! olaylarını `EventEnvelope`'a çeviren bir adapter.

use qa_domain::{AdapterCapabilities, AdapterDescriptor, IsolationStrategy, Tri};

pub const CLAUDE_CODE: &str = "claude-code";
pub const COPILOT_VSCODE: &str = "copilot-vscode";
pub const COPILOT_CLI: &str = "copilot-cli";
pub const LLM_GATEWAY: &str = "llm-gateway";
pub const MANAGED_RUNTIME: &str = "managed-runtime";
pub const IDE_MANUAL: &str = "ide-manual";
/// Cursor agent hook'ları (`.cursor/hooks.json`). Sözleşme Cursor'ın resmî belgesine karşı
/// doğrulanmadı; bkz. docs/integrations.md.
pub const CURSOR: &str = "cursor";
/// Agent Client Protocol proxy'si (`qualityagent acp`).
pub const ACP: &str = "acp";
/// Agent SDK ile entegre edilmiş özel agent'lar (`sdk/python`, `sdk/typescript`).
pub const AGENT_SDK: &str = "agent-sdk";

pub fn known_adapters() -> Vec<AdapterDescriptor> {
    [CLAUDE_CODE, COPILOT_VSCODE, COPILOT_CLI, CURSOR, ACP, AGENT_SDK, LLM_GATEWAY, MANAGED_RUNTIME, IDE_MANUAL]
        .iter()
        .map(|a| descriptor(a))
        .collect()
}

/// Adapter'ın yetenekleri. `candidate_workspace_routing`, agent'ın ayrı bir
/// dizinde çalıştırılıp çalıştırılamayacağını belirtir; gerçek izolasyon ayrıca
/// oturumun stratejisine bağlıdır (bkz. `qa_policy::resolve_mode`).
pub fn descriptor(adapter: &str) -> AdapterDescriptor {
    use Tri::*;
    let caps = |s, p, pre, post, stop, route, fb, perm| AdapterCapabilities {
        session_events: s,
        prompt_events: p,
        pre_tool_interception: pre,
        post_tool_events: post,
        stop_interception: stop,
        candidate_workspace_routing: route,
        same_session_feedback: fb,
        tool_permission_control: perm,
        reliable_cancellation: Unknown,
    };
    let (surface, capabilities) = match adapter {
        // Claude Code hook'ları: Stop → decision:block + reason; cwd ile worktree'de başlatılabilir.
        CLAUDE_CODE => ("cli", caps(True, True, True, True, True, True, True, True)),
        // VS Code agent hooks (Preview): Stop block destekli; Copilot açık workspace'e yazar.
        COPILOT_VSCODE => ("vscode", caps(True, True, True, True, True, False, True, True)),
        // Copilot CLI hook'ları (agentStop, sessionStart): aynı Stop/block sözleşmesi, terminal yüzeyi.
        COPILOT_CLI => ("cli", caps(True, False, False, False, True, False, True, False)),
        // Cursor hook'ları: beforeSubmitPrompt, afterFileEdit, stop (followup_message ile aynı sohbete
        // geri bildirim). Açık workspace'e yazar ve araç izni verilemez: en fazla Assisted.
        CURSOR => ("vscode", caps(True, True, False, True, True, False, True, False)),
        // ACP proxy'si: prompt ve dosya yazma (fs/write_text_file) görülür; tur sonu yanıtı bekletilir ve
        // bulgular aynı oturuma yeni bir prompt olarak gönderilir. Agent açık workspace'e yazar.
        ACP => ("any", caps(True, True, False, True, True, False, True, False)),
        // Agent SDK: agent kendi döngüsünde gate'i çağırır; araç öncesi olay da gönderilebilir.
        AGENT_SDK => ("any", caps(True, True, True, True, True, False, True, False)),
        // OpenAI-compatible gateway: oturum heuristik, final cevap bekletilir, mesaj enjekte edilir.
        LLM_GATEWAY => ("any", caps(True, False, False, False, True, False, True, False)),
        MANAGED_RUNTIME => ("vscode", caps(True, True, True, True, True, True, True, True)),
        // IDE'den elle "Doğrula" komutu: agent lifecycle'ı yok.
        _ => ("vscode", caps(False, False, False, False, False, False, False, False)),
    };
    AdapterDescriptor { adapter: adapter.to_owned(), surface: surface.into(), capabilities }
}

/// Oturum açıkça belirtilmediğinde izolasyon stratejisi: agent bir QualityAgent
/// candidate worktree'sinde çalışıyorsa Worktree, değilse SnapshotRevert.
pub fn default_isolation(adapter: &str, cwd_is_candidate: bool) -> IsolationStrategy {
    match adapter {
        MANAGED_RUNTIME => IsolationStrategy::Worktree,
        _ if cwd_is_candidate => IsolationStrategy::Worktree,
        _ => IsolationStrategy::SnapshotRevert,
    }
}
