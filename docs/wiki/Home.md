# Frontal

**Frontal** is an asynchronous, decoupled, cross-platform (**Linux and native Windows**) Terminal User Interface (TUI) harness written in **Rust** for driving agentic CLI engines at a stable **60 FPS** with zero external runtime dependencies (active version defined in `Cargo.toml`).

## 1. Purpose & Multi-Engine Scope

Frontal separates terminal presentation from AI engine execution by communicating with child CLI processes over structured OS pipes (`stdin`/`stdout`), keeping the UI responsive under heavy token streaming and isolating subprocess lifecycles from the terminal.

- **Primary Engine (`agy`)**: Supports persistent bidirectional `agy acp --stdio` JSON-RPC 2.0 (`AcpEngine`) including multimodal image attachments.
- **Secondary Engine (`opencode`)**: Supports per-turn execution via `opencode run --format json` (`OpenCodeEngine`), dynamic runtime model discovery (`opencode models`), and unified `/model`, `/quota`, and `/resume` workflows.
- **Verification**: Validated across hermetic integration test domains (`tests/suite.rs`, indexed in `.agents/feature_map.json`) on both Linux and Windows CI runners.

---

## 2. Core Architectural Invariants

1. **$O(1)$ Two-Level Render Cache**: Consolidated turns are stored as immutable AST blocks (`MessageBlock`) in L1, while L2 caches width-wrapped visual lines indexed by `(width, revision)`, recalculating layout only on terminal resize or block collapse/expand.
2. **Non-Blocking 60 FPS Event Loop**: The `tokio::select!` UI loop in `src/ui/mod.rs` performs zero synchronous disk I/O, SQLite queries, or subprocess scans; clipboard, history, file search, and quota fetches run off-thread.
3. **$O(1)$ Multi-Session `TabState`**: Every session encapsulates its state in `TabState`. `App` accesses the active tab via index and explicit `active_tab()` / `active_tab_mut()` accessors without memory swaps or `Deref`, routing active and background streams through `TabState::apply_stream_event`.
4. **Cross-Platform Subprocess Isolation (ADR-009)**: Child engines spawn in isolated process groups on Unix (`setpgid(0, 0)`, Linux/Android `PR_SET_PDEATHSIG(libc::SIGTERM)`, `killpg` escalation) and zero-dependency Win32 Job Objects (with spawn-time `OwnedHandle` fallback) on Windows (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, `TerminateJobObject`), centralized in leaf module `src/infra/process/` with non-blocking RAII reaper teardown.
5. **Deterministic Terminal Ergonomics**: Synchronized DEC Mode 2026 frame rendering (`BufWriter<Stdout>`), sticky scroll viewport, collapsed multi-line paste pills (`> 5` lines), atomic `@file` / `/command` / `[Image #N]` extmarks, and double-`Esc` active-turn interruption (`1500 ms` confirmation window).

---

## 3. Technology Stack (Rust)

Dependencies are strictly allowlisted and mechanically enforced from `Cargo.toml` (`domains::architecture::dependencies`):
<!-- AUTO-GEN:DEPENDENCIES:START -->
`arboard`, `bytes`, `crossterm`, `futures-util`, `libc` (Unix), `pulldown-cmark`, `ratatui`, `ropey`, `rusqlite`, `serde`, `serde_json`, `syntect`, `tokio`, `tokio-util`
<!-- AUTO-GEN:DEPENDENCIES:END -->

---

## 4. Quickstart & CLI

```bash
# Build release binary
cargo build --release

# Run full integration suite across all hermetic domains
cargo test --quiet

# Launch interactive TUI
cargo run --release

# Select model, effort, and mode, or override engine binaries
cargo run --release -- --model gemini-4-neon --effort high --mode plan
cargo run --release -- --agy-bin /path/to/agy --opencode-bin /path/to/opencode

# Resume an existing conversation or run headless
cargo run --release -- --conversation <ID>
cargo run --release -- --headless -p "Summarize the repository architecture"
```

---

## 5. Navigation

- **[Frontal-Architecture](./Frontal-Architecture.md)**: System topology diagram, multi-engine adapters (`AcpEngine`, `OpenCodeEngine`), module layers, Atlas Crimson theme, and test domain matrix.
- **[ARCHITECTURE.md](https://github.com/julioCoronetti/frontal/blob/main/ARCHITECTURE.md)**: Canonical layer contract, runtime invariants, ADRs, and 10-release structural audit protocol.
- **[GitHub Project Board #8](https://github.com/users/julioCoronetti/projects/8)**: Live backlog and milestone tracking.
