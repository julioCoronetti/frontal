# Frontal

Asynchronous, decoupled Terminal User Interface (TUI) harness in **Rust** (`0.22.0`) for driving agentic CLI backends — **Antigravity CLI (`agy`)** over ACP (JSON-RPC 2.0) and **OpenCode (`opencode`)** over NDJSON — at a stable **60 FPS** with zero external runtime dependencies.

---

## 1. Overview

Frontal isolates terminal rendering from AI engine execution by communicating with child CLI processes over structured pipes (`stdin`/`stdout`). The presentation layer consumes canonical `StreamEvent` envelopes on a non-blocking `tokio::select!` loop, keeping scrolling, editing, and tab switching responsive under continuous token streams.

### Supported Backends
- **Antigravity (`agy`, default):** Persistent bidirectional `agy acp --stdio` JSON-RPC 2.0 process (`AcpEngine`) with RFC 4648 Base64 multimodal image attachments, async permission handling, and live `usage_update` context telemetry.
- **OpenCode (`opencode`):** Lazy-spawned per-turn supervisor (`OpenCodeEngine`) executing `opencode run --format json --thinking` with `--file` attachments, `#variant` reasoning effort mapping, and native `opencode.db` session hydration.
- **Fixture Replay (`--replay-file`):** Deterministic in-process `.ndjson` replay (`FixtureReplayEngine`) for offline testing.

---

## 2. Capabilities

- **60 FPS Incremental Rendering:** Two-level `RenderCache` (L1 immutable `MessageBlock` AST + active-width L2 visual line cache with $O(\log B)$ prefix-sum lookup), incremental frozen-prefix Markdown streaming (`pulldown-cmark`), and checkpointed `syntect` syntax highlighting.
- **Multi-Session Tabs:** Independent `TabState` per tab with $O(1)$ switching, background streaming indicators, queued prompt handling during active turns or respawns, and isolated cross-backend `conversation_id` tracking.
- **Multiline Prompt Editor & Multimodal Input:** `ropey` B-Tree buffer with layout caching, atomic `@file` / `/command` / `[Image #N]` extmarks, automatic paste folding (`> 5` lines), native clipboard RGBA-to-PNG capture (`Ctrl+V` / `Alt+V`) backed by a pure-Rust DEFLATE encoder and SHA-256 LRU media cache (`~/.frontal/cache/media/`), drag-and-drop image paths, and OSC 52 copy fallback.
- **Context Telemetry & `/compact` Indicator:** Responsive Context Sidebar (`>= 100` cols, `Ctrl+B` toggle) and narrow-screen footer gauge displaying real token usage against the model's usable context window, semaphore status (`< 50%` green, `50–74%` yellow, `>= 75%` red with explicit `Run /compact` warning), and live updates from ACP `usage_update.used`.
- **Unified Multi-Backend Workflows:** Runtime model discovery (`agy models`, `opencode models`) with live modal refresh and effort selector (`/model`), backend-aware execution modes (`/mode`), real CLI/API quota and OpenCode stats (`/quota`), and unified SQLite WAL + external session history (`/resume`, `/rename`, two-step deletion).
- **Process Isolation & Safety Guardian:** Every child engine spawns in its own POSIX process group (`setpgid(0, 0)`, `PR_SET_PDEATHSIG(SIGTERM)`) with dedicated reaper escalation (`SIGINT` -> `SIGTERM` -> `SIGKILL`). Destructive shell/SQL tool calls trigger an interactive containment modal before execution.

---

## 3. Commands & Keybindings

### Slash Commands

| Command | Action |
| :--- | :--- |
| `/new` | Open a new session tab |
| `/model` | Select backend provider, model, and reasoning effort |
| `/mode` | Switch execution mode (`auto`, `plan`, `accept-edits` on Agy; `auto`, `plan` on OpenCode) |
| `/resume` | Browse, search, resume, or delete past sessions across Agy and OpenCode |
| `/rename <title>` | Set a custom title for the active session |
| `/quota` | View live backend quota and OpenCode usage/tool statistics |
| `/clear` | Clear the active conversation viewport |
| `/help` | Display version and command reference |
| `/quit` / `/exit` | Exit Frontal cleanly |

### Keybindings

| Shortcut | Action |
| :--- | :--- |
| `Enter` / `Shift+Enter` (`Alt+Enter`, `Ctrl+J`) | Submit prompt / insert newline |
| `Esc` (×2 within `1500 ms`) | Interrupt active turn |
| `Ctrl+C` | Copy selection, clear input, or quit when empty |
| `Ctrl+Q` | Quit |
| `Ctrl+P` | Open command palette |
| `Ctrl+T` / `Ctrl+W` / `Alt+1..9` | New tab / close or reset tab / switch tab |
| `Ctrl+B` | Toggle Context Sidebar |
| `Ctrl+V` / `Alt+V` | Paste text or clipboard image |

---

## 4. Architecture & Technology Stack

Frontal is organized into a single Cargo crate with mechanically enforced unidirectional layers (`ui -> infra -> core`):

| Layer | Responsibility | Key Crates |
| :--- | :--- | :--- |
| **Core (`src/core/`)** | Pure domain types, NDJSON/ACP parsers, backend descriptors, `ModelSpec`, risk matrix, config/usage schemas (zero I/O) | `serde`, `serde_json` |
| **Infra (`src/infra/`)** | `BackendRegistry`, `AcpEngine`, `OpenCodeEngine`, POSIX process reaper, `SessionManager`, SQLite WAL `PromptHistory`, `UsageService`, clipboard/PNG/LRU cache | `tokio`, `tokio-util`, `rusqlite`, `arboard`, `libc`, `bytes`, `futures-util` |
| **UI (`src/ui/`)** | Non-blocking 60 FPS event loop, `TabState`/`TurnState`, L1/L2 `RenderCache`, Markdown/highlighting, `PromptEditor`, floating modals, Atlas Crimson theme | `ratatui`, `crossterm`, `ropey`, `pulldown-cmark`, `syntect` |

Layer rules, runtime invariants, ADRs, and the 10-release structural audit protocol are defined in [ARCHITECTURE.md](./ARCHITECTURE.md).

---

## 5. Build, Test, and Run

### Prerequisites
- Stable Rust toolchain (`cargo`, `rustc`, 2021 edition).
- At least one supported backend binary in `PATH` (`agy` and/or `opencode`), or explicit paths via `--agy-bin` / `--opencode-bin`.

### Build & Verification
```bash
# Optimized release build
cargo build --release

# Full integration & unit test suite across 8 hermetic domains
cargo test --quiet

# Full repository quality gate (formatting, clippy -D warnings, boundaries, wiki parity, tests)
.agents/skills/frontal-quality-gate/scripts/quality_gate.sh --full
```

### Usage Examples
```bash
# Standard interactive TUI
cargo run --release

# Launch with specific model, reasoning effort, and mode
cargo run --release -- --model gemini-4-neon --effort high --mode plan

# Override backend binary paths
cargo run --release -- --agy-bin /path/to/agy --opencode-bin /path/to/opencode

# Resume an existing conversation by ID
cargo run --release -- --conversation <ID>

# Headless single-prompt execution
cargo run --release -- --headless -p "Summarize the repository architecture"
```

---

## 6. Documentation

- **[ARCHITECTURE.md](./ARCHITECTURE.md):** Canonical layer contract, runtime invariants, ADRs, and 10-release audit protocol.
- **[GitHub Wiki — Home](https://github.com/julioCoronetti/frontal/wiki/Home):** Overview, stack, commands, and quickstart.
- **[GitHub Wiki — Frontal-Architecture](https://github.com/julioCoronetti/frontal/wiki/Frontal-Architecture):** System topology, multi-engine multiplexing, Atlas Crimson theme, and 8-domain test matrix.
- **[.agents/docs/structure.md](./.agents/docs/structure.md):** Complete module-by-module source and test index.
