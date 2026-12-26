use std::sync::atomic::{AtomicU64, Ordering};

use crate::config::BackendKind;
use crate::protocol::{ResultStatus, SessionId, StepState, StreamEvent, TokenUsage};
use crate::ui::cache::{BlockKind, RenderCache};
use crate::ui::editor::{EditorSnapshot, PromptEditor};
use crate::ui::viewport::ConversationViewport;

pub const INTERRUPT_ARM_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

pub const MAX_SUSPENDED_EVENTS: usize = 512;

static NEXT_TAB_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpToken {
    pub tab_id: u64,
    pub generation_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnState {
    Idle,
    Submitting { started_at: std::time::Instant },
    Streaming { started_at: std::time::Instant },
    Interrupting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnEvent {
    Submit,
    StreamActivity,
    TurnCompleted,
    InterruptRequested,
    ProcessExited,
    StreamError,
    RespawnReset,
    RespawnResetPreserveQueue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamOutcome {
    DangerRequired(crate::security::DangerAssessment),
    TurnCompleted { is_result: bool },
}

pub struct TabState {
    pub tab_id: u64,
    pub generation_id: u64,
    pub session_id: SessionId,
    pub backend: BackendKind,
    pub title: String,
    pub custom_title: bool,
    pub title_source: crate::infra::history::TitleSource,
    pub cache: RenderCache,
    pub viewport: ConversationViewport,
    pub editor: PromptEditor,
    pub draft_snapshot: Option<EditorSnapshot>,
    pub turn_state: TurnState,
    pub status_text: String,
    pub has_unread: bool,
    pub last_turn_usage: Option<TokenUsage>,
    pub in_flight_usage: Option<TokenUsage>,
    pub context_used_in_turn: bool,
    pub accumulated_usage: TokenUsage,
    pub served_model: Option<String>,
    pub context_window_hint: Option<u64>,
    pub steps_seen: u64,
    pub last_step_index: Option<u64>,
    pub turns_completed: u64,
    pub last_turn_duration_seconds: Option<f64>,
    pub pending_danger: Option<crate::security::DangerAssessment>,
    pub suspended_events: std::collections::VecDeque<StreamEvent>,
    pub queued_prompts: std::collections::VecDeque<crate::protocol::PromptPayload>,
    pub persisted_block_id: u64,
    pub esc_armed_at: Option<std::time::Instant>,
    pub pending_spawn_op: Option<OpToken>,
}

impl TabState {
    pub fn new(session_id: SessionId, title: String) -> Self {
        Self {
            tab_id: NEXT_TAB_ID.fetch_add(1, Ordering::Relaxed),
            generation_id: 1,
            session_id,
            backend: BackendKind::default(),
            title,
            custom_title: false,
            title_source: crate::infra::history::TitleSource::Default,
            cache: RenderCache::new(),
            viewport: ConversationViewport::new(),
            editor: PromptEditor::new(),
            draft_snapshot: None,
            turn_state: TurnState::Idle,
            status_text: String::from("Ready"),
            has_unread: false,
            last_turn_usage: None,
            in_flight_usage: None,
            context_used_in_turn: false,
            accumulated_usage: TokenUsage::default(),
            served_model: None,
            context_window_hint: None,
            steps_seen: 0,
            last_step_index: None,
            turns_completed: 0,
            last_turn_duration_seconds: None,
            pending_danger: None,
            suspended_events: std::collections::VecDeque::new(),
            queued_prompts: std::collections::VecDeque::new(),
            persisted_block_id: 0,
            esc_armed_at: None,
            pending_spawn_op: None,
        }
    }

    pub fn op_token(&self) -> OpToken {
        OpToken {
            tab_id: self.tab_id,
            generation_id: self.generation_id,
        }
    }

    pub fn bump_generation(&mut self) -> OpToken {
        self.generation_id = self.generation_id.wrapping_add(1);
        self.op_token()
    }

    pub fn turn_started_at(&self) -> Option<std::time::Instant> {
        match self.turn_state {
            TurnState::Submitting { started_at } | TurnState::Streaming { started_at } => {
                Some(started_at)
            }
            TurnState::Idle | TurnState::Interrupting => None,
        }
    }

    pub fn is_interrupt_armed(&self) -> bool {
        self.esc_armed_at
            .map(|t| t.elapsed() <= INTERRUPT_ARM_TIMEOUT)
            .unwrap_or(false)
    }

    pub fn expire_interrupt_arm(&mut self) -> bool {
        if let Some(t) = self.esc_armed_at {
            if t.elapsed() > INTERRUPT_ARM_TIMEOUT {
                self.esc_armed_at = None;
                return true;
            }
        }
        false
    }

    pub fn is_waiting_for_response(&self) -> bool {
        matches!(self.turn_state, TurnState::Submitting { .. })
    }

    pub fn is_turn_active(&self) -> bool {
        !matches!(self.turn_state, TurnState::Idle)
    }

    pub fn is_compacting(&self) -> bool {
        self.pending_spawn_op.is_some()
            && self.status_text.trim() == "Compacting conversation context..."
    }

    pub fn transition_turn(&mut self, event: TurnEvent) {
        match event {
            TurnEvent::Submit => {
                self.turn_state = TurnState::Submitting {
                    started_at: std::time::Instant::now(),
                };
                self.context_used_in_turn = false;
            }
            TurnEvent::StreamActivity => match self.turn_state {
                TurnState::Idle => {
                    self.turn_state = TurnState::Streaming {
                        started_at: std::time::Instant::now(),
                    };
                }
                TurnState::Submitting { started_at } => {
                    self.turn_state = TurnState::Streaming { started_at };
                }
                TurnState::Streaming { .. } | TurnState::Interrupting => {}
            },
            TurnEvent::TurnCompleted => {
                self.turn_state = TurnState::Idle;
                self.in_flight_usage = None;
                self.context_used_in_turn = false;
                self.esc_armed_at = None;
                self.last_step_index = None;
            }
            TurnEvent::StreamError => {
                self.turn_state = TurnState::Idle;
                self.esc_armed_at = None;
                self.in_flight_usage = None;
                self.context_used_in_turn = false;
                self.last_step_index = None;
                self.pending_danger = None;
                self.suspended_events.clear();
                self.queued_prompts.clear();
            }
            TurnEvent::InterruptRequested => {
                self.turn_state = TurnState::Interrupting;
                if self.last_turn_usage.is_none() {
                    self.last_turn_usage = self.in_flight_usage;
                }
                self.in_flight_usage = None;
                self.context_used_in_turn = false;
                self.last_step_index = None;
                self.esc_armed_at = None;
                self.pending_danger = None;
                self.suspended_events.clear();
                self.queued_prompts.clear();
            }
            TurnEvent::ProcessExited => {
                self.turn_state = TurnState::Idle;
                self.pending_danger = None;
                self.suspended_events.clear();
                self.queued_prompts.clear();
                if self.last_turn_usage.is_none() {
                    self.last_turn_usage = self.in_flight_usage.take();
                } else {
                    self.in_flight_usage = None;
                }
                self.context_used_in_turn = false;
                self.last_step_index = None;
                self.esc_armed_at = None;
            }
            TurnEvent::RespawnReset => {
                self.turn_state = TurnState::Idle;
                self.pending_danger = None;
                self.suspended_events.clear();
                self.queued_prompts.clear();
                self.in_flight_usage = None;
                self.context_used_in_turn = false;
                self.last_step_index = None;
                self.esc_armed_at = None;
            }
            TurnEvent::RespawnResetPreserveQueue => {
                self.turn_state = TurnState::Idle;
                self.pending_danger = None;
                self.suspended_events.clear();
                self.in_flight_usage = None;
                self.context_used_in_turn = false;
                self.last_step_index = None;
                self.esc_armed_at = None;
            }
        }
    }

    pub fn apply_stream_event(
        &mut self,
        event: &StreamEvent,
        mode: &str,
        model: &str,
        is_active: bool,
    ) -> Option<StreamOutcome> {
        if self.pending_danger.is_some() {
            if self.suspended_events.len() >= MAX_SUSPENDED_EVENTS {
                self.suspended_events.pop_front();
            }
            self.suspended_events.push_back(event.clone());
            return None;
        }
        let mut outcome = None;
        match event {
            StreamEvent::Init(ev) => {
                self.last_step_index = None;
                if let Some(init) = &ev.init {
                    self.update_context_hint(init.context_window);
                    if let Some(model) = &init.model {
                        self.served_model = Some(model.clone());
                    }
                }
                if let Some(conv_id) = &ev.conversation_id {
                    self.status_text = format!("Conversation: {}", conv_id);
                }
            }
            StreamEvent::StepUpdate(update) => {
                if let Some(data) = &update.step_update {
                    self.update_context_hint(data.context_window);
                    if let Some(model) = &data.model {
                        self.served_model = Some(model.clone());
                    }
                    if let Some(index) = data.step_index {
                        let advanced = self
                            .last_step_index
                            .map(|previous| index > previous)
                            .unwrap_or(true);
                        if advanced {
                            self.last_step_index = Some(index);
                            self.steps_seen = self.steps_seen.saturating_add(1);
                        }
                    }
                    if let Some(usage) = &data.usage {
                        let in_flight =
                            self.in_flight_usage.get_or_insert_with(TokenUsage::default);
                        in_flight.accumulate(usage);
                        self.last_turn_usage = self.in_flight_usage;
                    }
                    if let Some(used) = data.context_used {
                        self.in_flight_usage = None;
                        self.context_used_in_turn = true;
                        self.last_turn_usage = Some(TokenUsage {
                            total_tokens: used,
                            ..TokenUsage::default()
                        });
                    }
                    if let Some(delta) = &data.text_delta {
                        self.transition_turn(TurnEvent::StreamActivity);
                        self.cache
                            .append_streaming_delta(BlockKind::Assistant, delta);
                        self.status_text = String::from("Streaming...");
                        if !is_active {
                            self.has_unread = true;
                        }
                    }
                    if let Some(thought) = &data.thought {
                        self.transition_turn(TurnEvent::StreamActivity);
                        self.cache
                            .append_streaming_delta(BlockKind::Thought, thought);
                        self.status_text = String::from("Thinking...");
                        if !is_active {
                            self.has_unread = true;
                        }
                    }
                    if let Some(tool_name) = data.resolved_tool_name() {
                        self.transition_turn(TurnEvent::StreamActivity);
                        let state = data.state.unwrap_or(StepState::Active);
                        let args = data
                            .tool_info
                            .as_ref()
                            .and_then(|info| info.parameters_text());
                        let output = data.tool_info.as_ref().and_then(|info| info.output_text());
                        self.cache.upsert_tool_call(
                            data.step_index,
                            tool_name,
                            state,
                            args.as_deref(),
                            output.as_deref(),
                        );
                        if state == StepState::Active && output.is_none() {
                            let params_val =
                                data.tool_info.as_ref().and_then(|i| i.parameters.as_ref());
                            if let Some(danger) = crate::security::evaluate_tool_call(
                                tool_name,
                                data.step_index,
                                params_val,
                                args.as_deref(),
                            ) {
                                self.pending_danger = Some(danger.clone());
                                self.status_text = String::from("Security confirmation required");
                                if !is_active {
                                    self.has_unread = true;
                                }
                                return Some(StreamOutcome::DangerRequired(danger));
                            }
                        }
                        self.status_text = format!("Tool: {}", tool_name);
                        if !is_active {
                            self.has_unread = true;
                        }
                    }
                }
            }
            StreamEvent::Result(res) => {
                let fallback = res.result.as_ref().and_then(|r| r.response.as_deref());
                let duration = res
                    .result
                    .as_ref()
                    .and_then(|r| r.duration_seconds)
                    .or_else(|| self.turn_started_at().map(|t| t.elapsed().as_secs_f64()));
                if let Some(result) = &res.result {
                    self.update_context_hint(result.context_window);
                    if let Some(model) = &result.model {
                        self.served_model = Some(model.clone());
                    }
                }
                let turn_usage = res.result.as_ref().and_then(|r| r.usage);
                let in_flight = self.in_flight_usage.take();
                let consolidated = turn_usage.or(in_flight);
                if let Some(usage) = consolidated {
                    self.accumulated_usage.accumulate(&usage);
                    if self.context_used_in_turn {
                        if let Some(last) = self.last_turn_usage.as_mut() {
                            if last.input_tokens == 0 {
                                last.input_tokens = usage.input_tokens;
                            }
                            if last.output_tokens == 0 {
                                last.output_tokens = usage.output_tokens;
                            }
                            if last.thinking_tokens == 0 {
                                last.thinking_tokens = usage.thinking_tokens;
                            }
                            if last.cache_read_tokens == 0 {
                                last.cache_read_tokens = usage.cache_read_tokens;
                            }
                        } else {
                            self.last_turn_usage = Some(usage);
                        }
                    } else {
                        self.last_turn_usage = Some(usage);
                    }
                }
                let tokens = consolidated
                    .or(self.last_turn_usage)
                    .map(|u| u.output_tokens);
                self.transition_turn(TurnEvent::TurnCompleted);
                self.turns_completed = self.turns_completed.saturating_add(1);
                if let Some(elapsed) = duration {
                    self.last_turn_duration_seconds = Some(elapsed);
                }
                let meta = crate::ui::cache::TurnMeta {
                    mode: mode.to_string(),
                    model: model.to_string(),
                    duration_seconds: duration,
                    output_tokens: tokens,
                };
                self.cache
                    .consolidate_active_turn_with_meta(fallback, Some(meta));
                if res.result.as_ref().and_then(|r| r.status.as_ref()) == Some(&ResultStatus::Error)
                {
                    if let Some(err) = res.result.as_ref().and_then(|r| r.error.as_deref()) {
                        self.cache.push_error(err);
                    }
                    self.status_text = String::from("Error received");
                } else {
                    self.status_text = String::from("Ready");
                }
                if !is_active {
                    self.has_unread = true;
                }
                outcome = Some(StreamOutcome::TurnCompleted { is_result: true });
            }
            StreamEvent::Error(err) => {
                self.transition_turn(TurnEvent::StreamError);
                let msg = err
                    .error
                    .as_deref()
                    .or(err.message.as_deref())
                    .unwrap_or("Unknown error");
                self.cache.push_error(msg);
                self.cache.consolidate_active_turn_with_meta(None, None);
                self.status_text = String::from("Error received");
                if !is_active {
                    self.has_unread = true;
                }
                outcome = Some(StreamOutcome::TurnCompleted { is_result: false });
            }
            _ => {}
        }
        outcome
    }

    fn update_context_hint(&mut self, hint: Option<u64>) {
        if let Some(tokens) = hint.filter(|tokens| *tokens > 0) {
            self.context_window_hint = Some(tokens);
        }
    }
}
