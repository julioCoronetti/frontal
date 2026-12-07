use loom::sync::atomic::{fence, AtomicBool, AtomicI32, AtomicU64, Ordering};
use loom::sync::Arc;
use loom::thread;

#[test]
fn test_loom_opencode_dekker_no_lost_interrupt() {
    loom::model(|| {
        let interrupt_requested = Arc::new(AtomicBool::new(false));
        let active_pgid = Arc::new(AtomicI32::new(0));
        let killed = Arc::new(AtomicBool::new(false));

        let req_spawner = Arc::clone(&interrupt_requested);
        let pgid_spawner = Arc::clone(&active_pgid);
        let killed_spawner = Arc::clone(&killed);

        let spawner = thread::spawn(move || {
            pgid_spawner.store(42, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            if req_spawner.load(Ordering::SeqCst) {
                killed_spawner.store(true, Ordering::SeqCst);
            }
        });

        let req_intr = Arc::clone(&interrupt_requested);
        let pgid_intr = Arc::clone(&active_pgid);
        let killed_intr = Arc::clone(&killed);

        let interrupter = thread::spawn(move || {
            req_intr.store(true, Ordering::SeqCst);
            fence(Ordering::SeqCst);
            if pgid_intr.load(Ordering::SeqCst) > 0 {
                killed_intr.store(true, Ordering::SeqCst);
            }
        });

        spawner.join().unwrap();
        interrupter.join().unwrap();

        assert!(
            killed.load(Ordering::SeqCst),
            "Dekker SeqCst protocol must never lose an interrupt across any interleaving"
        );
    });
}

#[test]
fn test_loom_op_token_generation_rejects_stale_completions() {
    loom::model(|| {
        let state = Arc::new(AtomicU64::new(1u64 << 32));

        let state_respawn = Arc::clone(&state);
        let t_respawn = thread::spawn(move || {
            let _ = state_respawn.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |cur| {
                Some(((cur >> 32) + 1) << 32)
            });
        });

        let state_worker = Arc::clone(&state);
        let t_old_worker = thread::spawn(move || {
            let captured_gen = 1u64;
            let expected = captured_gen << 32;
            let desired = expected | captured_gen;
            let _ = state_worker.compare_exchange(
                expected,
                desired,
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        });

        t_respawn.join().unwrap();
        t_old_worker.join().unwrap();

        let final_state = state.load(Ordering::SeqCst);
        let final_gen = final_state >> 32;
        let final_committed = final_state & 0xFFFF_FFFF;
        assert_eq!(final_gen, 2);
        assert_eq!(
            final_committed, 0,
            "stale gen-1 completion must never remain committed after gen-2 respawn"
        );
    });
}
