use crate::config::BackendKind;
use crate::infra::session::{SessionMetadata, SessionStatus};
use crate::protocol::SessionId;
use crate::transport::{EngineConfig, EngineError};
use crate::ui::app::respawn_io::{run_respawn_io, RespawnIoInput, RespawnIoResult};
use crate::ui::app::App;
use crate::ui::history::HydratedSession;
use crate::ui::tab::{OpToken, TurnEvent};

pub(crate) struct RespawnPlan {
    pub token: OpToken,
    pub old_id: SessionId,
    pub was_replay: bool,
    pub target_backend: BackendKind,
    pub requested_backend: Option<BackendKind>,
    pub is_different_conv: bool,
    pub model_changed: bool,
    pub final_conv_id: Option<String>,
    pub final_mode: Option<String>,
    pub is_explicit_config_change: bool,
    pub shares_active_conv: bool,
    pub prev_meta: Option<SessionMetadata>,
    pub dormant_config: Option<EngineConfig>,
    pub warnings: Vec<String>,
}

impl App {
    pub(crate) fn prepare_respawn(
        &mut self,
        conversation_id: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
    ) -> (RespawnPlan, RespawnIoInput) {
        self.prepare_respawn_inner(conversation_id, model, effort, mode, false)
    }

    pub(crate) fn prepare_respawn_inner(
        &mut self,
        conversation_id: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
        force_new_conv: bool,
    ) -> (RespawnPlan, RespawnIoInput) {
        let tab_idx = self.active_tab_index;
        let token = self.tabs[tab_idx].bump_generation();
        let old_id = self.active_session_id().clone();
        let was_replay = self.session_manager.is_replay_session(&old_id);
        let base_engine_config = self.session_manager.get_engine_config(&old_id);
        let model = model
            .map(|value| crate::config::sanitize_model_id(&value))
            .filter(|value| !value.is_empty());
        let (prev_conv_id, prev_model, prev_effort, prev_mode) = {
            let meta = self.session_manager.get_metadata(&old_id);
            (
                meta.and_then(|m| m.conversation_id.clone()),
                meta.and_then(|m| m.model.clone())
                    .map(|value| crate::config::sanitize_model_id(&value))
                    .filter(|value| !value.is_empty()),
                meta.and_then(|m| m.effort.clone()),
                meta.and_then(|m| m.mode.clone()),
            )
        };
        let prev_backend = base_engine_config
            .as_ref()
            .map(|config| config.backend)
            .unwrap_or(self.tabs[tab_idx].backend);
        let requested_backend = conversation_id.as_deref().map(|id| {
            let snap = self.history.snapshot();
            snap.sessions
                .iter()
                .chain(snap.agent_sessions.iter())
                .find(|s| s.conversation_id.as_deref() == Some(id))
                .and_then(|s| s.backend)
                .unwrap_or_else(|| crate::infra::history::infer_backend(Some(id), None))
        });
        let is_explicit_config_change =
            conversation_id.is_none() && (model.is_some() || effort.is_some() || mode.is_some());
        let target_backend = requested_backend.unwrap_or_else(|| {
            if model.is_some() {
                self.user_config.backend
            } else {
                prev_backend
            }
        });
        let backend_changed = target_backend != prev_backend;
        let final_conv_id = if force_new_conv {
            None
        } else {
            match conversation_id {
                Some(id) => Some(id),
                None if backend_changed => None,
                None => prev_conv_id
                    .clone()
                    .filter(|id| backend_compatible(target_backend, id)),
            }
        };
        let is_different_conv = force_new_conv
            || backend_changed
            || match (&final_conv_id, &prev_conv_id) {
                (Some(a), Some(b)) => a != b,
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };
        let should_hydrate =
            !force_new_conv && (is_different_conv || self.tabs[tab_idx].cache.is_empty());
        let model_changed = !is_different_conv
            && model
                .as_ref()
                .is_some_and(|req| prev_model.as_ref() != Some(req));
        let preserve_prev = !backend_changed && (!is_different_conv || force_new_conv);
        let inherited_prev_model = preserve_prev
            .then_some(prev_model)
            .flatten()
            .filter(|m| is_model_compatible_with_backend(target_backend, m));
        let inherited_prev_effort = preserve_prev.then_some(prev_effort).flatten();
        let user_fallback_model = (!backend_changed
            && is_model_compatible_with_backend(target_backend, &self.user_config.model))
        .then(|| crate::config::sanitize_model_id(&self.user_config.model))
        .filter(|m| !m.is_empty());
        let requested_mode = mode
            .map(|v| {
                BackendKind::normalize_mode(&v)
                    .map(str::to_string)
                    .unwrap_or(v)
            })
            .filter(|v| target_backend.supports_mode(v));
        let inherited_prev_mode = preserve_prev
            .then_some(prev_mode)
            .flatten()
            .filter(|v| was_replay || target_backend.supports_mode(v))
            .map(|v| {
                if was_replay {
                    v
                } else {
                    BackendKind::normalize_mode(&v)
                        .map(str::to_string)
                        .unwrap_or(v)
                }
            });
        let fallback_mode = BackendKind::normalize_mode(&self.user_config.mode)
            .filter(|mode| target_backend.supports_mode(mode))
            .unwrap_or(crate::config::DEFAULT_MODE)
            .to_string();
        let final_mode = requested_mode
            .or(inherited_prev_mode)
            .or(Some(fallback_mode));

        let shares_active_conv =
            !was_replay && final_conv_id.is_some() && final_conv_id == prev_conv_id;
        let prev_meta = if shares_active_conv {
            self.session_manager.get_metadata(&old_id).cloned()
        } else {
            None
        };
        let engine_config = (!was_replay).then(|| {
            let mut config = base_engine_config
                .unwrap_or_else(|| EngineConfig::from_user_config(&self.user_config));
            config.backend = target_backend;
            config.conversation_id = final_conv_id.clone();
            config.mode = final_mode.clone();
            config
        });
        let dormant_config = shares_active_conv
            .then(|| {
                engine_config.clone().map(|mut c| {
                    c.model = model
                        .clone()
                        .or_else(|| inherited_prev_model.clone())
                        .or_else(|| user_fallback_model.clone());
                    c.effort = effort.clone().or_else(|| inherited_prev_effort.clone());
                    c
                })
            })
            .flatten();
        let mut plan_warnings = Vec::new();
        let detached_old = if shares_active_conv {
            self.pending_engine_prompts
                .retain(|(sid, _)| sid != &old_id);
            let detached = self.session_manager.detach_engine(&old_id);
            if let (Some(mut meta), Some(cfg)) = (prev_meta.clone(), dormant_config.clone()) {
                meta.status = SessionStatus::Closed;
                if !self
                    .session_manager
                    .save_dormant_metadata(old_id.clone(), meta, cfg)
                {
                    let msg = format!(
                        "Failed to archive dormant metadata for active session {}",
                        old_id
                    );
                    self.tabs[tab_idx].status_text = msg.clone();
                    plan_warnings.push(msg);
                    self.dirty = true;
                }
            }
            detached
        } else {
            None
        };

        if is_different_conv {
            self.tabs[tab_idx].queued_prompts.clear();
        }
        self.request_model_catalog_retry_if_needed();
        self.tabs[tab_idx].pending_spawn_op = Some(token);
        let plan = RespawnPlan {
            token,
            old_id,
            was_replay,
            target_backend,
            requested_backend,
            is_different_conv,
            model_changed,
            final_conv_id: final_conv_id.clone(),
            final_mode,
            is_explicit_config_change,
            shares_active_conv,
            prev_meta,
            dormant_config,
            warnings: plan_warnings,
        };
        let io_input = RespawnIoInput {
            detached_old,
            should_hydrate,
            final_conv_id,
            hydration_client: self.history.hydration_client(),
            engine_config,
            event_sender: self.session_manager.event_sender(),
            target_backend,
            requested_model: model,
            requested_effort: effort,
            inherited_prev_model,
            inherited_prev_effort,
            user_fallback_model,
            user_config_effort: self.user_config.effort.clone(),
            pre_spawn_compact: None,
        };
        (plan, io_input)
    }

    pub(crate) fn apply_respawn_outcome(
        &mut self,
        plan: RespawnPlan,
        outcome: RespawnIoResult,
    ) -> Result<Option<SessionId>, EngineError> {
        let Some(tab_idx) = self.tabs.iter().position(|t| {
            t.tab_id == plan.token.tab_id && t.generation_id == plan.token.generation_id
        }) else {
            if plan.shares_active_conv && !self.tabs.iter().any(|t| t.session_id == plan.old_id) {
                self.session_manager.remove_dormant_metadata(&plan.old_id);
            }
            if let Some(Ok((_sid, handle))) = outcome.spawned {
                self.session_manager
                    .push_closing_handle(handle, std::time::Duration::from_millis(500));
            }
            return Ok(None);
        };

        let final_model = outcome.final_model;
        let final_effort = outcome.final_effort;
        let final_mode = outcome.final_mode.or(plan.final_mode);
        let mut all_warnings = plan.warnings;
        all_warnings.extend(outcome.warnings);

        let new_id = if plan.was_replay {
            let id = SessionId::new();
            self.session_manager.register_mock_session_with_metadata(
                id.clone(),
                plan.final_conv_id.clone(),
                final_model.clone(),
                final_effort.clone(),
                final_mode.clone(),
            );
            id
        } else {
            match outcome
                .spawned
                .unwrap_or_else(|| Err(EngineError::Protocol("missing spawned engine".into())))
            {
                Ok((id, handle)) => self.session_manager.attach_engine(id, handle, false),
                Err(err) => {
                    let dormant_ok = if let (Some(mut meta), Some(mut cfg)) =
                        (plan.prev_meta, plan.dormant_config)
                    {
                        cfg.model = final_model;
                        cfg.effort = final_effort;
                        cfg.mode = final_mode;
                        meta.status = SessionStatus::Closed;
                        self.session_manager
                            .save_dormant_metadata(plan.old_id.clone(), meta, cfg)
                    } else {
                        true
                    };
                    let tab = &mut self.tabs[tab_idx];
                    tab.pending_spawn_op = None;
                    tab.transition_turn(TurnEvent::RespawnReset);
                    if !dormant_ok {
                        all_warnings.push(format!(
                            "dormant rollback skipped for active session {}",
                            plan.old_id
                        ));
                    }
                    tab.status_text = if all_warnings.is_empty() {
                        format!("Failed to respawn session: {}", err)
                    } else {
                        format!(
                            "Failed to respawn session: {} ({})",
                            err,
                            all_warnings.join("; ")
                        )
                    };
                    if let Some(compact_res) = outcome.compact_result {
                        let _ = match compact_res {
                            Ok(s) => tab.cache.push_notice(&s),
                            Err(e) => tab.cache.push_error(&e),
                        };
                        tab.cache
                            .push_error(&format!("Failed to respawn session: {}", err));
                    }
                    self.dirty = true;
                    return Err(err);
                }
            }
        };

        if !plan.shares_active_conv {
            self.pending_engine_prompts
                .retain(|(sid, _)| sid != &plan.old_id);
            self.session_manager.detach_and_shutdown_background(
                &plan.old_id,
                std::time::Duration::from_millis(500),
            );
        } else {
            self.session_manager.remove_dormant_metadata(&plan.old_id);
        }

        if let Some(backend) = plan.requested_backend {
            self.user_config.backend = backend;
        }
        if plan.is_explicit_config_change {
            if let Some(m) = &final_model {
                self.user_config.model = m.clone();
            }
            if let Some(e) = &final_effort {
                self.user_config.effort = e.clone();
            }
            if let Some(md) = &final_mode {
                self.user_config.mode = md.clone();
            }
            let config_to_save = self.user_config.clone();
            tokio::task::spawn_blocking(move || {
                let _ = crate::infra::config_store::save(&config_to_save);
            });
        }

        let is_active_tab = tab_idx == self.active_tab_index;
        if is_active_tab {
            self.session_manager.set_active_session(new_id.clone());
            self.modals.remove_danger_modal();
        }
        let tab = &mut self.tabs[tab_idx];
        tab.pending_spawn_op = None;
        tab.session_id = new_id.clone();
        tab.backend = plan.target_backend;
        tab.transition_turn(TurnEvent::RespawnResetPreserveQueue);
        if plan.is_different_conv {
            tab.last_turn_usage = None;
            tab.accumulated_usage = crate::protocol::TokenUsage::default();
            tab.steps_seen = 0;
            tab.last_step_index = None;
            tab.turns_completed = 0;
            tab.last_turn_duration_seconds = None;
        }
        tab.in_flight_usage = None;
        if plan.is_different_conv || plan.model_changed {
            tab.context_window_hint = None;
            tab.served_model = None;
        }
        self.apply_hydrated_session(
            tab_idx,
            outcome.hydrated_session,
            plan.is_different_conv,
            plan.model_changed,
        );
        self.request_model_catalog_retry_if_needed();
        self.sync_session_to_history(&new_id);
        self.apply_compact_result(tab_idx, outcome.compact_result, &new_id, &all_warnings);
        self.dirty = true;
        Ok(Some(new_id))
    }

    pub async fn respawn_active_session(
        &mut self,
        conversation_id: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
    ) -> Result<SessionId, EngineError> {
        let (plan, io_input) = self.prepare_respawn(conversation_id, model, effort, mode);
        let outcome = run_respawn_io(io_input).await;
        self.apply_respawn_outcome(plan, outcome)?
            .ok_or(EngineError::ProcessNotRunning)
    }

    fn apply_hydrated_session(
        &mut self,
        tab_idx: usize,
        hydrated_session: Option<HydratedSession>,
        is_different_conv: bool,
        model_changed: bool,
    ) {
        if let Some(hydrated_data) = hydrated_session {
            let tab = &mut self.tabs[tab_idx];
            if hydrated_data.hydrated {
                tab.cache = hydrated_data.cache;
                tab.persisted_block_id = tab.cache.blocks().last().map(|b| b.id).unwrap_or(0);
                tab.viewport.scroll_to_bottom();
            } else if is_different_conv {
                tab.cache.clear();
                tab.persisted_block_id = 0;
            }
            if let Some(title) = hydrated_data.title {
                tab.title = title;
                tab.custom_title = hydrated_data.is_custom_title;
                tab.title_source = hydrated_data.title_source;
            } else if is_different_conv {
                tab.custom_title = hydrated_data.is_custom_title;
                tab.title_source = hydrated_data.title_source;
            }
            if let Some(snapshot) = hydrated_data.telemetry {
                let fallback_model = snapshot.model.clone();
                tab.last_turn_usage = Some(snapshot.last);
                tab.accumulated_usage = snapshot.accumulated;
                tab.steps_seen = snapshot.steps;
                tab.last_step_index = None;
                tab.turns_completed = snapshot.turns;
                tab.last_turn_duration_seconds =
                    snapshot.duration_millis.map(|m| m as f64 / 1000.0);
                if !model_changed {
                    let resumed_model = snapshot.model.as_deref().filter(|m| !m.trim().is_empty());
                    let has_config_override = resumed_model.is_some_and(|model| {
                        crate::model_spec::ModelSpec::resolve(
                            &[model],
                            None,
                            &self.user_config.context_windows,
                        )
                        .context_window
                        .is_some_and(|w| w.source == crate::model_spec::ContextWindowSource::Config)
                    });
                    if !has_config_override {
                        if let Some(window) = snapshot.context_window {
                            tab.context_window_hint = Some(window);
                        }
                    }
                    if let Some(model) = resumed_model {
                        tab.served_model = Some(model.to_string());
                    }
                }
                let tab_meta = self.session_manager.get_metadata(&tab.session_id);
                let mode = tab_meta
                    .and_then(|m| m.mode.clone())
                    .unwrap_or_else(|| self.user_config.mode.clone());
                let default_model = tab_meta
                    .and_then(|m| m.model.clone())
                    .unwrap_or_else(|| self.user_config.model.clone());
                crate::ui::history::backfill_last_assistant_turn_meta(
                    &mut tab.cache,
                    &snapshot,
                    fallback_model,
                    &mode,
                    &default_model,
                );
            }
        } else if is_different_conv {
            let tab = &mut self.tabs[tab_idx];
            tab.cache.clear();
            tab.persisted_block_id = 0;
            tab.viewport.clear_selection();
            tab.viewport.scroll_to_bottom();
            tab.title = String::from("New session");
            tab.custom_title = false;
            tab.title_source = crate::infra::history::TitleSource::Default;
        }
    }
}

fn backend_compatible(backend: BackendKind, conversation_id: &str) -> bool {
    crate::infra::backends::BackendRegistry::is_session_compatible(backend, conversation_id)
}

pub(crate) fn is_model_compatible_with_backend(backend: BackendKind, model: &str) -> bool {
    backend.descriptor().is_model_compatible(model)
}

#[cfg(test)]
#[path = "respawn_tests.rs"]
mod tests;
