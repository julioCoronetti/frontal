# Frontal

Asynchronous, decoupled, cross-platform (**Linux and native Windows**) Terminal User Interface (TUI) harness in **Rust** for driving agentic CLI backends — **Antigravity CLI (`agy`)** over ACP (JSON-RPC 2.0) and **OpenCode (`opencode`)** over NDJSON — at a stable **60 FPS** with zero external runtime dependencies.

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
- **Process Isolation, Synchronized Rendering & Safety Guardian:** Every child engine spawns in an isolated process group (`setpgid(0, 0)` + `PR_SET_PDEATHSIG(SIGTERM)` on Unix; zero-dependency Win32 Job Objects on Windows, ADR-009) with dedicated reaper escalation, while `TerminalGuard` buffers stdout and wraps frames in DEC Mode 2026 (`BeginSynchronizedUpdate`/`EndSynchronizedUpdate`). Destructive shell/SQL tool calls trigger an interactive containment modal before execution.

---

## 3. Commands & Keybindings

The canonical catalog of slash commands, modals, keybindings, and dependencies is auto-generated in [.agents/feature_map.json](./.agents/feature_map.json) (and available in-app via `/help` and `Ctrl+P`). Key essentials:

<!-- AUTO-GEN:COMMANDS:START -->
- **Core Slash Commands:** `/new`, `/model`, `/mode`, `/resume`, `/rename`, `/quota`, `/clear`, `/compact`, `/quit` (`/exit`), `/help`.
<!-- AUTO-GEN:COMMANDS:END -->
- **Core Keybindings:** `Enter` (submit), `Shift+Enter` / `Alt+Enter` / `Ctrl+J` (newline), `Esc` ×2 (interrupt turn), `Ctrl+P` (command palette), `Ctrl+T` / `Ctrl+W` / `Alt+1..9` (tabs), `Ctrl+B` (sidebar), `Ctrl+V` / `Alt+V` (paste text/image), `Ctrl+C` (copy/clear/quit), `Ctrl+Q` (quit).
<!-- AUTO-GEN:CI_PLATFORMS:START -->
- **CI Verification Targets:** `ubuntu-latest`, `windows-latest`.
<!-- AUTO-GEN:CI_PLATFORMS:END -->

---

## 4. Architecture & Technology Stack

Frontal is organized as a hybrid Cargo workspace (`frontal` + isolated pure crate `frontal-core`) with mechanically enforced unidirectional layers (`ui -> infra -> core`):

| Layer | Responsibility | Key Crates |
| :--- | :--- | :--- |
| **Core (`crates/frontal-core/src/`)** | Pure domain types, NDJSON/ACP parsers, backend descriptors, `ModelSpec`, risk matrix, config/usage schemas | `serde`, `serde_json` |
| **Infra (`src/infra/`)** | `BackendRegistry`, `AcpEngine`, `OpenCodeEngine`, cross-platform process reaper, `paths`, `SessionManager`, SQLite WAL `PromptHistory`, `UsageService`, clipboard/PNG/LRU cache | `tokio`, `tokio-util`, `rusqlite`, `arboard`, `libc` (Unix), `bytes`, `futures-util` |
| **UI (`src/ui/`)** | Non-blocking 60 FPS event loop, `TabState`/`TurnState`, L1/L2 `RenderCache`, Markdown/highlighting, `PromptEditor`, floating modals, Atlas Crimson theme | `ratatui`, `crossterm`, `ropey`, `pulldown-cmark`, `syntect` |

Layer rules, runtime invariants, ADRs, and the 10-release structural audit protocol are defined in [ARCHITECTURE.md](./ARCHITECTURE.md).

---

## 5. Build, Test, and Run

### Prerequisites
- Stable Rust toolchain (`cargo`, `rustc`, 2021 edition). On Windows, Visual Studio C++ Build Tools (MSVC) and Git Bash (for `.agents/` scripts).
- At least one supported backend binary in `PATH` (`agy` and/or `opencode`), or explicit paths via `--agy-bin` / `--opencode-bin`.

### Build & Verification
```bash
# Activate versioned Git hooks once per clone (pre-commit + pre-push)
git config core.hooksPath .githooks

# Optimized release build
cargo build --release

# Full integration & unit test suite across all hermetic test domains
cargo test --quiet

# Full repository quality gate (formatting, clippy -D warnings, boundaries, wiki invariants, generated metadata, doc drift, tests)
# On Windows (Git Bash), prefix with FRONTAL_TEST_THREADS=2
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
- **[GitHub Wiki — Frontal-Architecture](https://github.com/julioCoronetti/frontal/wiki/Frontal-Architecture):** System topology, multi-engine multiplexing, Atlas Crimson theme, and hermetic test domain matrix.
- **[.agents/docs/structure.md](./.agents/docs/structure.md)** & **[.agents/feature_map.json](./.agents/feature_map.json):** Auto-generated module, command, keybinding, and test index.
