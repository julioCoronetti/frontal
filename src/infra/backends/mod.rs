pub mod agent;
pub mod agy;
pub mod compact;
pub mod opencode;
pub mod opencode_store;
pub mod transcript;

use std::collections::HashSet;
use std::future::Future;
use std::path::Path;
use std::sync::mpsc::Sender as StdSender;
use std::time::Duration;

use tokio::sync::mpsc;

use crate::core::backend::{BackendKind, SessionKey};
use crate::core::history::{
    SessionRecord, StoredMessage, TelemetrySnapshot, TitleSource, TranscriptBlock,
};
use crate::core::model_catalog::ModelCatalog;
use crate::core::protocol::{SessionEnvelope, SessionId};
use crate::core::usage::{OpenCodeStats, StatsState, UsageState, UsageSummary};
use crate::infra::engine::FrontalEngine;
use crate::infra::transport::{EngineConfig, EngineError};
use crate::infra::usage::UsageService;

#[derive(Clone, Copy, Default)]
pub struct ExternalStoragePaths<'a> {
    pub agent_db: Option<&'a Path>,
    pub opencode_db: Option<&'a Path>,
}

impl ExternalStoragePaths<'_> {
    pub fn has_any(&self) -> bool {
        self.agent_db.is_some() || self.opencode_db.is_some()
    }
}

#[derive(Default)]
pub struct ExternalHydration {
    pub blocks: Vec<TranscriptBlock>,
    pub messages: Vec<StoredMessage>,
    pub title: Option<(String, TitleSource)>,
    pub telemetry: Option<TelemetrySnapshot>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

pub trait BackendAdapter: Sync {
    fn owns_session_id(&self, conversation_id: &str) -> bool;

    fn split_model_effort(&self, raw_model: &str) -> (String, Option<String>);

    fn default_models(&self) -> Vec<(String, String)>;

    fn fetch_models(
        &self,
        config: EngineConfig,
    ) -> impl Future<Output = Vec<(String, String)>> + Send;

    fn load_model_catalog(&self) -> ModelCatalog;

    fn spawn_engine(
        &self,
        session_id: SessionId,
        config: EngineConfig,
        tx: mpsc::Sender<SessionEnvelope>,
    ) -> impl Future<Output = Result<FrontalEngine, EngineError>> + Send;

    fn compact_session(
        &self,
        config: &EngineConfig,
        conversation_id: &str,
    ) -> impl Future<Output = Result<String, String>> + Send;

    fn external_title(&self, conv_id: &str) -> Option<(String, TitleSource)>;

    fn load_external_sessions(&self, paths: ExternalStoragePaths<'_>) -> Vec<SessionRecord>;

    fn enrich_external_session(
        &self,
        record: &mut SessionRecord,
        probed_empty: &mut HashSet<String>,
    ) -> bool;

    fn load_external_hydration(&self, conv_id: &str, need_messages: bool) -> ExternalHydration;

    fn load_external_telemetry(&self, conv_id: &str) -> Option<TelemetrySnapshot>;

    fn merge_telemetry(
        &self,
        local: Option<TelemetrySnapshot>,
        fallback: Option<TelemetrySnapshot>,
    ) -> Option<TelemetrySnapshot>;

    fn rename_external_title_at(&self, conv_id: &str, title: &str, paths: ExternalStoragePaths<'_>);

    fn should_delete_external_session(
        &self,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> bool;

    fn delete_external_session(&self, conv_id: &str);

    fn external_timestamp_at(&self, conv_id: &str, paths: ExternalStoragePaths<'_>) -> Option<i64>;

    fn external_summary_at(
        &self,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> Option<(Option<String>, TitleSource, Option<i64>)>;

    fn allow_stats_cli(&self, allow_network: bool) -> bool;

    fn cached_usage(&self, service: &UsageService, ttl: Duration) -> Option<UsageSummary>;

    fn clear_usage_cache(&self, service: &UsageService);

    fn fetch_usage_async(
        &self,
        service: &UsageService,
        fallback: Option<UsageSummary>,
        req_id: u64,
        tx: StdSender<(u64, UsageState)>,
    );

    fn cached_stats(&self, service: &UsageService, ttl: Duration) -> Option<OpenCodeStats>;

    fn clear_stats_cache(&self, service: &UsageService);

    fn fetch_stats_async(
        &self,
        service: &UsageService,
        req_id: u64,
        tx: StdSender<(u64, StatsState)>,
    );
}

pub struct BackendRegistry;

impl BackendRegistry {
    fn owns_session_id(kind: BackendKind, conversation_id: &str) -> bool {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.owns_session_id(conversation_id),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.owns_session_id(conversation_id),
        }
    }

    pub fn is_session_compatible(kind: BackendKind, conversation_id: &str) -> bool {
        if conversation_id.trim().is_empty() {
            return false;
        }
        if kind == BackendKind::default() {
            !BackendKind::ALL
                .iter()
                .any(|&other| other != kind && Self::owns_session_id(other, conversation_id))
        } else {
            Self::owns_session_id(kind, conversation_id)
        }
    }

    pub fn infer_backend_for_conversation(
        conversation_id: Option<&str>,
        explicit: Option<BackendKind>,
    ) -> BackendKind {
        if let Some(kind) = explicit {
            return kind;
        }
        let Some(id) = conversation_id else {
            return BackendKind::default();
        };
        BackendKind::ALL
            .iter()
            .copied()
            .find(|&kind| Self::owns_session_id(kind, id))
            .unwrap_or_default()
    }

    pub fn split_model_effort(kind: BackendKind, raw_model: &str) -> (String, Option<String>) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.split_model_effort(raw_model),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.split_model_effort(raw_model),
        }
    }

    pub fn default_models(kind: BackendKind) -> Vec<(String, String)> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.default_models(),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.default_models(),
        }
    }

    pub async fn fetch_models(kind: BackendKind, config: EngineConfig) -> Vec<(String, String)> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.fetch_models(config).await,
            BackendKind::OpenCode => opencode::OpenCodeAdapter.fetch_models(config).await,
        }
    }

    pub fn spawn_model_discovery(
        base_config: Option<EngineConfig>,
        tx: mpsc::Sender<(BackendKind, Vec<(String, String)>)>,
    ) {
        Self::spawn_model_discovery_for(BackendKind::ALL, base_config, tx);
    }

    pub fn spawn_model_discovery_for(
        backends: &[BackendKind],
        base_config: Option<EngineConfig>,
        tx: mpsc::Sender<(BackendKind, Vec<(String, String)>)>,
    ) {
        let base = base_config.unwrap_or_default();
        for &kind in backends {
            let tx_clone = tx.clone();
            let cfg = base.clone();
            tokio::spawn(async move {
                let models = Self::fetch_models(kind, cfg).await;
                let _ = tx_clone.send((kind, models)).await;
            });
        }
    }

    pub fn load_combined_model_catalog() -> ModelCatalog {
        Self::load_combined_model_catalog_detailed().unwrap_or_default()
    }

    pub fn load_combined_model_catalog_detailed() -> Result<ModelCatalog, String> {
        let mut combined = ModelCatalog::default();
        let mut last_err: Option<String> = None;
        for &kind in BackendKind::ALL {
            let result = match kind {
                BackendKind::Agy => Ok(agy::AgyAdapter.load_model_catalog()),
                BackendKind::OpenCode => crate::infra::model_catalog::load_default_detailed(),
            };
            match result {
                Ok(catalog) => combined.merge(catalog),
                Err(err) => last_err = Some(err),
            }
        }
        if combined.is_empty() {
            if let Some(err) = last_err {
                return Err(err);
            }
        }
        Ok(combined)
    }

    pub fn spawn_model_catalog_load(tx: mpsc::Sender<Result<ModelCatalog, String>>) {
        tokio::spawn(async move {
            let mut last_result = Err(String::from("catalog load failed"));
            for attempt in 0..3 {
                let result =
                    tokio::task::spawn_blocking(Self::load_combined_model_catalog_detailed)
                        .await
                        .unwrap_or_else(|err| Err(format!("catalog task failed: {err}")));
                if let Ok(ref catalog) = result {
                    if !catalog.is_empty() {
                        let _ = tx.send(result).await;
                        return;
                    }
                }
                last_result = result;
                if attempt < 2 {
                    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                }
            }
            let _ = tx.send(last_result).await;
        });
    }

    pub async fn spawn_engine(
        session_id: SessionId,
        config: EngineConfig,
        tx: mpsc::Sender<SessionEnvelope>,
    ) -> Result<FrontalEngine, EngineError> {
        match config.backend {
            BackendKind::Agy => agy::AgyAdapter.spawn_engine(session_id, config, tx).await,
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter
                    .spawn_engine(session_id, config, tx)
                    .await
            }
        }
    }

    pub fn external_title(kind: BackendKind, conv_id: &str) -> Option<(String, TitleSource)> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.external_title(conv_id),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.external_title(conv_id),
        }
    }

    pub fn load_all_external_sessions(paths: ExternalStoragePaths<'_>) -> Vec<SessionRecord> {
        let mut records = Vec::new();
        for &kind in BackendKind::ALL {
            let batch = match kind {
                BackendKind::Agy => agy::AgyAdapter.load_external_sessions(paths),
                BackendKind::OpenCode => opencode::OpenCodeAdapter.load_external_sessions(paths),
            };
            for rec in batch {
                if let Some(ref cid) = rec.conversation_id {
                    if records.iter().any(|existing: &SessionRecord| {
                        existing.conversation_id.as_deref() == Some(cid)
                    }) {
                        continue;
                    }
                }
                records.push(rec);
            }
        }
        records
    }

    pub fn enrich_external_session(
        record: &mut SessionRecord,
        probed_empty: &mut HashSet<String>,
    ) -> bool {
        match record.effective_backend() {
            BackendKind::Agy => agy::AgyAdapter.enrich_external_session(record, probed_empty),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.enrich_external_session(record, probed_empty)
            }
        }
    }

    pub fn load_external_hydration(
        kind: BackendKind,
        conv_id: &str,
        need_messages: bool,
    ) -> ExternalHydration {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.load_external_hydration(conv_id, need_messages),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.load_external_hydration(conv_id, need_messages)
            }
        }
    }

    pub fn load_external_telemetry(kind: BackendKind, conv_id: &str) -> Option<TelemetrySnapshot> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.load_external_telemetry(conv_id),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.load_external_telemetry(conv_id),
        }
    }

    pub fn merge_telemetry(
        kind: BackendKind,
        local: Option<TelemetrySnapshot>,
        fallback: Option<TelemetrySnapshot>,
    ) -> Option<TelemetrySnapshot> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.merge_telemetry(local, fallback),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.merge_telemetry(local, fallback),
        }
    }

    pub fn rename_external_title_at(
        kind: BackendKind,
        conv_id: &str,
        title: &str,
        paths: ExternalStoragePaths<'_>,
    ) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.rename_external_title_at(conv_id, title, paths),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.rename_external_title_at(conv_id, title, paths)
            }
        }
    }

    pub fn should_delete_external_session(
        key: &SessionKey,
        paths: ExternalStoragePaths<'_>,
    ) -> bool {
        match key.backend {
            BackendKind::Agy => agy::AgyAdapter.should_delete_external_session(&key.id, paths),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.should_delete_external_session(&key.id, paths)
            }
        }
    }

    pub fn delete_external_session(key: &SessionKey) {
        match key.backend {
            BackendKind::Agy => agy::AgyAdapter.delete_external_session(&key.id),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.delete_external_session(&key.id),
        }
    }

    pub fn external_timestamp_at(
        kind: BackendKind,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> Option<i64> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.external_timestamp_at(conv_id, paths),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.external_timestamp_at(conv_id, paths)
            }
        }
    }

    pub fn external_summary_at(
        kind: BackendKind,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> Option<(Option<String>, TitleSource, Option<i64>)> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.external_summary_at(conv_id, paths),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.external_summary_at(conv_id, paths),
        }
    }

    pub fn allow_stats_cli(kind: BackendKind, allow_network: bool) -> bool {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.allow_stats_cli(allow_network),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.allow_stats_cli(allow_network),
        }
    }

    pub fn cached_usage(
        kind: BackendKind,
        service: &UsageService,
        ttl: Duration,
    ) -> Option<UsageSummary> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.cached_usage(service, ttl),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.cached_usage(service, ttl),
        }
    }

    pub fn clear_usage_cache(kind: BackendKind, service: &UsageService) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.clear_usage_cache(service),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.clear_usage_cache(service),
        }
    }

    pub fn fetch_usage_async(
        kind: BackendKind,
        service: &UsageService,
        fallback: Option<UsageSummary>,
        req_id: u64,
        tx: StdSender<(u64, UsageState)>,
    ) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.fetch_usage_async(service, fallback, req_id, tx),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.fetch_usage_async(service, fallback, req_id, tx)
            }
        }
    }

    pub fn cached_stats(
        kind: BackendKind,
        service: &UsageService,
        ttl: Duration,
    ) -> Option<OpenCodeStats> {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.cached_stats(service, ttl),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.cached_stats(service, ttl),
        }
    }

    pub fn clear_stats_cache(kind: BackendKind, service: &UsageService) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.clear_stats_cache(service),
            BackendKind::OpenCode => opencode::OpenCodeAdapter.clear_stats_cache(service),
        }
    }

    pub fn fetch_stats_async(
        kind: BackendKind,
        service: &UsageService,
        req_id: u64,
        tx: StdSender<(u64, StatsState)>,
    ) {
        match kind {
            BackendKind::Agy => agy::AgyAdapter.fetch_stats_async(service, req_id, tx),
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter.fetch_stats_async(service, req_id, tx)
            }
        }
    }

    pub async fn compact_session(
        kind: BackendKind,
        config: &EngineConfig,
        conversation_id: &str,
    ) -> Result<String, String> {
        match kind {
            BackendKind::Agy => {
                agy::AgyAdapter
                    .compact_session(config, conversation_id)
                    .await
            }
            BackendKind::OpenCode => {
                opencode::OpenCodeAdapter
                    .compact_session(config, conversation_id)
                    .await
            }
        }
    }
}
