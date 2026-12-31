pub mod cli;
pub mod fetch;
pub mod opencode_api;
pub mod stats;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::core::backend::BackendKind;
use crate::core::usage::{OpenCodeStats, StatsState, UsageState, UsageSummary};

#[derive(Debug)]
struct CoalescedFetch<T> {
    in_flight: bool,
    waiters: Vec<(u64, Sender<(u64, T)>)>,
}

impl<T> Default for CoalescedFetch<T> {
    fn default() -> Self {
        Self {
            in_flight: false,
            waiters: Vec::new(),
        }
    }
}

struct CoalescedFetchGuard<T: Clone> {
    state: Arc<Mutex<CoalescedFetch<T>>>,
    interrupted_value: T,
}

impl<T: Clone> Drop for CoalescedFetchGuard<T> {
    fn drop(&mut self) {
        let waiters = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard.in_flight {
                return;
            }
            guard.in_flight = false;
            std::mem::take(&mut guard.waiters)
        };
        for (req_id, waiter) in waiters {
            let _ = waiter.send((req_id, self.interrupted_value.clone()));
        }
    }
}

#[derive(Debug, Default)]
struct UsageServiceInner {
    agy_bin: Option<PathBuf>,
    usage_caches: Mutex<HashMap<BackendKind, (Instant, UsageSummary)>>,
    usage_fetches: Mutex<HashMap<BackendKind, Arc<Mutex<CoalescedFetch<UsageState>>>>>,
    opencode_stats_cache: Mutex<Option<(Instant, OpenCodeStats)>>,
    stats_fetch: Arc<Mutex<CoalescedFetch<StatsState>>>,
}

#[derive(Clone, Debug, Default)]
pub struct UsageService {
    inner: Arc<UsageServiceInner>,
}

impl UsageService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_agy_bin(agy_bin: Option<PathBuf>) -> Self {
        Self {
            inner: Arc::new(UsageServiceInner {
                agy_bin,
                ..UsageServiceInner::default()
            }),
        }
    }

    pub fn cached_for(&self, backend: BackendKind, ttl: Duration) -> Option<UsageSummary> {
        let guard = self
            .inner
            .usage_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .get(&backend)
            .and_then(|(instant, summary)| (instant.elapsed() < ttl).then(|| summary.clone()))
    }

    pub fn clear_cache_for(&self, backend: BackendKind) {
        let mut guard = self
            .inner
            .usage_caches
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard.remove(&backend);
    }

    pub fn fetch_for_async(
        &self,
        backend: BackendKind,
        fallback: Option<UsageSummary>,
        req_id: u64,
        tx: Sender<(u64, UsageState)>,
    ) {
        let slot = {
            let mut map = self
                .inner
                .usage_fetches
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            Arc::clone(map.entry(backend).or_default())
        };
        if !enqueue_waiter(&slot, req_id, tx) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || {
            let interrupted_value = match fallback {
                Some(ref summary) => UsageState::Ready(summary.clone()),
                None => UsageState::Unavailable("Quota worker interrupted.".to_string()),
            };
            let _guard = CoalescedFetchGuard {
                state: Arc::clone(&slot),
                interrupted_value,
            };
            let state = match backend {
                BackendKind::Agy => fetch::execute_fetch(inner.agy_bin.as_deref()),
                BackendKind::OpenCode => opencode_api::execute_fetch(&fallback.unwrap_or_default()),
            };
            if let UsageState::Ready(ref summary) = state {
                let mut cache = inner.usage_caches.lock().unwrap_or_else(|e| e.into_inner());
                cache.insert(backend, (Instant::now(), summary.clone()));
            }
            complete_waiters(&slot, state);
        });
    }

    pub fn cached_agy(&self, ttl: Duration) -> Option<UsageSummary> {
        self.cached_for(BackendKind::Agy, ttl)
    }

    pub fn clear_agy_cache(&self) {
        self.clear_cache_for(BackendKind::Agy);
    }

    pub fn cached_opencode(&self, ttl: Duration) -> Option<UsageSummary> {
        self.cached_for(BackendKind::OpenCode, ttl)
    }

    pub fn clear_opencode_cache(&self) {
        self.clear_cache_for(BackendKind::OpenCode);
    }

    pub fn cached_stats(&self, ttl: Duration) -> Option<OpenCodeStats> {
        let guard = self
            .inner
            .opencode_stats_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        guard
            .as_ref()
            .and_then(|(instant, stats)| (instant.elapsed() < ttl).then(|| stats.clone()))
    }

    pub fn clear_stats_cache(&self) {
        let mut guard = self
            .inner
            .opencode_stats_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        *guard = None;
    }

    pub fn fetch_agy_async(&self, req_id: u64, tx: Sender<(u64, UsageState)>) {
        self.fetch_for_async(BackendKind::Agy, None, req_id, tx);
    }

    pub fn fetch_opencode_async(
        &self,
        fallback: UsageSummary,
        req_id: u64,
        tx: Sender<(u64, UsageState)>,
    ) {
        self.fetch_for_async(BackendKind::OpenCode, Some(fallback), req_id, tx);
    }

    pub fn fetch_stats_async(&self, req_id: u64, tx: Sender<(u64, StatsState)>) {
        if !enqueue_waiter(&self.inner.stats_fetch, req_id, tx) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        std::thread::spawn(move || {
            let _guard = CoalescedFetchGuard {
                state: Arc::clone(&inner.stats_fetch),
                interrupted_value: StatsState::Unavailable("Stats worker interrupted".to_string()),
            };
            let state = stats::execute_stats_fetch();
            if let StatsState::Ready(ref stats) = state {
                let mut cache = inner
                    .opencode_stats_cache
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                *cache = Some((Instant::now(), stats.clone()));
            }
            complete_waiters(&inner.stats_fetch, state);
        });
    }
}

fn enqueue_waiter<T>(slot: &Mutex<CoalescedFetch<T>>, req_id: u64, tx: Sender<(u64, T)>) -> bool {
    let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
    state.waiters.push((req_id, tx));
    if state.in_flight {
        return false;
    }
    state.in_flight = true;
    true
}

fn complete_waiters<T: Clone>(slot: &Mutex<CoalescedFetch<T>>, result: T) {
    let waiters = {
        let mut state = slot.lock().unwrap_or_else(|e| e.into_inner());
        state.in_flight = false;
        std::mem::take(&mut state.waiters)
    };
    for (req_id, waiter) in waiters {
        let _ = waiter.send((req_id, result.clone()));
    }
}
