use crate::ui::app::{App, AppAction};
use crate::ui::modal::{Modal, ModalAction};

impl App {
    pub fn dispatch_modal_action(&mut self, action: ModalAction) -> Option<Option<AppAction>> {
        match action {
            ModalAction::Close => Some(None),
            ModalAction::ApproveDanger => {
                self.modals.pop();
                let session_id = self.active_session_id().clone();
                let queued = {
                    let tab = self.active_tab_mut();
                    tab.pending_danger = None;
                    tab.status_text = String::from("Command approved");
                    std::mem::take(&mut tab.suspended_events)
                };
                self.dirty = true;
                for ev in queued {
                    let envelope = crate::protocol::SessionEnvelope {
                        session_id: session_id.clone(),
                        event: crate::protocol::EngineEvent::Stream(Box::new(ev)),
                    };
                    self.handle_engine_envelope(envelope);
                }
                Some(None)
            }
            ModalAction::RejectDanger => {
                self.modals.pop();
                let tab = self.active_tab_mut();
                let danger = tab.pending_danger.take();
                if let Some(d) = danger {
                    tab.cache.upsert_tool_call(
                        d.step_index,
                        &d.tool_name,
                        crate::protocol::StepState::Error,
                        None,
                        Some("Execution rejected by operator"),
                    );
                    tab.cache.push_error(&format!(
                        "Security Guardian blocked destructive command: {}",
                        d.command
                    ));
                }
                tab.cache.consolidate_active_turn_with_meta(None, None);
                tab.transition_turn(crate::ui::tab::TurnEvent::InterruptRequested);
                tab.status_text = String::from("Blocked destructive command");
                self.dirty = true;
                Some(Some(AppAction::Interrupt))
            }
            ModalAction::SelectModelEffort { model, effort } => {
                if self.active_tab().is_compacting() {
                    self.modals.pop();
                    let msg = "Session operation already in progress.";
                    let tab = self.active_tab_mut();
                    tab.cache.push_notice(msg);
                    self.dirty = true;
                    return Some(None);
                }
                let backend = match self.modals.top() {
                    Some(Modal::ModelEffort(modal)) => modal.backend,
                    _ => self.user_config.backend,
                };
                self.modals.pop();
                self.active_tab_mut().status_text = format!(
                    "Model: {} ({}) · {}",
                    crate::ui::labels::model_display_name(&model),
                    effort,
                    backend.as_str()
                );
                self.user_config.backend = backend;
                self.user_config.model = model.clone();
                self.user_config.effort = effort.clone();
                let config_to_save = self.user_config.clone();
                if let Ok(rt) = tokio::runtime::Handle::try_current() {
                    rt.spawn_blocking(move || {
                        let _ = crate::infra::config_store::save(&config_to_save);
                    });
                } else {
                    let _ = crate::infra::config_store::save(&config_to_save);
                }
                Some(Some(AppAction::RespawnSession {
                    conversation_id: None,
                    model: Some(model),
                    effort: Some(effort),
                    mode: None,
                }))
            }
            ModalAction::Respawn {
                conversation_id,
                model,
                effort,
                mode,
            } => {
                self.modals.pop();
                if self.active_tab().is_compacting() {
                    let msg = "Session operation already in progress.";
                    self.active_tab_mut().cache.push_notice(msg);
                    self.dirty = true;
                    return Some(None);
                }
                if conversation_id.is_none() {
                    if let Some(ref m) = mode {
                        let tab = self.active_tab_mut();
                        tab.status_text = format!("Mode: {} · {}", m, tab.backend.as_str());
                        self.dirty = true;
                    }
                }
                Some(Some(AppAction::RespawnSession {
                    conversation_id,
                    model,
                    effort,
                    mode,
                }))
            }
            ModalAction::SwitchTab(idx) => {
                self.modals.pop();
                Some(Some(AppAction::SwitchTab(idx)))
            }
            ModalAction::DeleteSession { conversation_id } => {
                if !self.open_tab_conversation_ids().contains(&conversation_id) {
                    self.history.delete_session(&conversation_id);
                    self.active_tab_mut().status_text =
                        format!("Deleted session {}", conversation_id);
                } else {
                    let preserved_query = match self.modals.top() {
                        Some(Modal::Select(select)) => {
                            let q = select.query.clone();
                            self.modals.pop();
                            Some(q)
                        }
                        _ => None,
                    };
                    if let Some(q) = preserved_query {
                        self.open_resume_modal(if q.is_empty() { None } else { Some(q.as_str()) });
                    }
                    self.active_tab_mut().status_text =
                        format!("Cannot delete open session {}", conversation_id);
                }
                self.dirty = true;
                Some(None)
            }
            ModalAction::ExecuteCommand(cmd) => {
                self.modals.pop();
                self.dispatch_command_id(&cmd, None)
            }
            ModalAction::None => None,
        }
    }
}
