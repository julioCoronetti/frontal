mod modals;
mod resume;

use crate::ui::app::{App, AppAction};
use crate::ui::modal::{Modal, ModelEffortModal};

impl App {
    pub fn is_turn_active(&self) -> bool {
        let tab = self.active_tab();
        tab.is_waiting_for_response()
            || tab.cache.has_unconsolidated_blocks()
            || self
                .session_manager
                .get_metadata(self.active_session_id())
                .map(|m| m.status == crate::session::SessionStatus::RunningTurn)
                .unwrap_or(false)
    }

    pub(crate) fn clear_active_tab(&mut self) {
        self.modals.remove_danger_modal();
        let tab = self.active_tab_mut();
        tab.cache.clear();
        tab.persisted_block_id = 0;
        tab.viewport.clear_selection();
        tab.viewport.scroll_to_bottom();
        tab.last_turn_usage = None;
        tab.accumulated_usage = crate::protocol::TokenUsage::default();
        tab.in_flight_usage = None;
        tab.served_model = None;
        tab.context_window_hint = None;
        tab.steps_seen = 0;
        tab.last_step_index = None;
        tab.turns_completed = 0;
        tab.last_turn_duration_seconds = None;
        tab.queued_prompts.clear();
        tab.title = String::from("New session");
        tab.custom_title = false;
        tab.title_source = crate::infra::history::TitleSource::Default;
        tab.transition_turn(crate::ui::tab::TurnEvent::RespawnReset);
        tab.status_text = String::from("Cleared");
        self.dirty = true;
    }

    pub(crate) fn prepare_clear_session(
        &mut self,
    ) -> (
        crate::ui::app::RespawnPlan,
        crate::ui::app::respawn_io::RespawnIoInput,
    ) {
        self.prepare_respawn_inner(None, None, None, None, true)
    }

    pub async fn clear_active_session(
        &mut self,
    ) -> Result<crate::protocol::SessionId, crate::transport::EngineError> {
        self.clear_active_tab();
        let (plan, io_input) = self.prepare_clear_session();
        let outcome = crate::ui::app::run_respawn_io(io_input).await;
        self.apply_respawn_outcome(plan, outcome)?
            .ok_or(crate::transport::EngineError::ProcessNotRunning)
    }

    pub(crate) fn request_new_tab(&mut self) -> Option<Option<AppAction>> {
        let sid = self.active_session_id().clone();
        self.sync_session_to_history(&sid);
        self.active_tab_mut().status_text = String::from("New tab");
        self.dirty = true;
        Some(Some(AppAction::NewTab))
    }

    pub(crate) fn open_usage_modal(&mut self) {
        let tab = self.active_tab();
        let allow_network = !self.history.is_in_memory();
        let allow_stats_cli =
            crate::infra::backends::BackendRegistry::allow_stats_cli(tab.backend, allow_network);
        let modal = crate::ui::modal::UsageModal::load_for_backend(
            tab.backend,
            self.usage_service.clone(),
            &self.active_model_name(),
            tab.last_turn_usage,
            tab.accumulated_usage,
            allow_network,
            allow_stats_cli,
        );
        self.modals.push(Modal::Usage(Box::new(modal)));
        self.dirty = true;
    }

    pub(crate) fn open_model_modal(&mut self, query: Option<&str>) {
        let default_backend = crate::config::BackendKind::default();
        let mut modal =
            ModelEffortModal::with_models(self.models_for_backend(default_backend).to_vec());
        for (&backend, models) in &self.backend_models {
            if backend != default_backend {
                modal.set_backend_models(backend, models.clone());
            }
        }
        let mut modal = modal.with_initial_selection(
            Some(self.active_model_name()),
            Some(self.active_effort_name()),
        );
        if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
            modal.set_query(q);
        }
        self.modals.push(Modal::ModelEffort(modal));
        self.request_model_discovery_if_incomplete();
        self.request_model_catalog_retry_if_needed();
        self.dirty = true;
    }

    pub(crate) fn dispatch_command_id(
        &mut self,
        id: &str,
        arg: Option<&str>,
    ) -> Option<Option<AppAction>> {
        match id {
            "quit" => {
                self.should_quit = true;
                Some(Some(AppAction::Quit))
            }
            "clear" => {
                self.clear_active_tab();
                Some(Some(AppAction::ClearSession))
            }
            "new_tab" => self.request_new_tab(),
            "close_tab" => Some(Some(AppAction::CloseTab(self.active_tab_index))),
            "toggle_sidebar" => {
                self.sidebar_visible = !self.sidebar_visible;
                self.dirty = true;
                Some(None)
            }
            "view_usage" => {
                self.open_usage_modal();
                Some(None)
            }
            "compact_session" => self.request_compact_session(),
            "select_model" => {
                self.open_model_modal(arg);
                Some(None)
            }
            "select_mode" => {
                let raw_arg = arg.unwrap_or("").trim();
                if raw_arg.is_empty() {
                    self.open_mode_modal(None);
                    return Some(None);
                }
                let backend = self.active_tab().backend;
                if self.active_tab().is_compacting() {
                    let msg = "Session operation already in progress.";
                    self.active_tab_mut().cache.push_notice(msg);
                    self.dirty = true;
                    return Some(None);
                }
                if let Some(canonical) = crate::config::BackendKind::normalize_mode(raw_arg)
                    .filter(|mode| backend.supports_mode(mode))
                {
                    self.active_tab_mut().status_text =
                        format!("Mode: {} · {}", canonical, backend.as_str());
                    self.dirty = true;
                    Some(Some(AppAction::RespawnSession {
                        conversation_id: None,
                        model: None,
                        effort: None,
                        mode: Some(canonical.to_string()),
                    }))
                } else {
                    let supported: Vec<&str> = backend
                        .supported_modes()
                        .iter()
                        .map(|(mode_id, _)| *mode_id)
                        .collect();
                    let msg = format!(
                        "Unsupported mode '{}' for {} (supported: {})",
                        raw_arg,
                        backend.as_str(),
                        supported.join(", ")
                    );
                    let tab = self.active_tab_mut();
                    tab.cache.push_user_message(&format!("/mode {}", raw_arg));
                    tab.cache.push_error(&msg);
                    tab.status_text = msg;
                    self.dirty = true;
                    Some(None)
                }
            }
            "resume_session" => {
                let query = arg.map(str::trim).filter(|q| !q.is_empty());
                self.open_resume_modal(query);
                Some(None)
            }
            "rename_session" => match arg {
                None => {
                    self.active_tab_mut().editor.insert_str("/rename ");
                    self.dirty = true;
                    Some(None)
                }
                Some(raw_title) => {
                    let new_title = raw_title.trim();
                    if new_title.is_empty() {
                        self.active_tab_mut().status_text = String::from("Usage: /rename <title>");
                        self.dirty = true;
                        return Some(None);
                    }
                    let sid = self.active_session_id().clone();
                    {
                        let tab = self.active_tab_mut();
                        tab.title = new_title.to_string();
                        tab.custom_title = true;
                        tab.title_source = crate::infra::history::TitleSource::Custom;
                    }
                    self.sync_session_to_history(&sid);
                    self.history.rename_session_with_source(
                        sid.as_str(),
                        new_title,
                        crate::infra::history::TitleSource::Custom,
                    );
                    if let Some(conv_id) = self
                        .session_manager
                        .get_metadata(&sid)
                        .and_then(|m| m.conversation_id.clone())
                    {
                        self.history.rename_session_with_source(
                            &conv_id,
                            new_title,
                            crate::infra::history::TitleSource::Custom,
                        );
                        self.history.rename_agent_title(&conv_id, new_title);
                    }
                    self.active_tab_mut().status_text =
                        format!("Session renamed to: {}", new_title);
                    self.dirty = true;
                    Some(None)
                }
            },
            "help" => {
                let cmds = crate::ui::commands_registry::CommandRegistry::help_command_list();
                let tab = self.active_tab_mut();
                tab.cache.push_user_message("/help");
                tab.cache.push_notice(&format!(
                    "Frontal v{} - Available local commands: {}",
                    env!("CARGO_PKG_VERSION"),
                    cmds
                ));
                tab.status_text = String::from("Ready");
                self.dirty = true;
                Some(None)
            }
            _ => Some(None),
        }
    }

    pub(crate) fn execute_local_command(&mut self, trimmed: &str) -> Option<Option<AppAction>> {
        if !trimmed.starts_with('/') {
            return None;
        }
        let (cmd_name, rest) = match trimmed.split_once(char::is_whitespace) {
            Some((cmd, tail)) => (cmd, tail.trim()),
            None => (trimmed, ""),
        };
        if let Some(def) = crate::ui::commands_registry::CommandRegistry::find_by_slash(cmd_name) {
            if !def.allows_args && !rest.is_empty() {
                let tab = self.active_tab_mut();
                tab.cache.push_user_message(trimmed);
                tab.cache
                    .push_error(&format!("Unknown command: {}", cmd_name));
                tab.status_text = format!("Unknown command: {}", cmd_name);
                self.dirty = true;
                return Some(None);
            }
            return self.dispatch_command_id(def.id, Some(rest));
        }
        let tab = self.active_tab_mut();
        tab.cache.push_user_message(trimmed);
        tab.cache
            .push_error(&format!("Unknown command: {}", cmd_name));
        tab.status_text = format!("Unknown command: {}", cmd_name);
        self.dirty = true;
        Some(None)
    }

    pub(crate) fn open_mode_modal(&mut self, query: Option<&str>) {
        let current_mode = self.active_mode_name();
        let supported = self.active_tab().backend.supported_modes();
        let items = supported
            .iter()
            .map(|(mode_id, desc)| {
                let mut item = crate::ui::modal::SelectItem::new(
                    *mode_id,
                    *mode_id,
                    crate::ui::modal::ModalAction::Respawn {
                        conversation_id: None,
                        model: None,
                        effort: None,
                        mode: Some((*mode_id).to_string()),
                    },
                )
                .with_description(*desc);
                if mode_id.eq_ignore_ascii_case(&current_mode) {
                    item = item.with_badge("active");
                }
                item
            })
            .collect();
        let mut select = crate::ui::modal::DialogSelect::new("Select Execution Mode", items);
        if let Some(pos) = supported
            .iter()
            .position(|(mode_id, _)| mode_id.eq_ignore_ascii_case(&current_mode))
        {
            select.selected_idx = pos;
        }
        if let Some(q) = query.map(str::trim).filter(|q| !q.is_empty()) {
            select.query = q.to_string();
        }
        self.modals.push(Modal::Select(select));
        self.dirty = true;
    }
}
