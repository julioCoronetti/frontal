use std::collections::HashSet;
use std::sync::mpsc::Sender as StdSender;
use std::time::Duration;

use tokio::sync::mpsc;

use super::{
    agent::{self, query_agent_conversation_title_with_source_at},
    transcript::{self, load_transcript_blocks_and_usage},
    BackendAdapter, ExternalHydration, ExternalStoragePaths,
};
use crate::core::backend::BackendKind;
use crate::core::history::{SessionRecord, TelemetrySnapshot, TitleSource};
use crate::core::model_catalog::ModelCatalog;
use crate::core::protocol::{SessionEnvelope, SessionId};
use crate::core::usage::{OpenCodeStats, StatsState, UsageState, UsageSummary};
use crate::infra::engine::{AcpEngine, FrontalEngine};
use crate::infra::transport::{EngineConfig, EngineError};
use crate::infra::usage::UsageService;

pub struct AgyAdapter;

impl BackendAdapter for AgyAdapter {
    fn owns_session_id(&self, _conversation_id: &str) -> bool {
        false
    }

    fn split_model_effort(&self, raw_model: &str) -> (String, Option<String>) {
        if BackendKind::Agy.descriptor().is_model_compatible(raw_model) {
            let (base, effort) = EngineConfig::split_model_effort(raw_model);
            (base.to_string(), effort.map(str::to_string))
        } else {
            (raw_model.to_string(), None)
        }
    }

    fn default_models(&self) -> Vec<(String, String)> {
        EngineConfig::default_fallback_models()
    }

    async fn fetch_models(&self, config: EngineConfig) -> Vec<(String, String)> {
        EngineConfig::fetch_available_models(&config.agy_bin).await
    }

    fn load_model_catalog(&self) -> ModelCatalog {
        ModelCatalog::default()
    }

    async fn spawn_engine(
        &self,
        session_id: SessionId,
        config: EngineConfig,
        tx: mpsc::Sender<SessionEnvelope>,
    ) -> Result<FrontalEngine, EngineError> {
        Ok(FrontalEngine::Acp(Box::new(
            AcpEngine::spawn(session_id, config, tx).await?,
        )))
    }

    async fn compact_session(
        &self,
        config: &EngineConfig,
        conversation_id: &str,
    ) -> Result<String, String> {
        super::compact::run_agy_compact(
            &config.agy_bin,
            config.cwd.as_deref(),
            conversation_id,
            super::compact::DEFAULT_COMPACT_TIMEOUT,
        )
        .await
    }

    fn external_title(&self, conv_id: &str) -> Option<(String, TitleSource)> {
        agent::default_agent_db_path()
            .and_then(|path| query_agent_conversation_title_with_source_at(&path, conv_id))
    }

    fn load_external_sessions(&self, paths: ExternalStoragePaths<'_>) -> Vec<SessionRecord> {
        paths
            .agent_db
            .map(agent::load_agent_conversations_at)
            .unwrap_or_default()
    }

    fn enrich_external_session(
        &self,
        record: &mut SessionRecord,
        probed_empty: &mut HashSet<String>,
    ) -> bool {
        if record.model.is_some() {
            return false;
        }
        let Some(ref cid) = record.conversation_id else {
            return false;
        };
        if probed_empty.contains(cid) {
            return false;
        }
        if let Some(snapshot) = transcript::load_usage(cid) {
            if let Some(raw_model) = snapshot.model.as_deref() {
                let (base, effort) = self.split_model_effort(raw_model);
                if !base.is_empty() {
                    record.model = Some(base);
                }
                if let Some(eff) = effort {
                    record.effort = Some(eff);
                }
            }
        }
        if record.model.is_none() {
            probed_empty.insert(cid.clone());
        }
        true
    }

    fn load_external_hydration(&self, conv_id: &str, _need_messages: bool) -> ExternalHydration {
        let (blocks, telemetry) = load_transcript_blocks_and_usage(conv_id);
        let title = self.external_title(conv_id);
        ExternalHydration {
            blocks,
            messages: Vec::new(),
            title,
            telemetry,
            model: None,
            effort: None,
        }
    }

    fn load_external_telemetry(&self, conv_id: &str) -> Option<TelemetrySnapshot> {
        transcript::load_usage(conv_id)
    }

    fn merge_telemetry(
        &self,
        local: Option<TelemetrySnapshot>,
        fallback: Option<TelemetrySnapshot>,
    ) -> Option<TelemetrySnapshot> {
        match (local, fallback) {
            (Some(mut l), Some(f)) => {
                let external_newer = f.turns > l.turns || (l.turns == 0 && f.steps > l.steps);
                if external_newer {
                    let same_model = match (&l.model, &f.model) {
                        (Some(lm), Some(fm)) if !fm.trim().is_empty() => {
                            lm.trim().eq_ignore_ascii_case(fm.trim())
                        }
                        _ => true,
                    };
                    return Some(TelemetrySnapshot {
                        last: f.last,
                        accumulated: f.accumulated,
                        steps: f.steps,
                        turns: f.turns,
                        duration_millis: f.duration_millis,
                        context_window: same_model.then_some(l.context_window).flatten(),
                        model: f.model.or(l.model),
                    });
                }
                backfill_usage(&mut l.last, f.last);
                backfill_usage(&mut l.accumulated, f.accumulated);
                if l.duration_millis.is_none() {
                    l.duration_millis = f.duration_millis;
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
        conv_id: &str,
        title: &str,
        paths: ExternalStoragePaths<'_>,
    ) {
        if let Some(adb) = paths.agent_db {
            let _ = agent::update_agent_conversation_title_at(adb, conv_id, title);
        }
    }

    fn should_delete_external_session(
        &self,
        _conv_id: &str,
        _paths: ExternalStoragePaths<'_>,
    ) -> bool {
        false
    }

    fn delete_external_session(&self, _conv_id: &str) {}

    fn external_timestamp_at(&self, conv_id: &str, paths: ExternalStoragePaths<'_>) -> Option<i64> {
        paths
            .agent_db
            .and_then(|adb| agent::query_agent_conversation_timestamp_at(adb, conv_id))
    }

    fn external_summary_at(
        &self,
        conv_id: &str,
        paths: ExternalStoragePaths<'_>,
    ) -> Option<(Option<String>, TitleSource, Option<i64>)> {
        let adb = paths.agent_db?;
        let (queried_title, ts) = agent::query_agent_summary_at(adb, conv_id);
        let (t, src) = match queried_title {
            Some((title, source)) => (Some(title), source),
            None => (None, TitleSource::Default),
        };
        Some((t, src, (ts > 0).then_some(ts)))
    }

    fn allow_stats_cli(&self, _allow_network: bool) -> bool {
        false
    }

    fn cached_usage(&self, service: &UsageService, ttl: Duration) -> Option<UsageSummary> {
        service.cached_for(BackendKind::Agy, ttl)
    }

    fn clear_usage_cache(&self, service: &UsageService) {
        service.clear_cache_for(BackendKind::Agy);
    }

    fn fetch_usage_async(
        &self,
        service: &UsageService,
        _fallback: Option<UsageSummary>,
        req_id: u64,
        tx: StdSender<(u64, UsageState)>,
    ) {
        service.fetch_for_async(BackendKind::Agy, None, req_id, tx);
    }

    fn cached_stats(&self, _service: &UsageService, _ttl: Duration) -> Option<OpenCodeStats> {
        None
    }

    fn clear_stats_cache(&self, _service: &UsageService) {}

    fn fetch_stats_async(
        &self,
        _service: &UsageService,
        req_id: u64,
        tx: StdSender<(u64, StatsState)>,
    ) {
        let _ = tx.send((req_id, StatsState::Unavailable("Unsupported".to_string())));
    }
}

fn backfill_usage(target: &mut crate::protocol::TokenUsage, fallback: crate::protocol::TokenUsage) {
    if target.effective_total() == 0 && fallback.effective_total() > 0 {
        *target = fallback;
        return;
    }
    if target.input_tokens == 0 {
        target.input_tokens = fallback.input_tokens;
    }
    if target.output_tokens == 0 {
        target.output_tokens = fallback.output_tokens;
    }
    if target.thinking_tokens == 0 {
        target.thinking_tokens = fallback.thinking_tokens;
    }
    if target.cache_read_tokens == 0 {
        target.cache_read_tokens = fallback.cache_read_tokens;
    }
}
