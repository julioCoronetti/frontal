#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"
source "$ROOT_DIR/.agents/scripts/constants.sh"

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

MODE="full"
DOMAIN=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --fast)
      MODE="fast"
      shift
      ;;
    --full)
      MODE="full"
      shift
      ;;
    --domain)
      if [[ $# -lt 2 ]]; then
        echo "Error: --domain requires a domain name (e.g. architecture, engine_and_session)." >&2
        exit 1
      fi
      MODE="domain"
      DOMAIN="${2#domains::}"
      shift 2
      ;;
    --domain=*)
      MODE="domain"
      DOMAIN="${1#--domain=}"
      DOMAIN="${DOMAIN#domains::}"
      shift
      ;;
    -h|--help)
      echo "Usage: $0 [--fast | --domain <name> | --full]"
      exit 0
      ;;
    *)
      echo "Error: Unknown argument '$1'." >&2
      exit 1
      ;;
  esac
done

errors=0

if [[ "${CI:-}" != "true" ]]; then
  hooks_path="$(git config --get core.hooksPath 2>/dev/null || true)"
  if [[ "$hooks_path" != ".githooks" ]]; then
    echo "Quality gate warning: core.hooksPath is not set to .githooks (run: git config core.hooksPath .githooks)." >&2
  fi
fi

if [[ ! -f "$ROOT_DIR/.agents/hooks.json" ]]; then
  echo "Error: .agents/hooks.json is missing." >&2
  errors=$((errors + 1))
elif ! "$PYTHON_BIN" -c 'import json, sys; json.load(open(sys.argv[1], encoding="utf-8"))' "$ROOT_DIR/.agents/hooks.json"; then
  echo "Error: .agents/hooks.json contains invalid JSON." >&2
  errors=$((errors + 1))
fi

if [[ "$MODE" != "full" ]]; then
  if [[ ! -f "$ROOT_DIR/.agents/feature_map.json" ]]; then
    echo "Error: .agents/feature_map.json is missing." >&2
    errors=$((errors + 1))
  elif ! "$PYTHON_BIN" -c 'import json, sys; json.load(open(sys.argv[1], encoding="utf-8"))' "$ROOT_DIR/.agents/feature_map.json"; then
    echo "Error: .agents/feature_map.json contains invalid JSON." >&2
    errors=$((errors + 1))
  fi
fi

hook_state="$ROOT_DIR/.agents/hooks/_state.py"
if [[ ! -f "$hook_state" ]] || ! "$PYTHON_BIN" -B -c '
import sys
with open(sys.argv[1], encoding="utf-8") as f:
    compile(f.read(), sys.argv[1], "exec")
' "$hook_state"; then
  echo "Error: $hook_state is missing or failed syntax check." >&2
  errors=$((errors + 1))
fi

for h in "${HOOK_SCRIPTS[@]}"; do
  hpath="$ROOT_DIR/.agents/hooks/$h"
  if [[ ! -x "$hpath" ]]; then
    echo "Error: $hpath must exist and be executable." >&2
    errors=$((errors + 1))
  elif ! bash -n "$hpath"; then
    errors=$((errors + 1))
  fi
done

for spath in "$ROOT_DIR"/.agents/scripts/*.sh "$ROOT_DIR"/.agents/skills/*/scripts/*.sh "$ROOT_DIR"/.githooks/*; do
  if [[ ! -f "$spath" ]]; then
    continue
  fi
  if [[ ! -x "$spath" ]]; then
    echo "Error: $spath must be executable." >&2
    errors=$((errors + 1))
  elif ! bash -n "$spath"; then
    errors=$((errors + 1))
  fi
  rel_spath="${spath#"$ROOT_DIR"/}"
  index_mode="$(git ls-files --stage -- "$rel_spath" | awk '{print $1}')"
  if [[ -n "$index_mode" && "$index_mode" != "100755" ]]; then
    echo "Error: $rel_spath must have Git mode 100755 (observed $index_mode)." >&2
    errors=$((errors + 1))
  fi
done

wf_script="$ROOT_DIR/.agents/skills/frontal-quality-gate/scripts/audit_workflow.py"
if [[ ! -f "$wf_script" ]] || ! "$PYTHON_BIN" -c '
import sys
with open(sys.argv[1], encoding="utf-8") as f:
    wrapped = "async def _wf():\n" + "".join("    " + line for line in f)
compile(wrapped, sys.argv[1], "exec")
' "$wf_script"; then
  echo "Error: $wf_script is missing or failed syntax check." >&2
  errors=$((errors + 1))
fi

if [[ "$MODE" == "full" ]]; then
  if ! "$ROOT_DIR/.agents/scripts/sync_generated.sh" --check; then
    errors=$((errors + 1))
  fi

  staged_count=$(git diff --cached --name-only | wc -l)
  unstaged_count=$(git diff --name-only | wc -l)

  if [[ "${ALLOW_PARTIAL_STAGING:-0}" != "1" ]] && [[ "$staged_count" -gt 0 ]] && [[ "$unstaged_count" -gt 0 ]]; then
    echo "Error: Partial staging detected ($staged_count staged, $unstaged_count unstaged tracked file(s)). Stage all slice files or stash unstaged changes (set ALLOW_PARTIAL_STAGING=1 to override)." >&2
    errors=$((errors + 1))
  fi

  if [[ "${ATOMIC_OVERRIDE:-0}" != "1" ]]; then
    if [[ "$staged_count" -gt 0 ]]; then
      if [[ "$staged_count" -gt "$ATOMIC_FILE_LIMIT" ]]; then
        echo "Error: Atomic commit threshold exceeded ($staged_count staged files, max $ATOMIC_FILE_LIMIT allowed; set ATOMIC_OVERRIDE=1)." >&2
        errors=$((errors + 1))
      fi
    else
      tracked_dirty=$(git status --porcelain --untracked-files=no | wc -l)
      if [[ "$tracked_dirty" -gt "$ATOMIC_FILE_LIMIT" ]]; then
        echo "Error: Atomic commit threshold exceeded ($tracked_dirty modified tracked files, max $ATOMIC_FILE_LIMIT allowed). Stage <= $ATOMIC_FILE_LIMIT files per slice or set ATOMIC_OVERRIDE=1." >&2
        errors=$((errors + 1))
      fi
    fi
  fi
fi

if ! find src tests -path '*/target' -prune -o -name '*.rs' -print | sort | xargs awk -v ceiling="$LINE_CEILING" '
  FNR == 1 {
    if (prev > ceiling) {
      printf "Error: %s exceeds %d-line ceiling (%d lines).\n", pfile, ceiling, prev > "/dev/stderr"
      fail = 1
    }
    pfile = FILENAME
  }
  { prev = FNR }
  END {
    if (prev > ceiling) {
      printf "Error: %s exceeds %d-line ceiling (%d lines).\n", pfile, ceiling, prev > "/dev/stderr"
      fail = 1
    }
    exit fail
  }
'; then
  errors=$((errors + 1))
fi

if ! cargo fmt --check; then
  errors=$((errors + 1))
fi

if [[ "$MODE" == "full" ]]; then
  if [[ ! -d "$ROOT_DIR/docs/wiki" ]]; then
    echo "Error: Canonical wiki directory docs/wiki is missing." >&2
    errors=$((errors + 1))
  elif ! "$ROOT_DIR/.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh" check-invariants; then
    errors=$((errors + 1))
  fi
fi

if [[ "$errors" -gt 0 ]]; then
  echo "Quality gate aborted during static pre-checks ($errors failure(s)). Fix before compiling." >&2
  exit 1
fi

TEST_EXTRA_ARGS=()
if [[ -n "${FRONTAL_TEST_THREADS:-}" ]]; then
  TEST_EXTRA_ARGS=(-- "--test-threads=${FRONTAL_TEST_THREADS}")
elif [[ "${CI:-}" == "true" ]]; then
  TEST_EXTRA_ARGS=(-- "--test-threads=4")
fi

case "$MODE" in
  fast)
    cargo check --workspace --all-targets --quiet
    echo "Quality gate (--fast) passed: hooks, ${LINE_CEILING}-line ceiling, fmt, and cargo check verified."
    ;;
  domain)
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --test suite "domains::${DOMAIN}" --quiet ${TEST_EXTRA_ARGS[@]+"${TEST_EXTRA_ARGS[@]}"}
    echo "Quality gate (--domain ${DOMAIN}) passed: hooks, ${LINE_CEILING}-line ceiling, fmt, clippy, and domain tests verified."
    ;;
  full)
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --quiet ${TEST_EXTRA_ARGS[@]+"${TEST_EXTRA_ARGS[@]}"}
    if command -v cargo-deny >/dev/null 2>&1; then
      cargo deny check --hide-inclusion-graph
    elif [[ "${CI:-}" == "true" ]]; then
      echo "Quality gate error: cargo-deny is required in CI for supply-chain verification." >&2
      exit 1
    else
      echo "Quality gate warning: cargo-deny not installed; skipping local supply-chain check." >&2
    fi
    if [[ -d "$ROOT_DIR/tests/specs" ]]; then
      QUINT_BIN=""
      if command -v quint >/dev/null 2>&1; then
        QUINT_BIN="$(command -v quint)"
      elif [[ -x "$HOME/.local/bin/quint" ]]; then
        QUINT_BIN="$HOME/.local/bin/quint"
      fi
      if [[ -n "$QUINT_BIN" ]]; then
        for spec in "$ROOT_DIR"/tests/specs/*.qnt; do
          if [[ -f "$spec" ]]; then
            "$QUINT_BIN" typecheck "$spec"
            "$QUINT_BIN" run --max-samples=1000 --max-steps=20 --invariant=inv "$spec"
          fi
        done
      elif [[ "${CI:-}" == "true" ]]; then
        echo "Quality gate error: quint is required in CI for formal specification verification." >&2
        exit 1
      else
        echo "Quality gate warning: quint not installed; skipping local formal spec checks." >&2
      fi
    fi
    if [[ -x "$ROOT_DIR/.agents/scripts/health_metrics.sh" ]]; then
      "$ROOT_DIR/.agents/scripts/health_metrics.sh"
    fi
    echo "Quality gate (--full) passed: hooks, generated metadata, atomic limit, ${LINE_CEILING}-line ceiling, fmt, wiki invariants, clippy, full test suite, and structural health metrics verified."
    ;;
esac
