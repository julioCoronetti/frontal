#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

WIKI_SOURCE_DIR="$ROOT_DIR/docs/wiki"

usage() {
  echo "Usage: $0 {status|check|check-invariants}" >&2
  exit 1
}

validate_docs() {
  local current_version
  current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)

  "$PYTHON_BIN" -B - "$ROOT_DIR" "$WIKI_SOURCE_DIR" <<'PY'
import glob
import os
import sys

root_dir, wiki_dir = sys.argv[1], sys.argv[2]
sys.path.insert(0, os.path.join(root_dir, ".agents", "hooks"))
import _state

required = ("Home.md", "Frontal-Architecture.md")
for name in required:
    path = os.path.join(wiki_dir, name)
    if not os.path.isfile(path):
        print(f"Error: Expected wiki page missing: {path}", file=sys.stderr)
        sys.exit(1)

md_files = sorted(glob.glob(os.path.join(wiki_dir, "*.md")))
if not md_files:
    print(f"Error: No markdown files found in {wiki_dir}", file=sys.stderr)
    sys.exit(1)

for doc in md_files:
    with open(doc, "r", encoding="utf-8") as f:
        text = f.read()
    found = _state.find_hardcoded_semver(text)
    if found:
        rel = os.path.relpath(doc, root_dir).replace("\\", "/")
        print(
            f"Error: Hardcoded SemVer token '{found}' found in {rel} (Cargo.toml is the single source of truth).",
            file=sys.stderr,
        )
        sys.exit(1)
PY

  echo "Wiki invariant checks passed (Cargo.toml version: $current_version; zero hardcoded versions in docs/wiki)."
}

cmd="${1:-}"

case "$cmd" in
  status)
    git status -s -- docs/wiki
    ;;
  check)
    uncommitted=$(git status --porcelain -- docs/wiki)
    if [[ -n "$uncommitted" ]]; then
      echo "Error: Uncommitted changes detected in docs/wiki:" >&2
      echo "$uncommitted" >&2
      exit 1
    fi
    validate_docs
    ;;
  check-invariants)
    validate_docs
    ;;
  *)
    usage
    ;;
esac
