# Frontal Multi-Harness Architecture

Technical reference for Frontal's multi-backend architecture (`Agy` via ACP JSON-RPC 2.0 and `OpenCode` via NDJSON), covering backend adapters, stream translation, process lifecycle, model discovery, `/quota`, and `/resume`.

---

## 1. Core Design Principles

1. **Default Agy Isolation:** `AcpEngine` (`src/infra/engine/acp/`) runs persistent `agy acp --stdio` sessions over JSON-RPC 2.0 and `BackendKind::Agy` is the default backend across configuration and tests.
2. **Stream Boundary Decoupling:** The UI (`TabState`, `RenderCache`, `Viewport`) consumes only canonical `StreamEvent` envelopes (`Init`, `StepUpdate`, `Result`, `Error`, `Unknown`) over `mpsc::Sender<SessionEnvelope>`, with pre-attach envelope buffering (`pending_envelopes`) in `SessionManager` to prevent startup `Init` races.
3. **Engine-Specific Lifecycle Semantics:** `AcpEngine` is a persistent bidirectional process; `OpenCodeEngine` is a lazy-spawned per-turn supervisor (`opencode run --format json --thinking`) whose clean exit (`0`) ends a turn without closing the tab.
4. **Closed-Enum Registry:** Backend-specific behavior (spawning, model discovery, catalog merge, session ID compatibility, external history hydration/deletion, and quota/stats) is encapsulated behind `BackendAdapter` and `BackendRegistry` (`src/infra/backends/`), with zero `BackendKind` variant branches or `"ses_"` heuristics in `src/ui/**`.

---

## 2. Component Taxonomy

| Component | Symbol | Location | Responsibility |
| :--- | :--- | :--- | :--- |
| **Backend Descriptors** | `BackendKind`, `BackendDescriptor`, `SessionKey` | `crates/frontal-core/src/backend.rs` | Pure identifiers, capabilities, mode/effort policies, and composite session keys. |
| **Backend Registry** | `BackendAdapter`, `BackendRegistry` | `src/infra/backends/{mod.rs,agy.rs,opencode.rs}` | Static dispatch for engine spawn, model discovery, catalog loading, external history/deletion, and usage/stats. |
| **Engine Dispatcher** | `FrontalEngine` | `src/infra/engine/mod.rs` & `src/infra/session/{mod.rs,config.rs,lifecycle.rs}` | Unified session multiplexing (`Acp`, `OpenCode`, `Replay`) and pre-attach envelope buffering. |
| **Agy Engine** | `AcpEngine` | `src/infra/engine/acp/{mod.rs,coordinator.rs,handshake.rs,setup.rs}` | Persistent `agy acp --stdio` JSON-RPC 2.0 client with Base64 `ImageContentBlock` attachments and `usage_update` (`size` + `used`) handling. |
| **OpenCode Engine** | `OpenCodeEngine` | `src/infra/engine/opencode.rs` | Per-turn `opencode run` supervisor with `--file` attachments and lock-free `AtomicI32` `interrupt()`. |
| **Stream Parsers** | `AgyStreamParser`, `OpenCodeStreamParser`, `parse_session_update` | `crates/frontal-core/src/protocol/{agy.rs,opencode.rs,acp.rs}` | Pure protocol decoders producing canonical `StreamEvent` values (`AgyStreamParser` retained for `FixtureReplayEngine`). |
| **Model Discovery** | `fetch_available_models`, `fetch_opencode_models` | `src/infra/transport/{mod.rs,opencode.rs}` | Async CLI discovery (`agy models`, `opencode models`, 10s timeout) with ANSI stripping and fallback normalization. |

---

## 3. OpenCode Stream Translator (`OpenCodeStreamParser`)

`opencode run --format json --thinking` emits one NDJSON event per line on `stdout`, translated into `StreamEvent` (`crates/frontal-core/src/protocol/events.rs`):

1. **`type: "step_start"`:** Extracts `sessionID` (e.g. `ses_...`) into `StreamEvent::Init` so `SessionManager` and `TabState` record the conversation ID on turn 1.
2. **`type: "text"`:** Extracts `part.text` into `StreamEvent::StepUpdate` (`StepType::AgentResponse`, `text_delta`). Empty text returns `Ok(None)`.
3. **`type: "reasoning"` / `"thought"`:** Extracts `part.text` into `StreamEvent::StepUpdate` (`StepType::Thought`, `thought`).
4. **`type: "tool_use"`:** Extracts `part.tool`, `part.callID`/`part.id` (hashed deterministically via 64-bit FNV-1a into `step_index`, or `None` for active-tool fallback), `part.state.{input,output,error}`, and status (`pending`/`running` -> `Active`, `completed` -> `Done`, `error` -> `Error`).
5. **`type: "step_finish"`:** Purely emits `StreamEvent::StepUpdate` carrying per-step `TokenUsage` (`input`, `output`, `reasoning`, `cache.read`). `OpenCodeEngine` sums step usage into `turn_usage` and emits the terminal `StreamEvent::Result` on turn completion.
6. **`type: "error"`:** Extracts message from `error.data.message`, `error.message`, `error.type`, or `error.name` into `StreamEvent::Error`.
7. **`sessionID` Propagation:** Read from top-level `sessionID` or `part.sessionID` on any event, updating the engine's tracked `conversation_id`.

---

## 4. `OpenCodeEngine` Lifecycle

1. **Lazy Instantiation (`OpenCodeEngine::new`):** Spawns no OS process on tab creation; immediately emits `StreamEvent::Init` with any existing `conversation_id` (buffered safely in `SessionManager` if emitted before attach).
2. **Per-Turn Execution (`send_prompt`):**
   - Builds CLI arguments: `["run", "--format", "json", "--thinking", "--auto", "--model", "<provider>/<model>#<variant>", ...("--file", "<path>"), "--", "<prompt>"]` (or `--agent plan` in `plan` mode).
   - Maps reasoning effort (`low`, `medium`, `high`, `xhigh`, `max`) into `#<variant>` (`Low -> low`, `Medium -> high`, `High`/`XHigh`/`Max` -> `max`; verbatim if `#` is already present).
   - Appends `["--session", id]` when `conversation_id` starts with `ses_`.
   - Spawns via `spawn_tokio_isolated` (`stdin = Stdio::null()`) with OS isolation (`setpgid(0, 0)` + `PR_SET_PDEATHSIG` on Unix; Win32 Job Objects on Windows) and `ProcessGroupGuard` ownership (`src/infra/process/{mod.rs,reaper.rs,unix.rs,windows.rs}`).
   - `interrupt()` reads `active_pgid: AtomicI32` with `SeqCst` `pending_interrupt` pairing and calls `process::signal_process_group(pgid, ProcessSignal::Interrupt)` without locking any mutex on the UI thread.
3. **Turn Termination & Non-Blocking Guarantee:**
   - Clean exit (`0`) emits synthesized `StreamEvent::Result` with accumulated `TokenUsage` and never emits `EngineEvent::ProcessExited`.
   - Non-zero exit without prior `StreamEvent::Error` emits `StreamEvent::Error` containing `stderr` tail.
   - `StreamEvent::Error`, `interrupt()`, and `shutdown()` always transition `SessionStatus` back to `Ready` and consolidate active blocks so `is_turn_active()` cannot remain stuck.

---

## 5. UI Modals: `/model` and `/quota`

### A. Runtime Model Discovery & `/model` (`ModelEffortModal`)
- Both `agy models` and `opencode models` run asynchronously off the UI thread with a `10s` timeout via `BackendRegistry::spawn_model_discovery`.
- When results arrive on `backend_models_rx`, `App::set_backend_models` updates `backend_models`, refreshes any open `Modal::ModelEffort` live (preserving selection and active search input), and marks `dirty = true`.
- Opening `/model` triggers selective retry (`request_model_discovery_if_incomplete`) exclusively for backends that have not yet succeeded, avoiding repeated spawns for already-discovered backends.
- Global search spans all providers with right-aligned provider labels and human-readable display names (`src/ui/labels.rs`), while engine identifiers remain canonical slugs.
- Confirming `/model` persists `UserConfig` asynchronously (`config_store::save`) immediately and queues a non-blocking session respawn.

### B. Contextual `/quota` (`UsageModal`)
- Routed via `BackendRegistry` over an instantiated `UsageService` (`src/infra/usage/`) with UI-owned `RefCell` state fed by `mpsc::try_recv` (zero `Mutex` in `src/ui/**`).
- **Agy (`BackendKind::Agy`):** Executes `agy -p "/usage" --output-format json` (`src/infra/usage/cli.rs`, `12s` timeout), accepting any non-empty group list (`!groups.is_empty()`), without reading local OAuth token files or calling internal HTTP endpoints; returns `UsageState::Unavailable` on CLI error/timeout.
- **OpenCode (`BackendKind::OpenCode`):** Displays local context/cache telemetry, fetches asynchronous OpenCode Go usage windows (`src/infra/usage/opencode_api.rs`), and provides the `Global Usage & Tool Stats` subpage (`src/infra/usage/stats.rs`, `src/ui/modal/usage/stats_render.rs`).
- **Offline / Failure State:** Displays an explicit `UsageState::Unavailable` status message rather than synthetic `100%` quota values.

---

## 6. History & Cross-Backend `/resume`

- **Persistence:** Consolidated turn blocks (`user`, `assistant`, `thought`, `tool`) are written atomically to SQLite WAL (`history.db`) via a dedicated worker (`src/infra/history/worker.rs`) with a per-tab `persisted_block_id` watermark and versioned schema migrations (`migrations.rs`, v2 `backend` column backfill).
- **Live Snapshot Delivery:** The history worker publishes local SQLite sessions before scanning external databases (`conversation_summaries.db`, `opencode.db`), and `src/ui/mod.rs` subscribes to `history.subscribe()` to refresh open `/resume` modals live while preserving search query, selection, and pending delete state.
- **Hydration (`hydrate_session_blocking`):** Resolves transcripts in three layers via centralized read-only SQLite helpers (`sqlite.rs`): (1) Agy JSONL transcript, (2) OpenCode `opencode.db` `session_message` + `session_part` (ordered by `ordinal`/`time_created` with inline `data.content` fallback for legacy sessions), and (3) Frontal `history.db` `messages` fallback.
- **Titles & Deletion:** Monotonic `TitleSource` precedence preserves `/rename` custom titles across optimistic updates and worker reconciliation; `deleted_sessions` tombstones prevent deleted sessions from reappearing and trigger external cleanup via `BackendRegistry::should_delete_external_session`.
