#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"
source "$ROOT_DIR/.agents/scripts/constants.sh"

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

DEFAULT_COMMIT_MSG_FILE="$(git rev-parse --git-path FRONTAL_COMMIT_EDITMSG)"

usage() {
  echo "Usage: $0 {check|audit-status|bump-patch|bump-minor|tag <version>|close-board <item_id>|validate-commit <file|--head>|commit [--file <path> | --header ... --why ... --what ... --invariants ... --refs ... --status ... --advisor ...]}" >&2
  exit 1
}

report_audit_cadence() {
  local tag_count
  tag_count=$(git for-each-ref --format='%(refname:short)' 'refs/tags/v*' | wc -l)
  if [[ "$tag_count" -gt 0 ]] && [[ $((tag_count % 10)) -eq 0 ]]; then
    local latest_tag
    latest_tag=$(git for-each-ref --sort=-v:refname --format='%(refname:short)' 'refs/tags/v*' | head -n 1)
    echo "10-bump audit cadence: $tag_count release tags (MILESTONE DUE — run chore(audit): structural health audit ${latest_tag:-vX.Y.Z})"
  else
    local remaining=$((10 - (tag_count % 10)))
    echo "10-bump audit cadence: $tag_count release tags ($remaining release(s) until next mandatory audit)"
  fi
}

apply_version_bump() {
  local current_version="$1"
  local new_version="$2"

  if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
    echo "Error: Root repository has uncommitted tracked changes; commit or stash before bumping version." >&2
    exit 1
  fi
  "$ROOT_DIR/.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh" check

  rollback_version_bump() {
    git checkout -- Cargo.toml Cargo.lock 2>/dev/null || true
  }
  trap rollback_version_bump EXIT

  "$PYTHON_BIN" - "$current_version" "$new_version" <<'PY'
import re
import sys

cur, new = sys.argv[1], sys.argv[2]
with open("Cargo.toml", "r", encoding="utf-8") as f:
    text = f.read().replace("\r\n", "\n")
updated, count = re.subn(
    rf'^version = "{re.escape(cur)}"$',
    f'version = "{new}"',
    text,
    count=1,
    flags=re.M,
)
if count != 1:
    raise RuntimeError(f"Expected version = \"{cur}\" in Cargo.toml")
with open("Cargo.toml", "w", encoding="utf-8", newline="\n") as f:
    f.write(updated)
PY
  cargo check --quiet

  trap - EXIT
  echo "Bumped version from $current_version to $new_version in Cargo.toml and Cargo.lock (single source of truth)."
}

validate_commit_msg() {
  local target="$1"
  local stage_mode="${2:-none}"
  local commit_msg

  if [[ "$target" == "--head" ]]; then
    commit_msg=$(git log -1 --pretty=format:"%B" | tr -d '\r')
    stage_mode="none"
  else
    if [[ ! -f "$target" ]]; then
      echo "Error: Commit message file '$target' not found." >&2
      exit 1
    fi
    commit_msg=$(tr -d '\r' < "$target")
  fi

  if [[ "$stage_mode" == "strict" ]]; then
    local staged_count
    staged_count=$(git diff --cached --name-only | wc -l)
    if [[ "$staged_count" -eq 0 ]]; then
      echo "Error: No staged files to commit. Stage files for this atomic slice first." >&2
      exit 1
    fi
    if [[ "${ATOMIC_OVERRIDE:-0}" != "1" ]] && [[ "$staged_count" -gt "$ATOMIC_FILE_LIMIT" ]]; then
      echo "Error: Atomic commit threshold exceeded ($staged_count staged files, max $ATOMIC_FILE_LIMIT allowed; set ATOMIC_OVERRIDE=1)." >&2
      exit 1
    fi
  fi

  local first_line
  first_line=$(printf '%s\n' "$commit_msg" | head -n 1)
  if ! [[ "$first_line" =~ $COMMIT_HEADER_REGEX ]]; then
    echo "Error: Invalid commit header format." >&2
    echo "Header: '$first_line'" >&2
    echo "Expected: <type>(<scope>): <summary in english, max 72 chars>" >&2
    exit 1
  fi

  local section
  for section in "^- Why:" "^- What:" "^- Invariants:"; do
    if ! printf '%s\n' "$commit_msg" | grep -q "$section"; then
      echo "Error: Commit message missing mandatory '$section' section." >&2
      exit 1
    fi
  done

  if ! printf '%s\n' "$commit_msg" | grep -qE "^Refs: #[0-9a-zA-Z_-]+"; then
    echo "Error: Commit message missing mandatory 'Refs: #<id>' trailer." >&2
    exit 1
  fi

  if ! printf '%s\n' "$commit_msg" | grep -qE "^Card-Status: (In Progress|In Review|Done)"; then
    echo "Error: Commit message missing mandatory 'Card-Status: <In Progress|In Review|Done>'." >&2
    exit 1
  fi

  if ! printf '%s\n' "$commit_msg" | grep -qE "^Reviewed-By: Argon-Advisor <mode:(none|review|design|troubleshoot|deep-dive|refine)>"; then
    echo "Error: Commit message missing mandatory 'Reviewed-By: Argon-Advisor <mode:...>' trailer." >&2
    exit 1
  fi

  if printf '%s\n' "$commit_msg" | grep -q "^Card-Status: In Review"; then
    if printf '%s\n' "$commit_msg" | grep -q "Reviewed-By: Argon-Advisor <mode:none>"; then
      echo "Error: Cannot mark Card-Status as 'In Review' with 'mode:none'." >&2
      exit 1
    fi
  fi

  if printf '%s\n' "$commit_msg" | grep -qE "^Card-Status: (In Review|Done)"; then
    "$ROOT_DIR/.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh" check-invariants >/dev/null
  fi
}

cmd="${1:-}"

case "$cmd" in
  check)
    current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)
    echo "Active Cargo.toml version: $current_version"
    report_audit_cadence
    git status -s
    ;;
  audit-status)
    report_audit_cadence
    ;;
  bump-patch)
    current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)
    IFS='.' read -r major minor patch <<< "$current_version"
    new_version="${major}.${minor}.$((patch + 1))"
    apply_version_bump "$current_version" "$new_version"
    ;;
  bump-minor)
    current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)
    IFS='.' read -r major minor patch <<< "$current_version"
    next_minor=$((minor + 1))
    new_version="${major}.${next_minor}.0"
    apply_version_bump "$current_version" "$new_version"
    ;;
  tag)
    version="${2:-}"
    if [[ -z "$version" ]]; then
      echo "Error: Version argument required for tag (e.g. X.Y.Z)." >&2
      exit 1
    fi
    version="${version#v}"
    current_version=$(grep '^version = ' Cargo.toml | cut -d '"' -f 2)
    if [[ "$version" != "$current_version" ]]; then
      echo "Error: Tag version $version does not match Cargo.toml version $current_version." >&2
      exit 1
    fi
    if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
      echo "Error: Cannot tag release with uncommitted tracked changes in git working tree." >&2
      exit 1
    fi
    git tag -a "v$version" -m "Release v$version"
    echo "Created annotated git tag v$version"
    report_audit_cadence
    ;;
  close-board)
    item_id="${2:-}"
    if [[ -z "$item_id" ]]; then
      echo "Error: item_id required for close-board." >&2
      exit 1
    fi
    gh project item-edit --id "$item_id" --project-id "$PROJECT_ID" --field-id "$STATUS_FIELD_ID" --single-select-option-id "$DONE_OPTION_ID"
    echo "Updated card $item_id to Done on Project Board #${BOARD_NUMBER}"
    ;;
  validate-commit)
    target="${2:-}"
    if [[ -z "$target" ]]; then
      echo "Error: target file or --head required." >&2
      exit 1
    fi
    validate_commit_msg "$target" "none"
    echo "Commit message validation passed."
    ;;
  commit)
    shift
    msg_file="$DEFAULT_COMMIT_MSG_FILE"
    custom_file=""
    header=""
    why=""
    what=""
    invariants=""
    refs=""
    status=""
    advisor=""

    while [[ $# -gt 0 ]]; do
      case "$1" in
        --file|--header|--why|--what|--invariants|--refs|--status|--advisor)
          if [[ $# -lt 2 ]]; then
            echo "Error: Option '$1' requires a value." >&2
            exit 1
          fi
          case "$1" in
            --file) custom_file="$2" ;;
            --header) header="$2" ;;
            --why) why="$2" ;;
            --what) what="$2" ;;
            --invariants) invariants="$2" ;;
            --refs) refs="$2" ;;
            --status) status="$2" ;;
            --advisor) advisor="$2" ;;
          esac
          shift 2
          ;;
        *)
          echo "Error: Unknown option '$1' for commit." >&2
          exit 1
          ;;
      esac
    done

    has_structured=0
    if [[ -n "$header" || -n "$why" || -n "$what" || -n "$invariants" || -n "$refs" || -n "$status" || -n "$advisor" ]]; then
      has_structured=1
    fi

    if [[ -n "$custom_file" ]] && [[ "$has_structured" -eq 1 ]]; then
      echo "Error: Cannot combine --file with structured commit flags." >&2
      exit 1
    fi

    if [[ "$has_structured" -eq 1 ]]; then
      if [[ -z "$header" || -z "$why" || -z "$what" || -z "$invariants" || -z "$refs" || -z "$status" || -z "$advisor" ]]; then
        echo "Error: All structured flags (--header, --why, --what, --invariants, --refs, --status, --advisor) are required." >&2
        exit 1
      fi
      if [[ "$refs" != Refs:* ]]; then
        refs="Refs: $refs"
      fi
      trap 'rm -f "$DEFAULT_COMMIT_MSG_FILE"' EXIT
      printf '%s\n\n- Why: %s\n- What: %s\n- Invariants: %s\n\n%s\nCard-Status: %s\nReviewed-By: Argon-Advisor <mode:%s>\n' \
        "$header" "$why" "$what" "$invariants" "$refs" "$status" "$advisor" > "$DEFAULT_COMMIT_MSG_FILE"
      msg_file="$DEFAULT_COMMIT_MSG_FILE"
    elif [[ -n "$custom_file" ]]; then
      msg_file="$custom_file"
    fi

    validate_commit_msg "$msg_file" "strict"
    git commit -F "$msg_file"
    if [[ "$has_structured" -eq 1 ]]; then
      trap - EXIT
      rm -f "$DEFAULT_COMMIT_MSG_FILE"
    elif [[ "$msg_file" == "$DEFAULT_COMMIT_MSG_FILE" ]]; then
      rm -f "$DEFAULT_COMMIT_MSG_FILE"
    fi
    ;;
  *)
    usage
    ;;
esac
