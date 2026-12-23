#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
PAYLOAD="$(cat)"

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

"$PYTHON_BIN" -B - "$ROOT_DIR" "$PAYLOAD" <<'PY'
import json
import os
import sys

root_dir = sys.argv[1]
sys.path.insert(0, os.path.join(root_dir, ".agents", "hooks"))
import _state

data = json.loads(sys.argv[2] or "{}")
conv_id = data.get("conversationId") or "unknown"
tool_call = data.get("toolCall") or {}
tool_name = tool_call.get("name") or ""
tool_id = tool_call.get("id") or "step"
args = tool_call.get("args") or {}
err = data.get("error") or ""

state_dir = _state.get_state_dir(root_dir, create=False)

if tool_name in ("invoke_subagent", "run_workflow") and err:
    lock_path = _state.spawn_token_path(state_dir, tool_name, tool_id)
    if os.path.isfile(lock_path):
        try:
            os.remove(lock_path)
        except OSError:
            pass

if tool_name == "run_command" and not err:
    cmd = str(args.get("CommandLine") or "")
    if "card_lifecycle.sh" in cmd and "commit" in cmd:
        _state.reset_rs_reads(state_dir, conv_id)

print("{}")
PY
