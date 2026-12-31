# Frontal Architecture

Technical specification of the **Frontal** Rust harness, covering system topology, multi-engine multiplexing, subsystem layers, visual theming, and verification gates.

---

## 1. System Topology & Dataflow

```
+---------------------------------------------------------------------------------------+
| TUI FRONT-END (Rust / Ratatui / Crossterm — 60 FPS Non-Blocking Loop)                 |
|                                                                                       |
|   +-------------------+       +--------------------+       +----------------------+   |
|   |  PromptEditor     |       |  RenderCache (L2)  |       |  ModalStack          |   |
|   |  (Ropey + Extmark)|       |  (MessageBlock AST)|       |  (Select/Model/Quota)|   |
|   +---------+---------+       +---------+----------+       +----------+-----------+   |
|             |                           |                             |               |
|             v                           v                             v               |
|   +-------------------------------------------------------------------------------+   |
|   | App -> TabState (O(1) Tab Index & Viewport Sticky-Scroll State Machine)     |   |
|   +-------------------------------------+-----------------------------------------+   |
|                                         | tokio::sync::mpsc (SessionEnvelope)         |
|                                         v                                             |
|   +-------------------------------------------------------------------------------+   |
|   | SessionManager & FrontalEngine (Process Group Isolation & Stream Dispatch)    |   |
|   +-------------------------------------+-----------------------------------------+   |
+-----------------------------------------|---------------------------------------------+
                                          | OS Pipes (stdin / stdout / stderr)
        +---------------------------------+---------------------------------+
        v                                                                   v
+-------------------------+                                     +-----------------------+
| AcpEngine               |                                     | OpenCodeEngine        |
| (agy acp --stdio RPC)   |                                     | (opencode run --json) |
+-------------------------+                                     +-----------------------+
```

---

## 2. Multi-Engine Multiplexing & Protocol Translation

All engines implement the `FrontalEngine` dispatch contract in `src/infra/engine/mod.rs` and emit canonical `StreamEvent` envelopes (`Init`, `StepUpdate`, `Result`, `Error`, `Unknown`) into `TabState::apply_stream_event`, keeping UI rendering decoupled from engine specifics.

### 2.1 Engine Matrix

| Engine | Module | Process Model | Wire Protocol & Media Handling |
| :--- | :--- | :--- | :--- |
| **`AcpEngine`** | `src/infra/engine/acp/` | Persistent `agy acp --stdio` process | JSON-RPC 2.0 (`crates/frontal-core/src/protocol/acp.rs`) with non-blocking `stdin` writer, async permission auto-approval, and RFC 4648 Base64 `ImageContentBlock` payloads. |
| **`OpenCodeEngine`** | `src/infra/engine/opencode.rs` | Lazy-spawned per-turn ephemeral supervisor | `opencode run --format json --thinking` (`--auto` in `auto` mode, `--agent plan` in `plan` mode) with `--file` media flags; `OpenCodeStreamParser` (`crates/frontal-core/src/protocol/opencode.rs`) maps `step_start`, `text`, `reasoning`, `tool_use` (64-bit FNV-1a `callID` hash), and `step_finish` (step usage summed at engine level into terminal `StreamEvent::Result`). Clean exit (`0`) ends the turn without emitting `ProcessExited`. |
| **`FixtureReplayEngine`** | `src/infra/transport/replay.rs` | In-process replay | Deterministic `.ndjson` event replay via `AgyStreamParser` / `OpenCodeStreamParser` for hermetic integration tests. |

### 2.2 Cross-Engine Isolation & Model Discovery

- **Backend Selection (`BackendKind` & `BackendDescriptor`)**: `Agy` is the default (`crates/frontal-core/src/backend.rs`, re-exported by `crates/frontal-core/src/config.rs`). Backend-specific I/O, session compatibility, engine spawning, external history hydration, and usage fetching are isolated behind `BackendAdapter` and `BackendRegistry` (`src/infra/backends/{mod.rs,agy.rs,opencode.rs}`). Switching backend on an active tab clears incompatible `conversation_id` values (`UUID` for Agy vs `ses_*` for OpenCode).
- **Dynamic Model Discovery**: Both `agy models` (`src/infra/transport/mod.rs`) and `opencode models` (`src/infra/transport/opencode.rs`) run asynchronously off the UI thread (`10s` timeout) via `BackendRegistry::spawn_model_discovery`, pushing live updates into any open `/model` modal and selectively retrying only undiscovered backends when `/model` opens.
- **Effort Mapping**: Supports 5 reasoning effort levels (`low`, `medium`, `high`, `xhigh`, `max`). `AcpEngine` negotiates effort over ACP JSON-RPC (`session/set_model` with `-<effort>` suffix or `session/set_config_option` `thought_level`, rather than passing `--effort` to `agy` argv), whereas `OpenCodeEngine` encodes reasoning effort as the `#variant` suffix on `--model` (`Low -> low`, `Medium -> high`, `High`/`XHigh`/`Max` -> `max`).

---

## 3. Repository Layers & Subsystems

### 3.1 Core Domain (`crates/frontal-core/src/`)
- **`protocol/`**: Canonical `StreamEvent`, `EngineEvent`, `PromptPayload` (`text` + `media: Vec<MediaItem>`), `AgyStreamParser`, `OpenCodeStreamParser`, and ACP JSON-RPC 2.0 wire types.
- **`security/`**: Deterministic `DangerAssessment` containment matrix (`shell.rs`, `sql.rs`) intercepting destructive shell (`rm -rf`, `git reset --hard`, `git clean -fd`, `dd`) and SQL (`DROP`, `TRUNCATE`) tool calls, suspending stream processing in `suspended_events` until operator approval via `DangerConfirmationModal`.
- **`usage/`**: Pure quota, subscription plan, and OpenCode stats domain types and parsers (`mod.rs`, `parse.rs`, `opencode_parse.rs`).
- **`backend.rs`, `history.rs`, `model_spec.rs`, `model_catalog.rs`, `config.rs`, `gzip.rs`, `media.rs`**: Pure domain descriptors (`BackendKind`, `BackendDescriptor`, `ModelIdFormat`, `SessionKey`), pure history DTOs (`TitleSource`, `SessionRecord`, `StoredMessage`, `TelemetrySnapshot`, `TranscriptBlock`), context window resolution (`init`/`step_update`/`result` telemetry -> `[context_windows]` overrides -> provider heuristics), semaphore thresholds, mergeable catalog lookups, media path/MIME helpers, gzip decompression, and `UserConfig` schema without direct filesystem or SQLite I/O.

### 3.2 Infrastructure & Persistence (`src/infra/`)
- **`backends/`**: Closed enum-dispatched `BackendRegistry` over `BackendAdapter` (`mod.rs`, `agy.rs`, `opencode.rs`, `compact.rs`) isolating engine spawn, model discovery & catalog loading, session-ID compatibility, compaction runners, external history loading/hydration/renaming/deletion (`ExternalStoragePaths`, `agent.rs`, `transcript.rs`, `opencode_store/`), and usage cache/stats dispatch per backend.
- **`config_store.rs`, `model_catalog.rs`, `fs_search.rs`, `paths.rs`, `sqlite.rs`**: Persistent `~/.frontal/config.toml` load/save store, external model catalog discovery, background workspace file indexing (`tokio::sync::watch`), cross-platform OS path and executable resolution (`HOME`/`USERPROFILE`, `XDG_DATA_HOME`/`LOCALAPPDATA`, `.exe`/`.cmd`), and centralized read-only SQLite opener (`sqlite.rs`).
- **`usage/`**: Instantiated `UsageService` (`mod.rs`, `cli.rs`, `fetch.rs`, `opencode_api.rs`, `stats.rs`) managing Agy CLI quota fetches, OpenCode Go API calls, OpenCode stats CLI subprocesses, and instance-scoped TTL caches without global mutable state.
- **`engine/` & `transport/`**: `FrontalEngine` enum dispatch (`engine/mod.rs`), `LinesCodec::new_with_max_length(16 * 1024 * 1024)`, cross-platform process isolation (`src/infra/process/{unix.rs,windows.rs}` — POSIX PGIDs with `setpgid(0, 0)` + `PR_SET_PDEATHSIG(libc::SIGTERM)` + `killpg` on Unix, and zero-dependency Win32 Job Objects with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` + `TerminateJobObject` on Windows), and a dedicated OS reaper thread (`frontal-pgid-reaper`) with RAII handle release.
- **`clipboard/`**: `arboard` text and RGBA image capture with zero-dependency Fixed-Huffman LZ77 DEFLATE PNG encoding (`image_codec.rs`, `deflate.rs`), pure-Rust SHA-256 deduplication and mtime-renewed LRU quota eviction (`media_cache.rs`, `128 MiB` / `256` files) into `~/.frontal/cache/media/`, bounded platform fallbacks, and OSC 52 escape output.
- **`history/`**: SQLite WAL store driven by a dedicated background worker (`worker.rs`) with versioned migrations (`migrations.rs`), hydration API (`api.rs`, `hydrate.rs`), RAII `Drop` flush, unified `sessions` index (`backend`, monotonic `TitleSource`, `deleted_sessions` tombstones), external read-only sync via `backends/` adapters, and per-turn `messages`/`telemetry` storage.

### 3.3 Terminal Interface (`src/ui/`)
- **`cache/` & `markdown/`**: L1 immutable `MessageBlock` AST + active-width-only L2 `(width, revision)` visual line cache with `cumulative_lines` $O(\log B)$ prefix-sum lookup, structured L1 clipboard extraction (`LineExtractMeta`), $O(1)$ `unconsolidated_count`, incremental `streaming.rs` prefix freezing across safe `\n\n` boundaries (with full re-parse on consolidation for reference links), `syntect` line checkpoints capped at `512` and evicted on consolidation, $O(1)$-memory `clamp_tool_output` (100 head + 50 tail lines, 2,048 UTF-8 chars/line), and `user_format.rs` media attachment badges (`[Image N]` / ` file `).
- **`editor/` & `autocomplete.rs`, `commands_registry.rs`**: `ropey` B-Tree buffer with `(rope_revision, width)` `RefCell` layout caching, copy-on-write `Arc<HashMap<PasteId, Arc<str>>>` undo snapshots, atomic `@file`, `/command`, and `[Image #N]` extmarks, collapsed bulky pastes (`> 5` lines), background file search, and unified `CommandRegistry` driving slash autocomplete, the `Ctrl+P` command palette (`CommandsModal`), `/help`, `allows_args` validation, and command dispatch.
- **`tab.rs`, `viewport.rs`, `terminal.rs`, `app/`**: $O(1)$ `TabState` indexing (`Alt+1..9`, `Ctrl+T`, `Ctrl+W`), pre-attach envelope buffering (`pending_envelopes`) in `SessionManager` preventing startup `Init` races, `VecDeque`-bounded `suspended_events` (`MAX_SUSPENDED_EVENTS = 512`), `OpToken`-guarded background respawn/compact/clipboard tasks with in-flight prompt queueing, `BufWriter<Stdout>` + DEC Mode 2026 synchronized frame updates (`BeginSynchronizedUpdate`/`EndSynchronizedUpdate`) in `TerminalGuard::draw_frame`, queued terminal escape writes synchronized with `Terminal::draw`, cursor suppression while any modal is open, double-`Esc` interruption (`1500 ms` arm window, `BlockKind::Interrupted`), centered Hero welcome state (`35×4` wordmark + `6×6` Atlas Gem, `< 50×16` fallback), responsive Context Sidebar ($\ge 100$ cols, `Ctrl+B` toggle) and narrow-screen footer gauge displaying usable context window (`spec.usable()`), red `Run /compact` warning at $\ge 75\%$, and live ACP `usage_update.used` refresh, plus viewport-aligned synthetic footer/spinner coordinates with L1 clipboard extraction.
- **`modal/`**: `ModalStack` with backdrop dimming, generic `DialogSelect<T>` with search and mouse support, `/model` unified provider/model selector with live discovery refresh and effort slider, `/mode` backend-aware execution mode selector (`auto`, `plan`, `accept-edits` on Agy; `auto`, `plan` on OpenCode) with `ACCENT_RUBY` non-default badge and permission gating, `/resume` with `[Agy]`/`[OpenCode]` badges, live `history.subscribe()` refresh, pre-spawn hydration, and two-step deletion, and `/quota` (`UsageModal`) backed by `infra/usage/UsageService` (`agy usage --json` `12s` CLI path accepting `!groups.is_empty()`, explicit `UsageState::Unavailable` offline state without OAuth/HTTP fallback, and UI-owned `RefCell` state fed via `mpsc::try_recv`).

---

## 4. Visual Theme (Atlas Crimson)

Color constants and theme tokens are defined canonically in `src/ui/theme.rs` (Atlas Crimson palette).

---

## 5. Test Coverage & Quality Gates

Frontal enforces zero comments in `.rs` files, a 500-line ceiling per `.rs` file, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` (strict `[lints]` + `clippy.toml`), dependency/DAG/anti-bypass/runtime-safety ratchets, and a hermetic integration test suite compiled as a single binary (`tests/suite.rs`). Active test domains, commands, modals, and backends are generated deterministically into `.agents/feature_map.json` and `.agents/docs/structure.md` via `.agents/scripts/sync_generated.sh`.
