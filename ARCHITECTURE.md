# Frontal Architecture Contract & ADRs

**Version Source:** [Cargo.toml](./Cargo.toml) (`CARGO_PKG_VERSION`) | **Status:** Canonical architectural reference  
**Companion docs:** [AGENTS.md](./AGENTS.md) (guardrails & commands) · [.agents/docs/structure.md](./.agents/docs/structure.md) (module index) · [.agents/docs/multi_harness_architecture.md](./.agents/docs/multi_harness_architecture.md) (multi-backend guide) · [docs/wiki/Frontal-Architecture.md](./docs/wiki/Frontal-Architecture.md) (narrative overview)

---

## 1. Layer Topology & Dependency Rules

Frontal is a single Cargo crate organized into three strict layers with unidirectional dependencies (`ui -> infra -> core` and `ui -> core`, never `core -> infra/ui` or `infra -> ui`):

| Layer | Directory | Allowed Responsibilities | Mechanically Forbidden (`tests/domains/architecture/boundaries.rs`) |
| :--- | :--- | :--- | :--- |
| **Core** | `crates/frontal-core/src/` | Pure domain types, `StreamEvent` / NDJSON / ACP parsers, `BackendDescriptor` / `SessionKey`, `DangerAssessment`, `ModelSpec` / `ModelCatalog` parsing, pure usage parsers, `UserConfig` schema. | `std::fs`, `tokio::fs`, `rusqlite`, `std::process`, `tokio::process`, `libc`, `crate::infra` (including root re-exports), `crate::ui`, `"ses_"` literals, hardcoded storage filenames. |
| **Infra** | `src/infra/` | Async IPC engines (`AcpEngine`, `OpenCodeEngine`), `BackendAdapter` / `BackendRegistry`, leaf cross-platform `process/` isolation (POSIX PGID / Win32 Job Objects), `paths`, `SessionManager`, SQLite WAL `PromptHistory` worker, `UsageService`, `config_store`, `fs_search`, clipboard & SHA-256 LRU media cache / DEFLATE PNG encoder. | `crate::ui`, `libc`/`std::os::unix` outside `src/infra/process/unix.rs`, `std::os::windows` outside `src/infra/process/windows.rs`, direct `HOME`/`USERPROFILE`/`XDG_DATA_HOME`/`LOCALAPPDATA` reads outside `src/infra/paths.rs`, `"ses_"` outside `backends/opencode.rs`, `backends/opencode_store/`, `history/migrations.rs`, and `transport/opencode.rs`. |
| **UI** | `src/ui/` | 60 FPS Ratatui event loop, `App` / `TabState` / `TurnState`, 2-level `RenderCache` (L1/L2), incremental Markdown + `syntect`, `PromptEditor`, `Viewport`, `CommandRegistry`, floating modals, Atlas Crimson theme. | `std::fs`, `tokio::fs`, `rusqlite`, `std::process`, `tokio::process`, `libc`, any `Mutex`/`RwLock` (static or non-static, including transitive type aliases), `pub use crate::infra::*`, `"ses_"` literals, `BackendKind::Agy`/`OpenCode` variants, `BackendKind::parse(...)`, hardcoded storage filenames. |

`LEGACY_ALLOWLIST` in `tests/domains/architecture/boundaries.rs` is **0 entries**. Any new boundary violation fails `cargo test --test suite domains::architecture`.

---

## 2. Non-Negotiable Runtime & Governance Invariants

1. **Non-blocking 60 FPS Event Loop (`src/ui/mod.rs`):** Zero inline `.await` for process spawn/shutdown/respawn/hydration/prompt-send/clipboard and zero synchronous disk/SQLite/lock acquisitions inside `tokio::select!`. Background completions are guarded by monotonic `OpToken { tab_id, generation_id }`. `TerminalGuard::draw_frame` (`src/ui/terminal.rs`) buffers stdout via `BufWriter<Stdout>` and wraps each frame in DEC Mode 2026 (`BeginSynchronizedUpdate`/`EndSynchronizedUpdate`); terminal escape writes (OSC 52, sensory notifications) are queued and flushed synchronously via `TerminalGuard::write_raw_sequences`.
2. **Single Source of Truth per Tab (`src/ui/tab.rs`, `src/infra/session/`):** `App` accesses tabs via O(1) indexing and explicit `active_tab()` / `active_tab_mut()` / `tab()` / `tab_mut()` accessors (no `Deref<TabState>`, no `std::mem::swap`). Turn lifecycle is governed solely by `TabState::transition_turn` (`TurnState`), and active config is owned by `SessionConfig(pub EngineConfig)`.
3. **Cross-Platform Process Isolation (`src/infra/process/`):** Every child engine or helper subprocess spawns isolated (`setpgid(0, 0)` + `PR_SET_PDEATHSIG(libc::SIGTERM)` in `process/unix.rs`; Win32 Job Objects with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` in `process/windows.rs`, ADR-009) owned by `ProcessGroupGuard`. All OS process signaling and teardown primitives are centralized in `src/infra/process/`.
4. **Bounded Memory, Disk & Sublinear Rendering (`src/ui/cache/`, `src/ui/editor/`, `src/infra/clipboard/`):**
   - Streaming Markdown coalesces to at most 1 parse per render frame (60 Hz) with frozen-prefix incremental parsing (`streaming.rs`) and full re-parse on consolidation when reference definitions (`]:`) exist.
   - `has_unconsolidated_blocks()` is $O(1)$; `visible_slice` and mouse hit-testing use `cumulative_lines` prefix-sum in $O(\log B)$; clipboard extraction reads structured `LineExtractMeta` from L1 without visual prefix reverse-parsing.
   - `l2_cache` retains only the active terminal width; `code_highlighters` cap at `512` checkpoints during streaming and evict immediately on consolidation; `TabState::suspended_events` uses `VecDeque` capped at `512`; `PromptEditor` caches layout by `(rope_revision, width)` and shares `paste_registry` via copy-on-write `Arc`.
   - Media cache (`~/.frontal/cache/media/`) deduplicates via pure-Rust SHA-256 with `mtime`-renewed LRU eviction (`128 MiB` / `256` files) and pure-Rust Fixed-Huffman LZ77 DEFLATE PNG encoding (`deflate.rs`).
5. **Mechanical Code Governance:** 500-line ceiling per `.rs` file, zero comments in `.rs` files, `cargo fmt --check` (`rustfmt.toml`), `cargo clippy --all-targets -- -D warnings` with strict `[lints.rust]`/`[lints.clippy]` + `clippy.toml` (`unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`, `dbg_macro`, `mem_forget`, `await_holding_lock` = `deny`), zero `#[allow]`/`#[expect]` in `src/`, `Cargo.toml` as single source of truth for version (hardcoded Markdown versions banned), auto-generated `.agents/feature_map.json`, `.agents/docs/structure.md`, and `AUTO-GEN` doc blocks verified by `.agents/scripts/sync_generated.sh --check`, versioned Git hooks (`.githooks/`), mechanical dependency/DAG/anti-bypass/runtime-safety/doc-drift/Feature-Map/test-isolation ratchets (`tests/domains/architecture/`), CI Markdown link verification (`lychee --offline --include-fragments`) and blocking structural doc guard (`.github/workflows/doc-guard.yml`), canonical wiki pages in `docs/wiki/` published on release via `.github/workflows/sync-wiki.yml`, atomic commits (`<= 5` files unless `ATOMIC_OVERRIDE=1`), and cross-platform hermetic integration tests (`PromptHistory::open_in_memory()`, `SystemClipboard::new_isolated()`, `EnvRestore`, `TempDirGuard`, `tests/common/mock_script.rs`) verified on both `ubuntu-latest` and `windows-latest`.

---

## 3. Architecture Decision Records (ADRs)

### ADR-001: Single-Crate Layer Enforcement via Static Ratchet
- **Context:** Enforcing `core -> infra -> ui` boundaries without the build/boilerplate overhead of splitting a single TUI binary into 3 Cargo workspace crates.
- **Decision:** Keep a single crate and enforce layer boundaries, alias-resolved `Mutex`/`RwLock` bans, `"ses_"` bans, and `BackendKind` branch bans via `tests/domains/architecture/boundaries.rs` (`LEGACY_ALLOWLIST = 0`).
- **Revisit Trigger:** Re-evaluate Cargo workspace split during a 10-bump audit if repository size or compile times warrant compile-time crate boundaries.

### ADR-002: Dedicated OS Thread PGID Reaper (`frontal-pgid-reaper`)
- **Context:** Dropping `ProcessGroupGuard` inside Tokio worker threads cannot call blocking `thread::sleep` during `SIGINT -> SIGTERM -> SIGKILL` escalation, and Tokio tasks may not run during runtime teardown.
- **Decision:** Escalate `SIGTERM -> SIGKILL` deadlines via a dedicated OS thread with a `BinaryHeap` scheduler (`src/infra/process/reaper.rs`), falling back to immediate `SIGKILL` only if thread spawn or channel send fails.

### ADR-003: UI-Owned `RefCell` State & `watch`/`mpsc` Snapshots
- **Context:** Single-threaded Ratatui UI components (`UsageModal`, `PromptEditor`, `FileSearchIndex`, `PromptHistory`) previously acquired `std::sync::Mutex`/`RwLock` on hot render/tick paths.
- **Decision:** Eliminate all `Mutex`/`RwLock` in `src/ui/**`. Use UI-owned `RefCell` fed by non-blocking `mpsc::try_recv` (`UsageModal`), `tokio::sync::watch` immutable snapshots (`FileSearchIndex`, `PromptHistory`), and atomic `active_pgid` + `SeqCst` Dekker pairing (`OpenCodeEngine::interrupt`).

### ADR-004: Closed-Enum `BackendKind` with `BackendAdapter` / `BackendRegistry`
- **Context:** Multi-backend capabilities (Agy ACP, OpenCode CLI) previously leaked as binary branches across UI modals, history sync, and config.
- **Decision:** Keep pure data descriptors (`BackendKind`, `BackendDescriptor`, `ModelIdFormat`, `SessionKey`) in `crates/frontal-core/src/backend.rs` and route spawn, model discovery, catalog merge, external history/hydration/deletion, and usage/stats through `BackendAdapter`/`BackendRegistry` in `src/infra/backends/`.
- **Trade-off:** Adding a 3rd backend requires zero changes in `src/ui/**` or `src/infra/history/external.rs`, and a localized addition in `BackendKind`, `FrontalEngine`, `ExternalStoragePaths`, and `src/infra/backends/<new>.rs`.

### ADR-005: Zero-Dependency Pure-Rust SHA-256 LRU & DEFLATE PNG Codec
- **Context:** Guardrail prohibits adding crate dependencies to `Cargo.toml` without authorization, while media caching required collision-resistant hashing, bounded disk usage, and compressed PNG output.
- **Decision:** Implement FIPS 180-4 SHA-256 + `mtime`-renewed LRU eviction (`src/infra/clipboard/media_cache.rs`) and streaming RFC 1950/1951 Fixed-Huffman LZ77 DEFLATE (`src/infra/clipboard/deflate.rs`) in pure Rust with round-trip and NIST vector tests.

### ADR-006: Parallel Development via External `git worktree`
- **Context:** Parallel feature or agent development in the same working copy causes file contention and Cargo lock stalls.
- **Decision:** Place parallel worktrees **outside** the repository root via `.agents/scripts/worktree.sh` (e.g. `../frontal-wt/<branch>`) so `FileSearchIndex`, `tests/domains/architecture/`, and `git status` remain clean; keep per-worktree Cargo `target/` directories; keep canonical wiki pages versioned in-repo under `docs/wiki/` (verified by `wiki_sync.sh` and published on `main` releases via `.github/workflows/sync-wiki.yml`).

### ADR-007: Zero-Dependency Deterministic Ratchets & Canonical Feature Map
- **Context:** Prose guidelines erode under autonomous agent development, while adding external verification crates requires explicit authorization and increases maintenance surface.
- **Decision:** Enforce production safety via compiler/Clippy `[lints]` + `clippy.toml` and modular ratchets in `tests/domains/architecture/` (`dependencies.rs`, `anti_bypass.rs`, `dag.rs`, `runtime_safety.rs`, `feature_map.rs`), keep `Cargo.toml` as the single source of truth for package version (banning hardcoded versions in Markdown), auto-generate `.agents/feature_map.json` and `.agents/docs/structure.md` via `.agents/scripts/sync_generated.sh` (`--check` in `quality_gate.sh --full` and CI), unify script thresholds/IDs in `.agents/scripts/constants.sh`, and pair with seeded deterministic property/stateful UI exploration (`SplitMix64` + greedy shrinker), real-kernel PGID teardown tests, and `.agents/scripts/health_metrics.sh`.
- **Trade-off:** Zero `#[allow]`/`#[expect]` in `src/`, centralized exact-count allowlists for `unsafe` and known `infra` back-edges, and external formal/mutation toolchains (`proptest`, `loom`, `kani`, `cargo-mutants`, `cargo-deny`, `dylint`) deferred until authorized (superseded by ADR-008 except `dylint`).

### ADR-008: Acyclic Intra-Layer Module Graph & Controlled Phase 2 Verification Toolchain
- **Context:** Two intra-layer back-edges remained in `src/infra/` (`history -> backends`, `session -> backends`), and deeper verification required supply-chain auditing, shrinking property tests, exhaustive concurrency checking, formal verification, coverage-guided fuzzing, and mutation testing without bloating production dependencies or breaking ADR-001 single-crate compile speeds.
- **Decision:** Keep the single-crate topology (ADR-001, later amended by ADR-010) and enforce a strictly acyclic intra-layer DAG (`KNOWN_INTRA_LAYER_BACK_EDGES = &[]` in `tests/domains/architecture/dag.rs`, resolving `src/lib.rs` re-exports and `super::`) by placing `FrontalEngine` in `src/infra/engine/mod.rs`, leaf OS process isolation in `src/infra/process/` (zero dependencies on `engine` or `transport`), pure history DTOs in `crates/frontal-core/src/history.rs`, shared SQLite helpers in `src/infra/sqlite.rs`, and harness-specific external readers in `src/infra/backends/`. Keep production dependencies locked to the exact 14 crates (`[dependencies]` + `libc` scoped under `[target.'cfg(unix)'.dependencies]`) while allowing an explicit `[dev-dependencies]` allowlist (`loom`, `proptest`) verified by `dependencies.rs` and `deny.toml` (`cargo-deny`). Gate Kani proofs in `src/kani_proofs.rs` (`#[cfg(kani)]`), isolate `cargo-fuzz` targets in standalone `tests/fuzz/`, keep Quint formal specs in `tests/specs/*.qnt`, and scope `cargo-mutants` via `tests/mutants.toml`.
- **Trade-off:** Zero production dependency growth and sub-second incremental builds are preserved while enabling full 7-pillar verification; `cargo-deny` and `quint` run automatically in `quality_gate.sh --full` when present, while `cargo kani`, `cargo +nightly fuzz`, and `cargo mutants` run as dedicated verification commands.

### ADR-009: Cross-Platform Process Isolation (POSIX PGID & Win32 Job Objects)
- **Context:** Native Windows development and execution cannot use POSIX `setpgid`, `PR_SET_PDEATHSIG`, or `libc::killpg`, while ADR-002 requires non-blocking `Drop` on Tokio worker threads and ADR-005/ADR-008 prohibit adding production crate dependencies without authorization.
- **Decision:** Encapsulate process isolation behind semantic `ProcessSignal` and `ProcessGroupGuard` APIs (`interrupt`, `terminate`, `kill_sigkill_and_disarm`) in leaf module `src/infra/process/` with `unix.rs` (POSIX PGID; `PR_SET_PDEATHSIG` gated to Linux/Android) and `windows.rs` (zero-dependency `kernel32` FFI Job Objects with `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW` and `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`). Store Windows Job handles or spawn-time duplicated `OwnedHandle` fallback targets in `Arc<ActiveWinTarget>` and transfer final release to the dedicated reaper thread (`ReaperCmd::ReleaseJob` / escalation) with zero PID-based `OpenProcess` fallback, while keeping `OpenCodeEngine::interrupt` on its lock-free `SeqCst` atomic PID path (ADR-003). Centralize OS directory and executable resolution (`HOME`/`USERPROFILE`, `XDG_DATA_HOME`/`LOCALAPPDATA`, `.exe`/`.cmd`) in leaf module `src/infra/paths.rs`.
- **Trade-off:** Preserves the 14-crate production ratchet and sub-second incremental builds; adds exact-count `unsafe` entries in `anti_bypass.rs` for `process/unix.rs` and `process/windows.rs`. Non-Linux Unix targets rely on process-group reaping without `PR_SET_PDEATHSIG`, and on Windows `ProcessSignal::Interrupt` maps directly to `TerminateJobObject` (immediate teardown without POSIX `SIGINT` grace window because `CREATE_NO_WINDOW` detaches console control signals). POSIX PTY, Kani, `cargo-fuzz`, and `cargo-mutants` remain verified on `ubuntu-latest` alongside `windows-latest` CI.

### ADR-010: Workspace Extraction of `frontal-core` for Isolated Core Mutation Testing
- **Context:** Running `cargo-mutants` against `src/core/**` in a single-crate topology (ADR-001/ADR-008) forced recompiling all UI/Infra dependencies (`ratatui`, `syntect`, `rusqlite`, `tokio`, `arboard`) and executing 400+ integration tests per mutant (~23s build + ~8.9s test, consuming ~400 CI runner minutes across 16 shards).
- **Decision:** Amend ADR-001 and ADR-008 by converting the root manifest into a hybrid Cargo workspace (`members = [".", "crates/frontal-core"]`, `exclude = ["tests/fuzz"]`) with `[workspace.package]` version and `[workspace.lints]` inheritance. Extract pure domain code into `crates/frontal-core` (strictly limited to `serde` and `serde_json`), re-export it in `src/lib.rs` via `pub use frontal_core as core;` to preserve all `frontal::core::*` paths, and colocate pure-core mutation tests in `crates/frontal-core/tests/` so `cargo mutants -p frontal-core --test-tool nextest` builds and tests `frontal-core` in isolation.
- **Trade-off:** Preserves the 14 external production crates and single-source-of-truth version in root `Cargo.toml`; reduces per-mutant compile+test cost by ~10–15x while requiring dual-manifest validation in `tests/domains/architecture/dependencies.rs` and symmetric ratchet scanning across `crates/frontal-core/{src,tests}`.

---

## 4. Periodic Structural Audit Protocol (Every 10 Releases)

To prevent incremental changes from eroding architectural invariants across releases, `card_lifecycle.sh` (`audit-status`, `check`, `tag`) tracks semantic release tags (`vX.Y.Z`) and flags a mandatory structural health audit every **10 releases** (`count % 10 == 0`): `chore(audit): structural health audit vX.Y.Z`.

**Pass criteria:** zero `CRITICAL` findings and full `quality_gate.sh --full` green across 5 dimensions:
1. **Layer Boundaries:** `domains::architecture` clean (`LEGACY_ALLOWLIST = 0`), zero I/O in `core/`, zero SQLite/subprocesses/mutable globals in `ui/`, and evaluation of Cargo workspace split if compile times warrant it.
2. **Event Loop Latency:** zero inline `.await` for process lifecycle/I/O inside `tokio::select!` (`src/ui/mod.rs`) and monotonic `OpToken` guards on every async background task.
3. **Complexity & Memory Bounds:** `scale_baseline.rs` green (`visible_slice` $O(\log B)$, coalesced streaming parse, zero idle editor allocations, bounded `l2_cache`/`code_highlighters`/`suspended_events`/media LRU).
4. **Multi-Backend Isolation:** zero `BackendKind` variant branches, `"ses_"` heuristics, or protocol strings outside `infra/backends/` and `core/protocol/`.
5. **Process Lifecycle, Cross-Platform & Metadata Parity:** full `ProcessGroupGuard` coverage across `unix.rs` and `windows.rs` (`ubuntu-latest` + `windows-latest` CI), `TurnState`/`SessionConfig` convergence, single-source-of-truth version in `Cargo.toml` (zero hardcoded Markdown versions), zero doc/config drift (`domains::architecture::doc_drift`), and zero drift in `.agents/scripts/sync_generated.sh --check`.
