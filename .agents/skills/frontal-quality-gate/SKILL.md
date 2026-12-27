---
name: frontal-quality-gate
description: Runs the Frontal quality gate (--fast, --domain <name>, and --full) and parallel run_workflow codebase audits. Use during edit iteration, before committing slices, and for multi-module audits.
---

## Steps
1. Run the fast check during edit iteration:
   `.agents/skills/frontal-quality-gate/scripts/quality_gate.sh --fast`
2. Run a targeted domain check when iterating on a single test domain:
   `.agents/skills/frontal-quality-gate/scripts/quality_gate.sh --domain <domain_name>`
3. Run the full gate before every commit (set `ATOMIC_OVERRIDE=1` only when an indivisible slice exceeds 5 files; `ALLOW_PARTIAL_STAGING=1` to override partial staging; on Windows Git Bash, prefix with `FRONTAL_TEST_THREADS=2`):
   `.agents/skills/frontal-quality-gate/scripts/quality_gate.sh --full`
4. Verify the selected command exits `0`; on failure, fix all reported formatting, clippy, or architecture errors in one batch and re-run.
5. For multi-module codebase audits or cross-domain sweeps, invoke `run_workflow` with `ScriptPath: "<repo-root>/.agents/skills/frontal-quality-gate/scripts/audit_workflow.py"` and pass `{"targets": [...], "objective": "..."}` in `Args`; resolve `<repo-root>` per environment via `git rev-parse --show-toplevel`.
6. On Linux, if local verification tools (`cargo-deny`, `quint`, `cargo-kani`, `cargo-fuzz`, `cargo-mutants`, `cargo-nextest`, `nightly`) are missing, install them once via `.agents/scripts/install_verification_tools.sh` (on Windows, run `quality_gate.sh --full` via Git Bash with `FRONTAL_TEST_THREADS=2` while Kani, `cargo-fuzz`, `cargo-mutants`, and Quint execute automatically in CI `ubuntu-latest`). Dedicated Linux deep-verification commands: `cargo kani`, `cargo +nightly fuzz run --fuzz-dir tests/fuzz <target> -- -max_total_time=20`, and `git diff develop...HEAD > /tmp/branch.diff && cargo mutants --config tests/mutants.toml --in-diff /tmp/branch.diff` (or `--file <path>`).
