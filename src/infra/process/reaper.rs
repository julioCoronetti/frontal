use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex as StdMutex, OnceLock};
use std::time::{Duration, Instant};

use super::os;
use super::ProcessSignal;

pub(super) enum ReaperCmd {
    Schedule {
        pgid: i32,
        deadline: Instant,
    },
    #[cfg(windows)]
    ReleaseJob(os::OwnedJobRef),
    Drain {
        done: std::sync::mpsc::SyncSender<bool>,
    },
    EscalatePending(std::sync::mpsc::SyncSender<()>),
    Wake,
}

pub(super) type ReaperEntry = (u64, std::sync::mpsc::Sender<ReaperCmd>);
pub(super) type ReaperCell = StdMutex<Option<ReaperEntry>>;

static ACTIVE_CHILD_PGIDS: OnceLock<StdMutex<HashSet<i32>>> = OnceLock::new();
static REAPER_TX: OnceLock<ReaperCell> = OnceLock::new();
static NEXT_REAPER_GEN: AtomicU64 = AtomicU64::new(1);
pub(super) static HAS_DRAIN_WAITERS: AtomicBool = AtomicBool::new(false);

pub(super) fn active_pgids() -> &'static StdMutex<HashSet<i32>> {
    ACTIVE_CHILD_PGIDS.get_or_init(|| StdMutex::new(HashSet::new()))
}

pub(super) fn reaper_cell() -> &'static ReaperCell {
    REAPER_TX.get_or_init(|| StdMutex::new(None))
}

pub(super) fn existing_reaper_sender() -> Option<ReaperEntry> {
    REAPER_TX
        .get()
        .and_then(|cell| cell.lock().ok())
        .and_then(|guard| guard.clone())
}

pub(super) fn clear_reaper_sender(gen_id: u64) {
    if let Some(cell) = REAPER_TX.get() {
        if let Ok(mut guard) = cell.lock() {
            if matches!(guard.as_ref(), Some((cur, _)) if *cur == gen_id) {
                *guard = None;
            }
        }
    }
}

pub(super) fn reaper_sender() -> Option<ReaperEntry> {
    let mut guard = reaper_cell().lock().ok()?;
    if let Some(entry) = guard.as_ref() {
        return Some(entry.clone());
    }
    let (tx, rx) = std::sync::mpsc::channel::<ReaperCmd>();
    let gen_id = NEXT_REAPER_GEN.fetch_add(1, Ordering::Relaxed);
    match std::thread::Builder::new()
        .name(String::from("frontal-pgid-reaper"))
        .spawn(move || run_pgid_reaper(rx))
    {
        Ok(_) => {
            *guard = Some((gen_id, tx.clone()));
            Some((gen_id, tx))
        }
        Err(_) => None,
    }
}

fn reaper_drained(queue: &mut BinaryHeap<Reverse<(Instant, i32)>>) -> bool {
    active_pgids().lock().is_ok_and(|set| {
        queue.retain(|Reverse((_, pgid))| set.contains(pgid));
        queue.is_empty() && set.is_empty()
    })
}

fn run_pgid_reaper(rx: std::sync::mpsc::Receiver<ReaperCmd>) {
    let mut queue: BinaryHeap<Reverse<(Instant, i32)>> = BinaryHeap::new();
    let mut drain_waiters: Vec<std::sync::mpsc::SyncSender<bool>> = Vec::new();
    loop {
        let now = Instant::now();
        while let Some(&Reverse((deadline, _))) = queue.peek() {
            if deadline > now {
                break;
            }
            if let Some(Reverse((_, pgid))) = queue.pop() {
                if take_registered_pgid(pgid) {
                    os::signal_group(pgid, ProcessSignal::Kill);
                    let _ = os::take_job_for_release(pgid);
                }
            }
        }
        if !drain_waiters.is_empty() && reaper_drained(&mut queue) {
            HAS_DRAIN_WAITERS.store(false, Ordering::Release);
            for waiter in drain_waiters.drain(..) {
                let _ = waiter.send(true);
            }
        }
        let msg = if let Some(&Reverse((deadline, _))) = queue.peek() {
            let wait = deadline.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(cmd) => Ok(cmd),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            rx.recv().map_err(|_| ())
        };
        match msg {
            Ok(ReaperCmd::Schedule { pgid, deadline }) => {
                queue.push(Reverse((deadline, pgid)));
            }
            #[cfg(windows)]
            Ok(ReaperCmd::ReleaseJob(job)) => {
                drop(job);
            }
            Ok(ReaperCmd::Drain { done }) => {
                if reaper_drained(&mut queue) {
                    let _ = done.send(true);
                } else {
                    drain_waiters.push(done);
                    HAS_DRAIN_WAITERS.store(true, Ordering::Release);
                }
            }
            Ok(ReaperCmd::EscalatePending(ack)) => {
                queue.clear();
                drain_and_sigkill_active_pgids();
                HAS_DRAIN_WAITERS.store(false, Ordering::Release);
                for waiter in drain_waiters.drain(..) {
                    let _ = waiter.send(false);
                }
                let _ = ack.send(());
            }
            Ok(ReaperCmd::Wake) => {}
            Err(()) => break,
        }
    }
    HAS_DRAIN_WAITERS.store(false, Ordering::Release);
}

pub fn register_child_pgid(pgid: i32) {
    if pgid > 0 {
        if let Ok(mut set) = active_pgids().lock() {
            set.insert(pgid);
        }
    }
}

pub fn unregister_child_pgid(pgid: i32) {
    if pgid > 0 {
        let became_empty = if let Ok(mut set) = active_pgids().lock() {
            set.remove(&pgid) && set.is_empty()
        } else {
            false
        };
        #[cfg(windows)]
        if let Some(job) = os::take_job_for_release(pgid) {
            if let Some((_, tx)) = existing_reaper_sender() {
                let _ = tx.send(ReaperCmd::ReleaseJob(job));
            }
        }
        if became_empty && HAS_DRAIN_WAITERS.load(Ordering::Acquire) {
            if let Some((_, tx)) = existing_reaper_sender() {
                let _ = tx.send(ReaperCmd::Wake);
            }
        }
    }
}

pub(super) fn take_registered_pgid(pgid: i32) -> bool {
    if pgid > 0 {
        if let Ok(mut set) = active_pgids().lock() {
            return set.remove(&pgid);
        }
    }
    false
}

fn signal_pgids(pgids: Vec<i32>, sig: ProcessSignal, release_jobs: bool) {
    for pgid in pgids {
        if pgid > 0 {
            os::signal_group(pgid, sig);
            if release_jobs {
                let _ = os::take_job_for_release(pgid);
            }
        }
    }
}

pub fn kill_registered_subprocesses() {
    let pgids = active_pgids()
        .lock()
        .ok()
        .map(|set| set.iter().copied().collect());
    if let Some(pgids) = pgids {
        signal_pgids(pgids, ProcessSignal::Terminate, false);
    }
}

pub(super) fn drain_and_sigkill_active_pgids() {
    if let Ok(mut set) = active_pgids().lock() {
        let pgids: Vec<i32> = set.drain().collect();
        drop(set);
        signal_pgids(pgids, ProcessSignal::Kill, true);
    }
}

pub fn init_pgid_reaper() {
    let _ = reaper_sender();
}

pub fn drain_pgid_reaper(wait: Duration) -> bool {
    let Some((gen_id, tx)) = existing_reaper_sender() else {
        let Ok(pgids) = active_pgids()
            .lock()
            .map(|mut set| set.drain().collect::<Vec<i32>>())
        else {
            return false;
        };
        if pgids.is_empty() {
            return true;
        }
        signal_pgids(pgids, ProcessSignal::Kill, true);
        return false;
    };
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
    if tx.send(ReaperCmd::Drain { done: done_tx }).is_err() {
        clear_reaper_sender(gen_id);
        drain_and_sigkill_active_pgids();
        return false;
    }
    match done_rx.recv_timeout(wait) {
        Ok(drained) => drained,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            let (ack_tx, ack_rx) = std::sync::mpsc::sync_channel(1);
            let escalated_ok = tx.send(ReaperCmd::EscalatePending(ack_tx)).is_ok()
                && ack_rx.recv_timeout(Duration::from_millis(200)).is_ok();
            if !escalated_ok {
                clear_reaper_sender(gen_id);
                drain_and_sigkill_active_pgids();
            }
            false
        }
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
            clear_reaper_sender(gen_id);
            drain_and_sigkill_active_pgids();
            false
        }
    }
}
