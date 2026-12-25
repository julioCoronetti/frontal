## Guardrails
- `Cargo.toml` is the single source of truth for package version (immutable during `In Progress`; deps & lints mechanically enforced by `domains::architecture::dependencies`); bump patch or minor only in an authorized `Done` commit with annotated `vX.Y.Z` tag (CLI `-V` and TUI `/help` read `CARGO_PKG_VERSION` automatically).
- Keep commits to 1 logical change (`<= 5` files unless `ATOMIC_OVERRIDE=1`) and keep `docs/wiki/` in sync (published to GitHub Wiki on `main` releases via `sync-wiki.yml`).
- Delegate multi-file `.rs` exploration (`>= 8` reads) to `invoke_subagent(research)` or `run_workflow` before reading source files in the primary context.
- Every new feature, fix, and test must remain cross-platform (**Linux + Windows**) and pass both `ubuntu-latest` and `windows-latest` CI jobs.

## Commands
- Activate repo Git hooks (`pre-commit` + `pre-push`): `git config core.hooksPath .githooks`
- Snapshot (`--files`, `--board [id]`): `.agents/skills/frontal-context/scripts/bootstrap.sh`
- Sync generated manifests (`--check` to verify drift): `.agents/scripts/sync_generated.sh`
- Atomic commit (`.git/FRONTAL_COMMIT_EDITMSG` or flags): `.agents/skills/frontal-card-lifecycle/scripts/card_lifecycle.sh commit`
- Quality gate (`--fast`, `--domain <name>`, `--full`): `.agents/skills/frontal-quality-gate/scripts/quality_gate.sh`
- Install local 7-pillar verification tools on Linux (`nightly`, `cargo-deny`, `quint`, `cargo-kani`, `cargo-fuzz`, `cargo-mutants`, `cargo-nextest`; on Windows, run `.agents/` scripts via Git Bash while Kani/Fuzz/Mutants/Quint run in CI `ubuntu-latest`): `.agents/scripts/install_verification_tools.sh`
- Full suite (`tests/suite.rs`): `cargo test --quiet`
- Targeted domain (discover active domains via `bootstrap.sh` or `.agents/feature_map.json`): `cargo test --test suite domains::<domain>`

## Invariants & Traps
- RenderCache L1 stores immutable `MessageBlock` AST; L2 caches width-wrapped lines by `(width, revision)` — invalidate only L2 on resize/toggle for 60 FPS streaming.
- Never run synchronous disk I/O, SQLite queries, or subprocess scans inside `tokio::select!` (`src/ui/mod.rs`); route stream events through `TabState::apply_stream_event`.
- Keep generated `.agents/feature_map.json`, `.agents/docs/structure.md`, and `AUTO-GEN` blocks in `README.md` and `docs/wiki/Home.md` synchronized via `.agents/scripts/sync_generated.sh` (mechanically verified by `quality_gate.sh --full` and `domains::architecture::feature_map`).
- Isolate test fixtures with `PromptHistory::open_in_memory()`, `SystemClipboard::new_isolated()`, `EngineConfig::new_isolated()`, and `EnvRestore`.
- Resolve OS directories and executables (`HOME`/`USERPROFILE`, `XDG_DATA_HOME`/`LOCALAPPDATA`, `.exe`/`.cmd`) exclusively through `src/infra/paths.rs`.
- Never use `libc` or `std::os::unix` outside `#[cfg(unix)]` (in production `src/`, `libc` is restricted to `src/infra/process/unix.rs`).
- Write mock subprocess tests via `tests/common/mock_script.rs` (`write_mock_bash` / `write_mock_python`) normalizing `\` to `/` in interpolated Bash paths; on Windows run `quality_gate.sh --full` via Git Bash with `FRONTAL_TEST_THREADS=2`.

## Documentation & Knowledge Index
- Architectural contract, layer rules, ADRs, and 10-bump audit protocol: read `ARCHITECTURE.md` before structural changes.
- Session refresh, file line counts, or Project Board lookup: follow `.agents/skills/frontal-context/SKILL.md`.
- Mid-edit checks, full gate, or parallel codebase audits: follow `.agents/skills/frontal-quality-gate/SKILL.md`.
- Commits, SemVer bumps, release tags, or closing Board cards: follow `.agents/skills/frontal-card-lifecycle/SKILL.md`.
- Editing `docs/wiki/` pages or validating wiki invariants: follow `.agents/skills/frontal-wiki-sync/SKILL.md`.
- Multi-harness engine, `/model`, or `/quota` changes: read `.agents/docs/multi_harness_architecture.md` before modifying engine or modal code.
- Auto-generated module and test index: read `.agents/docs/structure.md` or `.agents/feature_map.json`.
- Subagent delegation boundaries and parallel audit workflow usage: read `.agents/docs/subagents.md` first.
- GitHub Wiki or Project Board references: read `.agents/docs/sources.md`.
