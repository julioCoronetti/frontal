use std::collections::HashSet;
use std::sync::mpsc::Sender as StdSender;
use std::time::Duration;

use tokio::sync::mpsc;

use super::{opencode_store as opencode, BackendAdapter, ExternalHydration, ExternalStoragePaths};
use crate::core::backend::BackendKind;
use crate::core::history::{SessionRecord, TelemetrySnapshot, TitleSource};
use crate::core::model_catalog::ModelCatalog;
use crate::core::protocol::{SessionEnvelope, SessionId};
use crate::core::usage::{OpenCodeStats, StatsState, UsageState, UsageSummary};
use crate::infra::engine::{FrontalEngine, OpenCodeEngine};
use crate::infra::transport::{
    delete_opencode_session, fetch_opencode_models, is_valid_opencode_session_id, EngineConfig,
    EngineError,
};
use crate::infra::usage::UsageService;

pub struct OpenCodeAdapter;

impl BackendAdapter for OpenCodeAdapter {
    fn owns_session_id(&self, conversation_id: &str) -> bool {
        conversation_id.starts_with("ses_")
    }

    fn split_model_effort(&self, raw_model: &str) -> (String, Option<String>) {
        (raw_model.to_string(), None)
    }

    fn default_models(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    async fn fetch_models(&self, config: EngineConfig) -> Vec<(String, String)> {
        fetch_opencode_models(&config.opencode_bin).await
    }

    fn load_model_catalog(&self) -> ModelCatalog {
        crate::infra::model_catalog::load_default()
    }

    async fn spawn_engine(
        &self,
        session_id: SessionId,
        config: EngineConfig,
        tx: mpsc::Sender<SessionEnvelope>,
    ) -> Result<FrontalEngine, EngineError> {
        Ok(FrontalEngine::OpenCode(Box::new(OpenCodeEngine::new(
            session_id, config, tx,
        ))))
    }

    async fn compact_session(
        &self,
        _config: &EngineConfig,
        _conversation_id: &str,
    ) -> Result<String, String> {
        match BackendKind::OpenCode.descriptor().compact_policy {
            crate::core::backend::CompactPolicy::AutoManaged(notice) => Err(notice.to_string()),
            crate::core::backend::CompactPolicy::ManualRespawn => {
                Err(String::from("OpenCode manual compaction is unavailable."))
            }
        }
    }

    fn external_title(&self, conv_id: &str) -> Option<(String, TitleSource)> {
        opencode::query_opencode_title(conv_id).map(|t| (t, TitleSource::Semantic))
    }

    fn load_external_sessions(&self, paths: ExternalStoragePaths<'_>) -> Vec<SessionRecord> {
        paths
            .opencode_db
            .map(opencode::load_opencode_conversations_at)
            .unwrap_or_default()
    }

    fn enrich_external_session(
        &self,
        _record: &mut SessionRecord,
        _probed_empty: &mut HashSet<String>,
    ) -> bool {
        false
    }

    fn load_external_hydration(&self, conv_id: &str, need_messages: bool) -> ExternalHydration {
        let oc = opencode::load_opencode_hydration(conv_id, need_messages);
        let telemetry = oc
            .usage
            .map(|(usage, model, duration_millis)| TelemetrySnapshot {
                last: usage,
                accumulated: usage,
                steps: 0,
                turns: 0,
                duration_millis,
                context_window: None,
                model,
            });
        let (model, effort) = oc.model;
        ExternalHydration {
            blocks: Vec::new(),
            messages: oc.messages,
            title: oc.title.map(|t| (t, TitleSource::Semantic)),
            telemetry,
            model,
            effort,
        }
    }

    fn load_external_telemetry(&self, conv_id: &str) -> Option<TelemetrySnapshot> {
        opencode::load_usage(conv_id).map(|(usage, model, duration_millis)| TelemetrySnapshot {
            last: usage,
            accumulated: usage,
            steps: 0,
            turns: 0,
            duration_millis,
            context_window: None,
            model,
        })
    }

    fn merge_telemetry(
        &self,
        local: Option<TelemetrySnapshot>,
        fallback: Option<TelemetrySnapshot>,
    ) -> Option<TelemetrySnapshot> {
        match (local, fallback) {
            (Some(mut l), Some(f)) => {
                if f.last.effective_total() > 0
                    && (f.last.effective_total() != l.last.effective_total()
                        || f.accumulated.effective_total() > l.accumulated.effective_total())
                {
                    let accumulated =
                        if f.accumulated.effective_total() > l.accumulated.effective_total() {
                            f.accumulated
                        } else {
                            l.accumulated
                        };
                    return Some(TelemetrySnapshot {
                        last: f.last,
                        accumulated,
                        steps: l.steps,
                        turns: l.turns,
                        duration_millis: f.duration_millis.or(l.duration_millis),
                        context_window: l.context_window,
                        model: f.model.or(l.model),
                    });
                }
                if l.model
                    .as_deref()
                    .map(|m| m.trim().is_empty())
                    .unwrap_or(true)
                {
                    l.model = f.model;
                }
                Some(l)
            }
            (Some(l), None) => Some(l),
            (None, Some(f)) => Some(f),
            (None, None) => None,
        }
    }

    fn rename_external_title_at(
        &self,
        _conv_id: &str,
        _title: &str,
        _paths: ExternalStoragePaths<'_>,
    ) {
    }

    fn should_delete_external_session(
        &self,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> bool {
        paths.opencode_db.is_some() && is_valid_opencode_session_id(conv_id)
    }

    fn delete_external_session(&self, conv_id: &str) {
        if is_valid_opencode_session_id(conv_id) {
            let _ = delete_opencode_session(conv_id);
        }
    }

    fn external_timestamp_at(&self, conv_id: &str, paths: ExternalStoragePaths<'_>) -> Option<i64> {
        paths
            .opencode_db
            .and_then(|odb| opencode::query_opencode_timestamp_at(odb, conv_id))
    }

    fn external_summary_at(
        &self,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> Option<(Option<String>, TitleSource, Option<i64>)> {
        let odb = paths.opencode_db?;
        let (queried_title, ts) = opencode::query_opencode_summary_at(odb, conv_id);
        let src = if queried_title.is_some() {
            TitleSource::Semantic
        } else {
            TitleSource::Default
        };
        Some((queried_title, src, (ts > 0).then_some(ts)))
    }

    fn allow_stats_cli(&self, allow_network: bool) -> bool {
        allow_network || std::env::var_os("FRONTAL_OPENCODE_BIN").is_some()
    }

    fn cached_usage(&self, service: &UsageService, ttl: Duration) -> Option<UsageSummary> {
        service.cached_for(BackendKind::OpenCode, ttl)
    }

    fn clear_usage_cache(&self, service: &UsageService) {
        service.clear_cache_for(BackendKind::OpenCode);
    }

    fn fetch_usage_async(
        &self,
        service: &UsageService,
        fallback: Option<UsageSummary>,
        req_id: u64,
        tx: StdSender<(u64, UsageState)>,
    ) {
        service.fetch_for_async(BackendKind::OpenCode, fallback, req_id, tx);
    }

    fn cached_stats(&self, service: &UsageService, ttl: Duration) -> Option<OpenCodeStats> {
        service.cached_stats(ttl)
    }

    fn clear_stats_cache(&self, service: &UsageService) {
        service.clear_stats_cache();
    }

    fn fetch_stats_async(
        &self,
        service: &UsageService,
        req_id: u64,
        tx: StdSender<(u64, StatsState)>,
    ) {
        service.fetch_stats_async(req_id, tx);
    }
}
