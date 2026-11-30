pub mod fetch;
mod input;
pub mod opencode_api;
pub mod render;
pub mod stats;
mod stats_render;

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use ratatui::layout::Rect;
use ratatui::Frame;

use crate::core::backend::BackendKind;
use crate::infra::backends::BackendRegistry;
use crate::infra::usage::UsageService;

pub use crate::core::usage::{
    format_reset_time, parse_opencode_stats_json, OpenCodeStats, QuotaBucket, QuotaGroup,
    StatsState, UsagePage, UsagePlanInfo, UsageState, UsageSummary,
};
pub use stats_render::build_stats_lines;

#[derive(Debug)]
pub struct UsageModal {
    pub state: RefCell<UsageState>,
    pub scroll_offset: usize,
    pub max_scroll: Cell<usize>,
    pub allow_network: bool,
    pub allow_stats_cli: bool,
    pub backend: BackendKind,
    pub page: UsagePage,
    pub stats_state: RefCell<StatsState>,
    service: UsageService,
    usage_req_id: u64,
    stats_req_id: u64,
    opencode_fallback: Option<UsageSummary>,
    rx: RefCell<Option<Receiver<(u64, UsageState)>>>,
    stats_rx: RefCell<Option<Receiver<(u64, StatsState)>>>,
    body_cache: RefCell<render::UsageBodyCache>,
}

impl UsageModal {
    pub fn supports_stats(&self) -> bool {
        self.backend.descriptor().supports_usage_stats
    }

    pub fn load(allow_network: bool) -> Self {
        Self::load_with_service(UsageService::new(), allow_network)
    }

    pub fn load_for_backend(
        backend: BackendKind,
        service: UsageService,
        model: &str,
        last_turn: Option<crate::protocol::TokenUsage>,
        accumulated: crate::protocol::TokenUsage,
        allow_network: bool,
        allow_stats_cli: bool,
    ) -> Self {
        let supports_stats = backend.descriptor().supports_usage_stats;
        if supports_stats {
            let fallback = Self::local_summary_for_backend(backend, model, last_turn, accumulated);
            if !allow_network {
                let mut modal = Self::with_data(fallback.clone()).with_usage_service(service);
                modal.backend = backend;
                modal.allow_network = false;
                modal.allow_stats_cli = allow_stats_cli;
                modal.opencode_fallback = Some(fallback);
                return modal;
            }
            if let Some(summary) =
                BackendRegistry::cached_usage(backend, &service, Duration::from_secs(60))
            {
                let mut modal = Self::with_data(summary).with_usage_service(service);
                modal.backend = backend;
                modal.allow_network = true;
                modal.allow_stats_cli = allow_stats_cli;
                modal.opencode_fallback = Some(fallback);
                return modal;
            }
            let (tx, rx) = channel();
            let req_id = 1;
            BackendRegistry::fetch_usage_async(
                backend,
                &service,
                Some(fallback.clone()),
                req_id,
                tx,
            );
            return Self {
                state: RefCell::new(UsageState::Loading),
                scroll_offset: 0,
                max_scroll: Cell::new(0),
                allow_network: true,
                allow_stats_cli,
                backend,
                page: UsagePage::Main,
                stats_state: RefCell::new(StatsState::Idle),
                service,
                usage_req_id: req_id,
                stats_req_id: 0,
                opencode_fallback: Some(fallback),
                rx: RefCell::new(Some(rx)),
                stats_rx: RefCell::new(None),
                body_cache: Default::default(),
            };
        }
        if !allow_network {
            let mut modal = Self::offline_fallback().with_usage_service(service);
            modal.backend = backend;
            return modal;
        }
        if let Some(summary) =
            BackendRegistry::cached_usage(backend, &service, Duration::from_secs(60))
        {
            let mut modal = Self::with_data(summary).with_usage_service(service);
            modal.backend = backend;
            modal.allow_network = true;
            return modal;
        }
        let (tx, rx) = channel();
        let req_id = 1;
        BackendRegistry::fetch_usage_async(backend, &service, None, req_id, tx);
        Self {
            state: RefCell::new(UsageState::Loading),
            scroll_offset: 0,
            max_scroll: Cell::new(0),
            allow_network: true,
            allow_stats_cli: false,
            backend,
            page: UsagePage::Main,
            stats_state: RefCell::new(StatsState::Idle),
            service,
            usage_req_id: req_id,
            stats_req_id: 0,
            opencode_fallback: None,
            rx: RefCell::new(Some(rx)),
            stats_rx: RefCell::new(None),
            body_cache: Default::default(),
        }
    }

    pub fn load_with_service(service: UsageService, allow_network: bool) -> Self {
        Self::load_for_backend(
            BackendKind::default(),
            service,
            "",
            None,
            Default::default(),
            allow_network,
            false,
        )
    }

    pub fn with_data(summary: UsageSummary) -> Self {
        Self {
            state: RefCell::new(UsageState::Ready(summary)),
            scroll_offset: 0,
            max_scroll: Cell::new(0),
            allow_network: false,
            allow_stats_cli: false,
            backend: BackendKind::default(),
            page: UsagePage::Main,
            stats_state: RefCell::new(StatsState::Idle),
            service: UsageService::new(),
            usage_req_id: 0,
            stats_req_id: 0,
            opencode_fallback: None,
            rx: RefCell::new(None),
            stats_rx: RefCell::new(None),
            body_cache: Default::default(),
        }
    }

    pub fn with_usage_service(mut self, service: UsageService) -> Self {
        self.service = service;
        self
    }

    pub fn with_stats_cli(mut self, allow: bool) -> Self {
        self.allow_stats_cli = allow;
        self
    }

    pub fn load_opencode(
        model: &str,
        last_turn: Option<crate::protocol::TokenUsage>,
        accumulated: crate::protocol::TokenUsage,
    ) -> Self {
        Self::load_opencode_with_service(UsageService::new(), model, last_turn, accumulated)
    }

    fn stats_capable_backend() -> BackendKind {
        BackendKind::ALL
            .iter()
            .copied()
            .find(|k| k.descriptor().supports_usage_stats)
            .unwrap_or_default()
    }

    pub fn load_opencode_with_service(
        service: UsageService,
        model: &str,
        last_turn: Option<crate::protocol::TokenUsage>,
        accumulated: crate::protocol::TokenUsage,
    ) -> Self {
        Self::load_for_backend(
            Self::stats_capable_backend(),
            service,
            model,
            last_turn,
            accumulated,
            true,
            true,
        )
    }

    pub fn for_opencode(
        model: &str,
        last_turn: Option<crate::protocol::TokenUsage>,
        accumulated: crate::protocol::TokenUsage,
    ) -> Self {
        let backend = Self::stats_capable_backend();
        let summary = Self::local_summary_for_backend(backend, model, last_turn, accumulated);
        let mut modal = Self::with_data(summary.clone());
        modal.backend = backend;
        modal.allow_stats_cli = true;
        modal.opencode_fallback = Some(summary);
        modal
    }

    pub(crate) fn local_summary_for_backend(
        backend: BackendKind,
        model: &str,
        last_turn: Option<crate::protocol::TokenUsage>,
        accumulated: crate::protocol::TokenUsage,
    ) -> UsageSummary {
        let spec = crate::model_spec::ModelSpec::resolve(&[model], None, &[]);
        let used = last_turn
            .map(|usage| usage.input_tokens.saturating_add(usage.cache_read_tokens))
            .unwrap_or(0);
        let (context_description, context_buckets) = match spec.usable() {
            Some(window) => {
                let remaining_pct =
                    (100.0 - (used as f64 / window as f64) * 100.0).clamp(0.0, 100.0);
                (
                    format!("{} / {} tokens", used, window),
                    vec![QuotaBucket {
                        name: "Context capacity".to_string(),
                        remaining_pct,
                        reset_label: "latest turn".to_string(),
                        exhausted: remaining_pct <= 0.0,
                    }],
                )
            }
            None => (format!("{} tokens · window unresolved", used), Vec::new()),
        };
        let cache_pct = accumulated.cache_hit_percentage();
        let total_tokens = accumulated.effective_total();
        UsageSummary {
            plan: UsagePlanInfo {
                tier_name: format!(
                    "{} · {}",
                    backend.display_name(),
                    crate::ui::labels::model_display_name(model)
                ),
                account_email: None,
                upgrade_url: None,
                manage_url: None,
            },
            groups: vec![
                QuotaGroup {
                    name: "Context Window".to_string(),
                    description: Some(context_description),
                    buckets: context_buckets,
                },
                QuotaGroup {
                    name: "Prompt Cache".to_string(),
                    description: None,
                    buckets: vec![QuotaBucket {
                        name: "Cache hit rate".to_string(),
                        remaining_pct: cache_pct,
                        reset_label: format!("{:.1}%", cache_pct),
                        exhausted: false,
                    }],
                },
                QuotaGroup {
                    name: "Session Tokens".to_string(),
                    description: None,
                    buckets: vec![QuotaBucket {
                        name: "Accumulated".to_string(),
                        remaining_pct: 100.0,
                        reset_label: format!("{} tokens", total_tokens),
                        exhausted: false,
                    }],
                },
            ],
        }
    }

    pub fn offline_fallback() -> Self {
        Self {
            state: RefCell::new(UsageState::Unavailable(
                "Quota data unavailable (offline)".to_string(),
            )),
            scroll_offset: 0,
            max_scroll: Cell::new(0),
            allow_network: false,
            allow_stats_cli: false,
            backend: BackendKind::default(),
            page: UsagePage::Main,
            stats_state: RefCell::new(StatsState::Idle),
            service: UsageService::new(),
            usage_req_id: 0,
            stats_req_id: 0,
            opencode_fallback: None,
            rx: RefCell::new(None),
            stats_rx: RefCell::new(None),
            body_cache: Default::default(),
        }
    }

    pub fn refresh(&mut self) {
        if self.page == UsagePage::OpenCodeStats {
            self.refresh_stats();
            return;
        }
        if !self.allow_network || self.is_loading() {
            return;
        }
        self.usage_req_id = self.usage_req_id.wrapping_add(1);
        let req_id = self.usage_req_id;
        BackendRegistry::clear_usage_cache(self.backend, &self.service);
        let fallback = if self.backend.descriptor().supports_usage_stats {
            Some(self.opencode_fallback.clone().unwrap_or_else(|| {
                Self::local_summary_for_backend(self.backend, "", None, Default::default())
            }))
        } else {
            None
        };
        let (tx, rx) = channel();
        *self.state.borrow_mut() = UsageState::Loading;
        *self.rx.borrow_mut() = Some(rx);
        BackendRegistry::fetch_usage_async(self.backend, &self.service, fallback, req_id, tx);
    }

    pub fn open_stats_subpage(&mut self) {
        if !self.supports_stats() {
            return;
        }
        self.page = UsagePage::OpenCodeStats;
        self.scroll_offset = 0;
        self.max_scroll.set(0);
        let already_loaded = matches!(
            *self.stats_state.borrow(),
            StatsState::Ready(_) | StatsState::Loading
        );
        if already_loaded {
            return;
        }
        if let Some(stats) =
            BackendRegistry::cached_stats(self.backend, &self.service, Duration::from_secs(60))
        {
            *self.stats_state.borrow_mut() = StatsState::Ready(stats);
            return;
        }
        if !self.allow_stats_cli {
            *self.stats_state.borrow_mut() = StatsState::Unavailable("Offline mode".to_string());
            return;
        }
        self.start_stats_fetch();
    }

    pub fn refresh_stats(&mut self) {
        if !self.supports_stats() {
            return;
        }
        if matches!(*self.stats_state.borrow(), StatsState::Loading) {
            return;
        }
        if !self.allow_stats_cli {
            *self.stats_state.borrow_mut() = StatsState::Unavailable("Offline mode".to_string());
            return;
        }
        BackendRegistry::clear_stats_cache(self.backend, &self.service);
        self.start_stats_fetch();
    }

    fn start_stats_fetch(&mut self) {
        self.stats_req_id = self.stats_req_id.wrapping_add(1);
        let req_id = self.stats_req_id;
        let (tx, rx) = channel();
        *self.stats_state.borrow_mut() = StatsState::Loading;
        *self.stats_rx.borrow_mut() = Some(rx);
        BackendRegistry::fetch_stats_async(self.backend, &self.service, req_id, tx);
    }

    pub fn is_loading(&self) -> bool {
        let primary_loading = matches!(*self.state.borrow(), UsageState::Loading);
        let stats_loading = self.page == UsagePage::OpenCodeStats
            && matches!(*self.stats_state.borrow(), StatsState::Loading);
        primary_loading || stats_loading
    }

    pub fn poll_rx(&self) -> bool {
        let mut updated = false;
        let mut clear_rx = false;
        if let Some(ref rx) = *self.rx.borrow() {
            loop {
                match rx.try_recv() {
                    Ok((req_id, new_state)) => {
                        if req_id == self.usage_req_id {
                            *self.state.borrow_mut() = new_state;
                            updated = true;
                            clear_rx = true;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if matches!(*self.state.borrow(), UsageState::Loading) {
                            *self.state.borrow_mut() =
                                UsageState::Unavailable("Usage worker disconnected".to_string());
                            updated = true;
                        }
                        clear_rx = true;
                        break;
                    }
                }
            }
        }
        if clear_rx {
            *self.rx.borrow_mut() = None;
        }
        let mut clear_stats_rx = false;
        if let Some(ref rx) = *self.stats_rx.borrow() {
            loop {
                match rx.try_recv() {
                    Ok((req_id, new_stats)) => {
                        if req_id == self.stats_req_id {
                            *self.stats_state.borrow_mut() = new_stats;
                            updated = true;
                            clear_stats_rx = true;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        if matches!(*self.stats_state.borrow(), StatsState::Loading) {
                            *self.stats_state.borrow_mut() =
                                StatsState::Unavailable("Stats worker disconnected".to_string());
                            updated = true;
                        }
                        clear_stats_rx = true;
                        break;
                    }
                }
            }
        }
        if clear_stats_rx {
            *self.stats_rx.borrow_mut() = None;
        }
        if updated {
            self.max_scroll.set(0);
        }
        updated
    }

    pub fn render(&self, frame: &mut Frame, area: Rect) {
        render::render_modal(self, frame, area);
    }
}
