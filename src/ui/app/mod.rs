mod commands;
mod compact;
mod events;
mod render;
mod respawn;
mod respawn_io;
mod stream;
mod tabs;

pub(crate) use respawn::RespawnPlan;
pub(crate) use respawn_io::{run_respawn_io, RespawnIoResult};
pub(crate) use tabs::PendingTabReset;

use ratatui::layout::Rect;

use crate::infra::history::PromptHistory;
use crate::protocol::SessionId;
use crate::session::SessionManager;
use crate::ui::autocomplete::{AutocompletePopover, FileSearchWorker};
use crate::ui::clipboard::SystemClipboard;
use crate::ui::modal::ModalStack;
use crate::ui::tab::TabState;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitAction {
    SwitchTab(usize),
    CloseOrResetTab(usize),
    NewTab,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HitRegion {
    pub rect: Rect,
    pub action: HitAction,
}

impl HitRegion {
    pub fn contains(&self, column: u16, row: u16) -> bool {
        column >= self.rect.x
            && column < self.rect.right()
            && row >= self.rect.y
            && row < self.rect.bottom()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppAction {
    SubmitPrompt(crate::protocol::PromptPayload),
    PasteClipboard,
    InspectPastedText(String),
    CopyClipboard(String),
    Interrupt,
    Quit,
    NewTab,
    SwitchTab(usize),
    CloseTab(usize),
    CloseOrResetTab(usize),
    RespawnSession {
        conversation_id: Option<String>,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
    },
    ClearSession,
    CompactSession,
}

pub struct App {
    pub session_manager: SessionManager,
    pub popover: AutocompletePopover,
    pub search_worker: FileSearchWorker,
    pub history: PromptHistory,
    pub dirty: bool,
    pub should_quit: bool,
    pub spinner_tick: u64,
    pub tabs: Vec<TabState>,
    pub active_tab_index: usize,
    pub modals: ModalStack,
    pub clipboard: SystemClipboard,
    pub usage_service: crate::infra::usage::UsageService,
    pub cwd_display: String,
    pub backend_models:
        std::collections::BTreeMap<crate::config::BackendKind, Vec<(String, String)>>,
    pub(crate) backend_models_discovered: std::collections::BTreeSet<crate::config::BackendKind>,
    pub(crate) model_discovery_retry_pending: bool,
    pub model_catalog: crate::model_catalog::ModelCatalog,
    pub model_catalog_error: Option<String>,
    pub(crate) model_catalog_retry_pending: bool,
    pub(crate) model_catalog_in_flight: bool,
    pub user_config: crate::config::UserConfig,
    pub sidebar_visible: bool,
    pub viewport_bounds: (u16, u16, u16, u16),
    pub hit_regions: Vec<HitRegion>,
    pub hovered_tab_index: Option<usize>,
    pub hovered_new_tab: bool,
    pub last_ctrl_c_at: Option<std::time::Instant>,
    pub pending_engine_prompts:
        std::collections::VecDeque<(crate::protocol::SessionId, crate::protocol::PromptPayload)>,
    pub pending_terminal_writes: Vec<Vec<u8>>,
}

impl App {
    pub fn new(session_manager: SessionManager, active_session: SessionId) -> Self {
        Self::new_with_config(
            session_manager,
            active_session,
            crate::infra::config_store::load(),
        )
    }

    pub fn new_with_config(
        session_manager: SessionManager,
        active_session: SessionId,
        user_config: crate::config::UserConfig,
    ) -> Self {
        let history = crate::infra::history::default_history_path()
            .and_then(|path| PromptHistory::open(&path).ok())
            .unwrap_or_else(PromptHistory::open_in_memory_or_empty);

        let search_worker = FileSearchWorker::new();
        if let Ok(cwd) = std::env::current_dir() {
            search_worker.start_background_scan(cwd, 500);
        }

        let initial_config = session_manager.get_engine_config(&active_session);
        let backend = initial_config
            .as_ref()
            .map(|config| config.backend)
            .unwrap_or_default();
        let usage_service = crate::infra::usage::UsageService::with_agy_bin(
            initial_config.map(|config| config.agy_bin),
        );
        let mut initial_tab = TabState::new(active_session.clone(), String::from("New session"));
        initial_tab.backend = backend;
        let cwd_path = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let cwd_display = format_cwd_display(&cwd_path, crate::infra::paths::home_dir().as_deref());
        let backend_models = crate::config::BackendKind::ALL
            .iter()
            .copied()
            .map(|k| {
                (
                    k,
                    crate::infra::backends::BackendRegistry::default_models(k),
                )
            })
            .collect();

        Self {
            session_manager,
            popover: AutocompletePopover::new(),
            search_worker,
            history,
            dirty: true,
            should_quit: false,
            spinner_tick: 0,
            tabs: vec![initial_tab],
            active_tab_index: 0,
            modals: ModalStack::new(),
            clipboard: SystemClipboard::new(),
            usage_service,
            cwd_display,
            backend_models,
            backend_models_discovered: std::collections::BTreeSet::new(),
            model_discovery_retry_pending: false,
            model_catalog: crate::model_catalog::ModelCatalog::default(),
            model_catalog_error: None,
            model_catalog_retry_pending: false,
            model_catalog_in_flight: false,
            user_config,
            sidebar_visible: true,
            viewport_bounds: (0, 0, 80, 20),
            hit_regions: Vec::new(),
            hovered_tab_index: None,
            hovered_new_tab: false,
            last_ctrl_c_at: None,
            pending_engine_prompts: std::collections::VecDeque::new(),
            pending_terminal_writes: Vec::new(),
        }
    }

    pub fn new_isolated(session_manager: SessionManager, active_session: SessionId) -> Self {
        let history = PromptHistory::open_in_memory_or_empty();
        let search_worker = FileSearchWorker::new();
        let initial_config = session_manager.get_engine_config(&active_session);
        let backend = initial_config
            .as_ref()
            .map(|config| config.backend)
            .unwrap_or_default();
        let usage_service = crate::infra::usage::UsageService::with_agy_bin(
            initial_config.map(|config| config.agy_bin),
        );
        let mut initial_tab = TabState::new(active_session.clone(), String::from("New session"));
        initial_tab.backend = backend;
        let cwd_display = String::from("~/test");
        let backend_models = crate::config::BackendKind::ALL
            .iter()
            .copied()
            .map(|k| {
                (
                    k,
                    crate::infra::backends::BackendRegistry::default_models(k),
                )
            })
            .collect();

        Self {
            session_manager,
            popover: AutocompletePopover::new(),
            search_worker,
            history,
            dirty: true,
            should_quit: false,
            spinner_tick: 0,
            tabs: vec![initial_tab],
            active_tab_index: 0,
            modals: ModalStack::new(),
            clipboard: SystemClipboard::new_isolated(),
            usage_service,
            cwd_display,
            backend_models,
            backend_models_discovered: std::collections::BTreeSet::new(),
            model_discovery_retry_pending: false,
            model_catalog: crate::model_catalog::ModelCatalog::default(),
            model_catalog_error: None,
            model_catalog_retry_pending: false,
            model_catalog_in_flight: false,
            user_config: crate::config::UserConfig::new_isolated(),
            sidebar_visible: true,
            viewport_bounds: (0, 0, 80, 20),
            hit_regions: Vec::new(),
            hovered_tab_index: None,
            hovered_new_tab: false,
            last_ctrl_c_at: None,
            pending_engine_prompts: std::collections::VecDeque::new(),
            pending_terminal_writes: Vec::new(),
        }
    }

    pub fn take_pending_terminal_writes(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.pending_terminal_writes)
    }

    pub fn expire_interrupt_timers(&mut self) -> bool {
        let mut expired = false;
        for tab in &mut self.tabs {
            if tab.expire_interrupt_arm() {
                expired = true;
            }
        }
        expired
    }

    pub fn apply_pending_agent_updates(&mut self) -> bool {
        let updates = self.history.poll_agent_title_updates();
        if updates.is_empty() {
            return false;
        }
        let mut changed = false;
        for (cid, title) in updates {
            let mut matched = false;
            for tab in &mut self.tabs {
                let tab_cid = self
                    .session_manager
                    .get_metadata(&tab.session_id)
                    .and_then(|m| m.conversation_id.clone());
                let can_upgrade = !tab.custom_title
                    && crate::infra::history::TitleSource::Semantic.can_override(tab.title_source);
                if tab_cid.as_deref() == Some(cid.as_str()) && can_upgrade {
                    if tab.title != title {
                        tab.title = title.clone();
                        changed = true;
                    }
                    tab.title_source = crate::infra::history::TitleSource::Semantic;
                    matched = true;
                }
            }
            if matched {
                self.history.rename_session(&cid, &title);
            }
        }
        changed
    }

    pub fn active_model_spec(&self) -> crate::model_spec::ModelSpec {
        self.model_spec_for_tab(self.active_tab_index)
    }

    pub fn model_spec_for_tab(&self, tab_idx: usize) -> crate::model_spec::ModelSpec {
        let Some(tab) = self.tabs.get(tab_idx) else {
            return crate::model_spec::ModelSpec::default();
        };
        let served = tab.served_model.as_deref().unwrap_or("");
        let active = self
            .session_manager
            .get_metadata(&tab.session_id)
            .and_then(|meta| meta.model.clone())
            .unwrap_or_else(|| self.user_config.model.clone());
        crate::model_spec::ModelSpec::resolve_with_catalog(
            &[served, active.as_str()],
            tab.context_window_hint,
            &self.user_config.context_windows,
            Some(&self.model_catalog),
        )
    }

    pub fn set_model_catalog(&mut self, catalog: crate::model_catalog::ModelCatalog) {
        self.model_catalog_in_flight = false;
        self.model_catalog = catalog;
        if !self.model_catalog.is_empty() {
            self.model_catalog_error = None;
        }
        self.dirty = true;
    }

    pub fn set_model_catalog_result(
        &mut self,
        result: Result<crate::model_catalog::ModelCatalog, String>,
    ) {
        self.model_catalog_in_flight = false;
        match result {
            Ok(catalog) if !catalog.is_empty() => {
                self.model_catalog = catalog;
                self.model_catalog_error = None;
            }
            Ok(_) => {}
            Err(err) => {
                self.model_catalog_error = Some(err.clone());
                if self.active_model_spec().usable().is_none() {
                    self.active_tab_mut().status_text = format!("Catalog unavailable: {err}");
                }
            }
        }
        self.dirty = true;
    }

    pub fn request_model_catalog_retry_if_needed(&mut self) {
        if !self.model_catalog.is_empty() || self.model_catalog_in_flight {
            return;
        }
        if (0..self.tabs.len()).any(|idx| self.model_spec_for_tab(idx).usable().is_none()) {
            self.model_catalog_retry_pending = true;
        }
    }

    pub fn take_model_catalog_retry(&mut self) -> bool {
        if !std::mem::take(&mut self.model_catalog_retry_pending) {
            return false;
        }
        if !self.model_catalog.is_empty() || self.model_catalog_in_flight {
            return false;
        }
        self.model_catalog_in_flight = true;
        true
    }

    pub fn set_backend_models(
        &mut self,
        backend: crate::config::BackendKind,
        models: Vec<(String, String)>,
    ) {
        if models.is_empty() {
            return;
        }
        self.backend_models_discovered.insert(backend);
        self.backend_models.insert(backend, models.clone());
        for modal in &mut self.modals.stack {
            if let crate::ui::modal::Modal::ModelEffort(m) = modal {
                m.set_backend_models(backend, models.clone());
            }
        }
        self.dirty = true;
    }

    pub fn request_model_discovery_if_incomplete(&mut self) {
        if self.backend_models_discovered.len() < crate::config::BackendKind::ALL.len() {
            self.model_discovery_retry_pending = true;
        }
    }

    pub fn take_model_discovery_retry(&mut self) -> Vec<crate::config::BackendKind> {
        if !std::mem::take(&mut self.model_discovery_retry_pending) {
            return Vec::new();
        }
        crate::config::BackendKind::ALL
            .iter()
            .copied()
            .filter(|kind| !self.backend_models_discovered.contains(kind))
            .collect()
    }

    pub fn models_for_backend(&self, backend: crate::config::BackendKind) -> &[(String, String)] {
        self.backend_models
            .get(&backend)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn active_model_name(&self) -> String {
        let model = self
            .session_manager
            .get_metadata(self.active_session_id())
            .and_then(|m| m.model.clone())
            .filter(|model| !model.trim().is_empty())
            .unwrap_or_else(|| self.user_config.model.clone());
        crate::config::sanitize_model_id(&model)
    }

    pub fn active_mode_name(&self) -> String {
        self.session_manager
            .get_metadata(self.active_session_id())
            .and_then(|m| m.mode.clone())
            .unwrap_or_else(|| self.user_config.mode.clone())
    }

    pub fn apply_sync_action(&mut self, action: &AppAction) {
        match action {
            AppAction::Interrupt => {
                let _ = self.session_manager.interrupt_active();
            }
            AppAction::SwitchTab(idx) if self.active_tab_index != *idx => {
                self.switch_tab(*idx);
            }
            _ => {}
        }
    }

    pub fn flush_pending_engine_prompts(&mut self) {
        while let Some((sid, prompt)) = self.pending_engine_prompts.pop_front() {
            if let Err(err) = self.session_manager.dispatch_prompt_sync(&sid, prompt) {
                self.handle_prompt_failure(&sid, &err.to_string());
            }
        }
    }

    pub fn active_effort_name(&self) -> String {
        self.session_manager
            .get_metadata(self.active_session_id())
            .and_then(|m| m.effort.clone())
            .unwrap_or_else(|| self.user_config.effort.clone())
    }
}

fn format_cwd_display(cwd_path: &std::path::Path, home_path: Option<&std::path::Path>) -> String {
    let Some(home) = home_path else {
        return cwd_path.display().to_string();
    };
    if let Ok(rel) = cwd_path.strip_prefix(home) {
        let rendered = rel.to_string_lossy().replace('\\', "/");
        return if rendered.is_empty() {
            String::from("~")
        } else {
            format!("~/{}", rendered)
        };
    }
    #[cfg(windows)]
    {
        let cwd_norm = cwd_path.to_string_lossy().replace('\\', "/");
        let home_norm = home.to_string_lossy().replace('\\', "/");
        let home_trimmed = home_norm.trim_end_matches('/');
        if cwd_norm.len() >= home_trimmed.len()
            && cwd_norm.as_bytes()[..home_trimmed.len()]
                .eq_ignore_ascii_case(home_trimmed.as_bytes())
        {
            let rest = &cwd_norm[home_trimmed.len()..];
            if rest.is_empty() {
                return String::from("~");
            }
            if let Some(after_sep) = rest.strip_prefix('/') {
                return if after_sep.is_empty() {
                    String::from("~")
                } else {
                    format!("~/{}", after_sep)
                };
            }
        }
    }
    cwd_path.display().to_string()
}
