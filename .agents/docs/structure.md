# Frontal Repository Structure

> Auto-generated from the live filesystem by `.agents/scripts/sync_generated.sh`. Do not edit manually.

## Core Domain (`crates/frontal-core/src/`)
- `crates/frontal-core/src/backend.rs`
- `crates/frontal-core/src/config.rs`
- `crates/frontal-core/src/gzip.rs`
- `crates/frontal-core/src/history.rs`
- `crates/frontal-core/src/lib.rs`
- `crates/frontal-core/src/media.rs`
- `crates/frontal-core/src/model_catalog.rs`
- `crates/frontal-core/src/model_spec.rs`
- `crates/frontal-core/src/protocol/`: `acp.rs`, `agy.rs`, `events.rs`, `mod.rs`, `opencode.rs`
- `crates/frontal-core/src/security/`: `mod.rs`, `shell.rs`, `sql.rs`, `windows_shell.rs`
- `crates/frontal-core/src/usage/`: `mod.rs`, `opencode_parse.rs`, `parse.rs`

## Infrastructure & IPC (`src/infra/`)
- `src/infra/config_store.rs`
- `src/infra/fs_search.rs`
- `src/infra/mod.rs`
- `src/infra/model_catalog.rs`
- `src/infra/paths.rs`
- `src/infra/process_tests.rs`
- `src/infra/sqlite.rs`
- `src/infra/backends/`: `agent.rs`, `agy.rs`, `compact.rs`, `mod.rs`, `opencode.rs`, `opencode_store/messages.rs`, `opencode_store/mod.rs`, `transcript.rs`
- `src/infra/clipboard/`: `deflate.rs`, `image_codec.rs`, `media_cache.rs`, `mod.rs`, `platform.rs`
- `src/infra/engine/`: `acp/coordinator.rs`, `acp/handshake.rs`, `acp/mod.rs`, `acp/setup.rs`, `lifecycle.rs`, `mod.rs`, `opencode.rs`
- `src/infra/history/`: `api.rs`, `external.rs`, `hydrate.rs`, `messages.rs`, `migrations.rs`, `mod.rs`, `session_types.rs`, `sessions.rs`, `sync.rs`, `telemetry.rs`, `worker.rs`
- `src/infra/process/`: `mod.rs`, `reaper.rs`, `unix.rs`, `windows.rs`
- `src/infra/session/`: `config.rs`, `lifecycle.rs`, `mod.rs`
- `src/infra/transport/`: `mod.rs`, `opencode.rs`, `replay.rs`
- `src/infra/usage/`: `cli.rs`, `fetch.rs`, `mod.rs`, `opencode_api.rs`, `stats.rs`

## Terminal Interface (`src/ui/`)
- `src/ui/autocomplete.rs`
- `src/ui/bg_events.rs`
- `src/ui/commands_registry.rs`
- `src/ui/highlight.rs`
- `src/ui/history.rs`
- `src/ui/labels.rs`
- `src/ui/mod.rs`
- `src/ui/notify.rs`
- `src/ui/tab.rs`
- `src/ui/terminal.rs`
- `src/ui/theme.rs`
- `src/ui/viewport.rs`
- `src/ui/app/`: `commands/mod.rs`, `commands/modals.rs`, `commands/resume.rs`, `compact.rs`, `events/keyboard.rs`, `events/mod.rs`, `events/mouse.rs`, `mod.rs`, `render/chrome.rs`, `render/input.rs`, `render/mod.rs`, `render/panes.rs`, `render/welcome.rs`, `respawn.rs`, `respawn_io.rs`, `respawn_tests.rs`, `stream.rs`, `tabs.rs`
- `src/ui/cache/`: `format.rs`, `mod.rs`, `slice.rs`, `streaming.rs`, `user_format.rs`
- `src/ui/editor/`: `mod.rs`, `mutations.rs`, `navigation.rs`, `wrap.rs`
- `src/ui/markdown/`: `mod.rs`, `normalize.rs`, `parse.rs`, `render.rs`, `wrap.rs`
- `src/ui/modal/`: `commands.rs`, `danger.rs`, `mod.rs`, `model_effort/mod.rs`, `model_effort/providers.rs`, `model_effort/render.rs`, `select/mod.rs`, `select/render.rs`, `usage/fetch.rs`, `usage/input.rs`, `usage/mod.rs`, `usage/opencode_api.rs`, `usage/render.rs`, `usage/stats.rs`, `usage/stats_render.rs`

## Entrypoints (`src/`)
- `src/cli.rs`
- `src/kani_proofs.rs`
- `src/lib.rs`
- `src/main.rs`

## Integration Test Domains (`tests/domains/`)
- `tests/domains/mod.rs`
- `tests/domains/protocol_and_cli.rs`
- `tests/domains/viewport_and_clipboard.rs`
- `tests/domains/architecture/`: `anti_bypass.rs`, `boundaries.rs`, `boundaries_tests.rs`, `boundary_matchers.rs`, `config_parity.rs`, `dag.rs`, `dependencies.rs`, `doc_drift.rs`, `feature_map.rs`, `governance.rs`, `invariants.rs`, `lexer.rs`, `mod.rs`, `runtime_safety.rs`, `test_isolation.rs`
- `tests/domains/cache_and_markdown/`: `cache_l1_l2.rs`, `markdown_ast.rs`, `mod.rs`, `property_invariants.rs`, `proptest_suite.rs`, `scale_baseline.rs`, `table_wrap.rs`, `tool_clamping.rs`
- `tests/domains/editor_and_history/`: `agent_async.rs`, `core.rs`, `media.rs`, `migrations.rs`, `mod.rs`, `opencode_hydration.rs`, `opencode_sync.rs`, `shortcuts.rs`
- `tests/domains/engine_and_session/`: `acp.rs`, `acp_lifecycle.rs`, `compact.rs`, `core_mutants.rs`, `cross_platform.rs`, `gzip_mutants.rs`, `init_race.rs`, `lifecycle.rs`, `loom_concurrency.rs`, `media.rs`, `mod.rs`, `model_catalog.rs`, `model_identity.rs`, `opencode.rs`, `pgid_runtime.rs`, `protocol_mutants.rs`, `turn_meta.rs`
- `tests/domains/security/`: `mod.rs`, `shell_eval.rs`, `shell_parsing.rs`, `sql.rs`
- `tests/domains/tabs_and_modals/`: `compact_command.rs`, `history_resume.rs`, `mod.rs`, `modals.rs`, `mode_commands.rs`, `model_discovery.rs`, `model_effort.rs`, `opencode_parse.rs`, `respawn_regression.rs`, `resume.rs`, `resume_delete.rs`, `resume_telemetry.rs`, `select.rs`, `sidebar_toggle.rs`, `tab_bar_mouse.rs`, `tabs.rs`, `unified_resume.rs`, `usage.rs`, `usage_parse.rs`, `usage_stats.rs`, `usage_telemetry.rs`
- `tests/domains/tui_integration/`: `context_gauge.rs`, `input_and_events.rs`, `input_tail.rs`, `interrupt.rs`, `media.rs`, `mod.rs`, `modal_cursor.rs`, `pty_runtime.rs`, `rendering.rs`, `rendering_tail.rs`, `stateful_explorer.rs`, `tab_bar_rendering.rs`, `welcome.rs`

## Test Harness (`tests/`)
- `tests/suite.rs`
- `tests/common/mock_script.rs`
- `tests/common/mod.rs`
