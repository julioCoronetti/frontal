#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
COMMON_ROOT="$(cd "$(git rev-parse --git-common-dir)/.." && pwd)"
cd "$ROOT_DIR"

WIKI_DIR="$COMMON_ROOT/.wiki"

usage() {
  echo "Usage: $0 {status|check|check-invariants|commit <summary>}" >&2
  exit 1
}

validate_docs() {
  local current_version
  current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)

  local doc
  for doc in "$WIKI_DIR/Home.md" "$WIKI_DIR/Frontal-Architecture.md"; do
    if [[ ! -f "$doc" ]]; then
      echo "Error: Expected wiki page missing: $doc" >&2
      exit 1
    fi
    if grep -qE '`v?[0-9]+\.[0-9]+\.[0-9x]+`' "$doc"; then
      echo "Error: Hardcoded SemVer token found in $doc (Cargo.toml is the single source of truth)." >&2
      exit 1
    fi
  done

  echo "Wiki invariant checks passed (Cargo.toml version: $current_version; zero hardcoded versions in wiki)."
}

cmd="${1:-}"

if [[ ! -d "$WIKI_DIR/.git" ]]; then
  echo "Error: .wiki repository mirror not found at $WIKI_DIR." >&2
  exit 1
fi

case "$cmd" in
  status)
    git -C "$WIKI_DIR" status -s
    ;;
  check)
    uncommitted=$(git -C "$WIKI_DIR" status --porcelain)
    if [[ -n "$uncommitted" ]]; then
      echo "Error: Uncommitted changes detected in .wiki mirror:" >&2
      echo "$uncommitted" >&2
      exit 1
    fi
    validate_docs
    ;;
  check-invariants)
    validate_docs
    ;;
  commit)
    if [[ "$ROOT_DIR" != "$COMMON_ROOT" ]] && [[ "${WIKI_WORKTREE_ALLOW:-0}" != "1" ]]; then
      echo "Error: Committing .wiki from a linked worktree is blocked to prevent mirror races. Commit .wiki from $COMMON_ROOT on develop (or set WIKI_WORKTREE_ALLOW=1)." >&2
      exit 1
    fi
    summary="${2:-}"
    if [[ -z "$summary" ]]; then
      echo "Error: Commit summary required (e.g. 'update architecture docs for card #<id>')." >&2
      exit 1
    fi
    if [[ -z "$(git -C "$WIKI_DIR" status --porcelain)" ]]; then
      echo "No changes to commit in .wiki mirror."
      exit 0
    fi
    validate_docs
    git -C "$WIKI_DIR" add -A
    git -C "$WIKI_DIR" commit -m "docs(wiki): $summary"
    echo "Committed changes in .wiki mirror."
    ;;
  *)
    usage
    ;;
esac
