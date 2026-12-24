#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"

WIKI_SOURCE_DIR="$ROOT_DIR/docs/wiki"

usage() {
  echo "Usage: $0 {status|check|check-invariants}" >&2
  exit 1
}

validate_docs() {
  local current_version
  current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)

  local doc
  for doc in "$WIKI_SOURCE_DIR/Home.md" "$WIKI_SOURCE_DIR/Frontal-Architecture.md"; do
    if [[ ! -f "$doc" ]]; then
      echo "Error: Expected wiki page missing: $doc" >&2
      exit 1
    fi
    if grep -qE '`v?[0-9]+\.[0-9]+\.[0-9x]+`' "$doc"; then
      echo "Error: Hardcoded SemVer token found in $doc (Cargo.toml is the single source of truth)." >&2
      exit 1
    fi
  done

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
