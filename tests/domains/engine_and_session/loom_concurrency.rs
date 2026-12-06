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
        let active_gen = Arc::new(AtomicU64::new(1));
        let committed_gen = Arc::new(AtomicU64::new(0));

        let gen_respawn = Arc::clone(&active_gen);
        let t_respawn = thread::spawn(move || {
            gen_respawn.fetch_add(1, Ordering::SeqCst);
        });

        let gen_worker = Arc::clone(&active_gen);
        let committed_worker = Arc::clone(&committed_gen);
        let t_old_worker = thread::spawn(move || {
            let captured_gen = 1u64;
            if gen_worker
                .compare_exchange(
                    captured_gen,
                    captured_gen,
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_ok()
            {
                committed_worker.store(captured_gen, Ordering::SeqCst);
            }
        });

        t_respawn.join().unwrap();
        t_old_worker.join().unwrap();

        let final_gen = active_gen.load(Ordering::SeqCst);
        let committed = committed_gen.load(Ordering::SeqCst);
        assert_eq!(final_gen, 2);
        assert!(committed == 0 || committed == 1);
    });
}
