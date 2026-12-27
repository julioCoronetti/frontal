use crate::core::backend::CompactPolicy;
use crate::protocol::SessionId;
use crate::transport::EngineError;
use crate::ui::app::respawn::RespawnPlan;
use crate::ui::app::respawn_io::{run_respawn_io, RespawnIoInput};
use crate::ui::app::{App, AppAction};

impl App {
    pub(crate) fn request_compact_session(&mut self) -> Option<Option<AppAction>> {
        let backend = self.active_tab().backend;
        match backend.descriptor().compact_policy {
            CompactPolicy::AutoManaged(notice) => {
                let tab = self.active_tab_mut();
                tab.cache.push_user_message("/compact");
                tab.cache.push_notice(notice);
                tab.status_text = notice.to_string();
                self.dirty = true;
                return Some(None);
            }
            CompactPolicy::ManualRespawn => {}
        }

        if self.is_turn_active() {
            let msg = "Cannot compact while a turn is active.";
            let tab = self.active_tab_mut();
            tab.cache.push_user_message("/compact");
            tab.cache.push_notice(msg);
            tab.status_text = msg.to_string();
            self.dirty = true;
            return Some(None);
        }

        if self.active_tab().pending_spawn_op.is_some() {
            let msg = "Session operation already in progress.";
            let tab = self.active_tab_mut();
            tab.cache.push_user_message("/compact");
            tab.cache.push_notice(msg);
            tab.status_text = msg.to_string();
            self.dirty = true;
            return Some(None);
        }

        let sid = self.active_session_id().clone();
        let conv_id = self
            .session_manager
            .get_metadata(&sid)
            .and_then(|m| m.conversation_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);

        if conv_id.is_none() {
            let msg = "No active conversation to compact.";
            let tab = self.active_tab_mut();
            tab.cache.push_user_message("/compact");
            tab.cache.push_notice(msg);
            tab.status_text = msg.to_string();
            self.dirty = true;
            return Some(None);
        }

        let tab = self.active_tab_mut();
        tab.cache.push_user_message("/compact");
        tab.status_text = String::from("Compacting conversation context...");
        self.dirty = true;
        Some(Some(AppAction::CompactSession))
    }

    pub(crate) fn prepare_compact(&mut self) -> Option<(RespawnPlan, RespawnIoInput)> {
        let sid = self.active_session_id().clone();
        let conv_id = self
            .session_manager
            .get_metadata(&sid)
            .and_then(|m| m.conversation_id.as_deref())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string)?;

        let (mut plan, mut io_input) =
            self.prepare_respawn(Some(conv_id.clone()), None, None, None);
        plan.requested_backend = None;
        io_input.pre_spawn_compact = Some(conv_id);
        io_input.should_hydrate = false;
        self.active_tab_mut().status_text = String::from("Compacting conversation context...");
        self.dirty = true;
        Some((plan, io_input))
    }

    pub(crate) fn apply_compact_result(
        &mut self,
        tab_idx: usize,
        compact_result: Option<Result<String, String>>,
        new_id: &SessionId,
        all_warnings: &[String],
    ) {
        match compact_result {
            Some(Ok(summary)) => {
                self.tabs[tab_idx].cache.push_notice(&summary);
                self.tabs[tab_idx].status_text = if all_warnings.is_empty() {
                    String::from("Context compacted")
                } else {
                    format!("Context compacted ({})", all_warnings.join("; "))
                };
            }
            Some(Err(err)) => {
                self.tabs[tab_idx].cache.push_error(&err);
                self.tabs[tab_idx].status_text = if all_warnings.is_empty() {
                    format!("Compact failed (session reconnected): {}", err)
                } else {
                    format!(
                        "Compact failed (session reconnected): {} ({})",
                        err,
                        all_warnings.join("; ")
                    )
                };
            }
            None => {
                self.tabs[tab_idx].status_text = if all_warnings.is_empty() {
                    format!("Respawned session: {}", new_id)
                } else {
                    format!(
                        "Respawned session: {} ({})",
                        new_id,
                        all_warnings.join("; ")
                    )
                };
            }
        }
    }

    pub async fn compact_active_session(&mut self) -> Result<Option<SessionId>, EngineError> {
        let Some((plan, io_input)) = self.prepare_compact() else {
            return Ok(None);
        };
        let outcome = run_respawn_io(io_input).await;
        self.apply_respawn_outcome(plan, outcome)
    }
}
