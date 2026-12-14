//! Adapter olaylarının işlenmesi (Integration Gateway, platform §4.1).

use crate::validate::Trigger;
use crate::{Orchestrator, OrchestratorError, Result, adapters};
use qa_domain::*;
use qa_ipc::{AdapterEventRequest, CreateSessionRequest, Directive, EventResponse};
use qa_session::SessionMachine;
use qa_workspace::Git;
use std::collections::BTreeSet;
use std::path::Path;

const KV_TOUCHED: &str = "touched";
pub(crate) const KV_DIRTY: &str = "dirtyBuffers";
pub(crate) const KV_USER_EDITED: &str = "userEdited";
const KV_ADAPTER_VERIFIED: &str = "adapterVerified";

fn allow() -> Directive {
    Directive::Allow { message: None }
}

fn str_list(v: &serde_json::Value, key: &str) -> Vec<String> {
    v.get(key).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_owned)).collect()).unwrap_or_default()
}

impl Orchestrator {
    /// Olayın ait olduğu oturumu bulur; yoksa açar. Kesintiye uğramış oturumlar
    /// devam ettirilir ki doğrulanmamış değişiklikler yeni bir snapshot'a "kullanıcı
    /// değişikliği" olarak karışmasın.
    fn resolve_session(&self, req: &AdapterEventRequest) -> Result<QualitySession> {
        let resumable = |s: &QualitySession| !s.state.is_terminal() || s.state == SessionState::Interrupted;
        if let Some(id) = &req.event.session_id
            && let Some(s) = self.store().get_session(id)?
        {
            return Ok(s);
        }
        if let Some(ext) = &req.external_session_id
            && let Some(s) = self.store().find_by_external(&req.adapter, ext)?
            && resumable(&s)
        {
            return Ok(s);
        }
        let top = Git::new(&req.cwd).toplevel()?;
        if let Some(mut s) = self.store().find_by_candidate_root(&qa_workspace::path_key(&top))?
            && resumable(&s)
            && (s.agent.adapter == req.adapter || s.agent.external_session_id.is_none())
        {
            if s.agent.external_session_id.is_none() && req.external_session_id.is_some() {
                s.agent.external_session_id = req.external_session_id.clone().map(ExternalSessionId);
                self.save(&s)?;
            }
            return Ok(s);
        }
        let view = self.create_session(&CreateSessionRequest {
            path: req.cwd.clone(),
            adapter: req.adapter.clone(),
            external_session_id: req.external_session_id.clone(),
            isolation: None,
            prompt_hash: None,
        })?;
        Ok(view.session)
    }

    pub async fn handle_event(&self, mut req: AdapterEventRequest) -> Result<EventResponse> {
        // Quality Gate anahtarı (VS Code eklentisi): kapalıysa ya da başka bir agent seçiliyse
        // olay gate'e girmez; oturum açılmaz, agent'ın işi engellenmez.
        if !qa_ipc::gate_switch::gate_applies(Path::new(&req.cwd), &req.adapter) {
            return Ok(EventResponse { session_id: None, directive: allow(), decision: None, task: None, state: None, context: None });
        }
        let s = self.resolve_session(&req)?;
        req.event.session_id = Some(s.id.clone());
        let fresh = self.store().record_event(&req.event)?;
        if !fresh {
            // Aynı event tekrar teslim edildi: ikinci bir analiz başlatma (MVP §12).
            let latest = self.store().latest_decision(&s.id)?;
            return Ok(EventResponse {
                session_id: Some(s.id.clone()),
                directive: allow(),
                decision: latest,
                task: None,
                state: Some(s.state),
                context: None,
            });
        }
        let p = &req.event.payload;
        match req.event.event_type {
            EventType::PromptSubmitted => {
                let mut s = s;
                if let Some(h) = p.get("promptHash").and_then(|x| x.as_str()) {
                    s.prompt_hash = Some(h.to_owned());
                }
                let first = s.state == SessionState::Created;
                if first {
                    s.transition(SessionState::Active)?;
                }
                self.save(&s)?;
                let mut r = self.respond(&s, allow());
                if first {
                    r.context = self.prompt_guidance(&s);
                }
                Ok(r)
            }
            EventType::ToolPre => {
                // Worktree izolasyonunda candidate dışına yazma engellenir (platform §15.1).
                let writes = str_list(p, "writes");
                if s.isolation == IsolationStrategy::Worktree {
                    let root = Path::new(&s.candidate_root);
                    if let Some(bad) = writes.iter().find(|w| {
                        let wp = Path::new(w);
                        wp.is_absolute() && !wp.starts_with(root)
                    }) {
                        return Ok(self.respond(
                            &s,
                            Directive::Deny {
                                reason: format!(
                                    "QualityAgent: writes are restricted to the candidate workspace {}; refusing to write {}",
                                    s.candidate_root, bad
                                ),
                            },
                        ));
                    }
                }
                Ok(self.respond(&s, allow()))
            }
            EventType::ToolPost => {
                let mut touched: BTreeSet<String> = self.store().get_kv(&s.id, KV_TOUCHED)?.unwrap_or_default();
                touched.extend(str_list(p, "files"));
                self.store().put_kv(&s.id, KV_TOUCHED, &touched)?;
                Ok(self.respond(&s, allow()))
            }
            EventType::FileChanged => {
                // IDE eklentisi: kaydedilmemiş buffer'lar ve kullanıcının elle yaptığı düzenlemeler.
                if p.get("dirty").is_some() {
                    self.store().put_kv(&s.id, KV_DIRTY, &str_list(p, "dirty"))?;
                }
                let edited = str_list(p, "userEdited");
                if !edited.is_empty() {
                    let mut all: BTreeSet<String> = self.store().get_kv(&s.id, KV_USER_EDITED)?.unwrap_or_default();
                    all.extend(edited);
                    self.store().put_kv(&s.id, KV_USER_EDITED, &all)?;
                }
                Ok(self.respond(&s, allow()))
            }
            EventType::TurnCompleted => {
                if req.stop_hook_active && req.adapter == adapters::COPILOT_VSCODE {
                    // Stop → block → yeni tur zinciri bu kurulumda gözlendi (MVP §9.2 capability testi).
                    let global = SessionId::from("global");
                    self.store().put_kv(&global, &format!("{KV_ADAPTER_VERIFIED}:{}", req.adapter), &true)?;
                }
                self.validate(&s.id, Trigger::TurnCompleted).await
            }
            EventType::ManualValidate => self.validate(&s.id, Trigger::Manual).await,
            EventType::UserCancelled => {
                let v = self.cancel(&s.id)?;
                Ok(self.respond(&v.session, allow()))
            }
            _ => Ok(self.respond(&s, allow())),
        }
    }

    pub(crate) fn respond(&self, s: &QualitySession, directive: Directive) -> EventResponse {
        EventResponse { session_id: Some(s.id.clone()), directive, decision: None, task: None, state: Some(s.state), context: None }
    }

    /// Doğrulanmış (Stop→block→yeni tur gözlenmiş) adapter'lar.
    pub fn adapter_verified(&self, adapter: &str) -> bool {
        let global = SessionId::from("global");
        self.store().get_kv::<bool>(&global, &format!("{KV_ADAPTER_VERIFIED}:{adapter}")).ok().flatten().unwrap_or(false)
    }
}

impl From<serde_json::Error> for OrchestratorError {
    fn from(e: serde_json::Error) -> Self {
        OrchestratorError::Config(e.to_string())
    }
}
