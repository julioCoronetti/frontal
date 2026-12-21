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
import time

root_dir = sys.argv[1]
sys.path.insert(0, os.path.join(root_dir, ".agents", "hooks"))
import _state

data = json.loads(sys.argv[2] or "{}")
conv_id = data.get("conversationId") or "unknown"
fully_idle = bool(data.get("fullyIdle", True))

state_dir = _state.get_state_dir(root_dir, create=False)

if os.path.isdir(state_dir):
    _state.reset_rs_reads(state_dir, conv_id)
    now = time.time()
    for entry in os.listdir(state_dir):
        if entry.startswith("spawning."):
            p = os.path.join(state_dir, entry)
            ttl = _state.token_ttl(entry)
            try:
                with open(p, "r", encoding="utf-8") as f:
                    owner = f.read().strip()
                expired = (now - os.path.getmtime(p)) > ttl
                if expired or (fully_idle and owner == conv_id):
                    os.remove(p)
            except OSError:
                pass

print("{}")
PY
