#!/usr/bin/env bash
set -euo pipefail

COMMON_ROOT="$(cd "$(git rev-parse --git-common-dir)/.." && pwd)"
WT_BASE="$(dirname "$COMMON_ROOT")/$(basename "$COMMON_ROOT")-wt"

usage() {
  echo "Usage: $0 {create <branch> [base] | list | clean <branch> [--force]}" >&2
  exit 1
}

normalize_path() {
  local raw="$1"
  if [[ -d "$raw" ]]; then
    (cd "$raw" && pwd)
  elif command -v cygpath >/dev/null 2>&1; then
    cygpath -u "$raw"
  else
    printf '%s' "$raw"
  fi
}

sanitize_branch() {
  printf '%s' "$1" | tr '/ ' '--' | tr -cd 'a-zA-Z0-9._-'
}

find_worktree_for_branch() {
  local target_ref="refs/heads/$1"
  git -C "$COMMON_ROOT" worktree list --porcelain | awk -v ref="$target_ref" '
    /^worktree / { path = substr($0, 10) }
    /^branch / {
      if (substr($0, 8) == ref) {
        print path
        exit
      }
    }
  '
}

cmd="${1:-}"

case "$cmd" in
  create)
    branch="${2:-}"
    base="${3:-}"
    if [[ -z "$branch" ]]; then
      usage
    fi
    safe_name="$(sanitize_branch "$branch")"
    if [[ -z "$safe_name" ]]; then
      echo "Error: Invalid branch name '$branch'." >&2
      exit 1
    fi
    wt_path="$WT_BASE/$safe_name"
    if [[ -e "$wt_path" ]]; then
      echo "Error: Worktree path already exists: $wt_path" >&2
      exit 1
    fi
    mkdir -p "$WT_BASE"
    if git -C "$COMMON_ROOT" show-ref --verify --quiet "refs/heads/$branch"; then
      if [[ -n "$base" ]]; then
        echo "Error: Branch '$branch' already exists locally; omit [base] ('$base') when checking out an existing branch." >&2
        exit 1
      fi
      git -C "$COMMON_ROOT" worktree add "$wt_path" "$branch"
    else
      if [[ -z "$base" ]]; then
        base="$(git -C "$COMMON_ROOT" rev-parse --abbrev-ref HEAD)"
      fi
      git -C "$COMMON_ROOT" worktree add -b "$branch" "$wt_path" "$base"
    fi
    echo "Created external worktree: $wt_path (branch: $branch)"
    echo "Cargo target/ is isolated per worktree; run quality_gate.sh --full inside $wt_path."
    ;;
  list)
    git -C "$COMMON_ROOT" worktree list
    ;;
  clean)
    branch="${2:-}"
    force_flag="${3:-}"
    if [[ -z "$branch" ]]; then
      usage
    fi
    if [[ "$branch" == "main" || "$branch" == "develop" ]]; then
      echo "Error: Refusing to remove protected branch worktree '$branch'." >&2
      exit 1
    fi
    if [[ -n "$force_flag" ]] && [[ "$force_flag" != "--force" ]]; then
      echo "Error: Unknown option '$force_flag'." >&2
      exit 1
    fi
    wt_path="$(find_worktree_for_branch "$branch")"
    if [[ -z "$wt_path" ]]; then
      echo "Error: No worktree registered for branch '$branch'." >&2
      exit 1
    fi
    norm_wt="$(normalize_path "$wt_path")"
    norm_common="$(normalize_path "$COMMON_ROOT")"
    if [[ "${norm_wt,,}" == "${norm_common,,}" ]]; then
      echo "Error: Refusing to remove main repository root '$COMMON_ROOT'." >&2
      exit 1
    fi
    if [[ ! -d "$wt_path" ]]; then
      git -C "$COMMON_ROOT" worktree prune
      echo "Pruned missing worktree metadata: $wt_path"
      exit 0
    fi
    if [[ "$force_flag" == "--force" ]]; then
      git -C "$COMMON_ROOT" worktree remove --force "$wt_path"
    else
      git -C "$COMMON_ROOT" worktree remove "$wt_path"
    fi
    git -C "$COMMON_ROOT" worktree prune
    echo "Removed worktree: $wt_path"
    ;;
  *)
    usage
    ;;
esac
