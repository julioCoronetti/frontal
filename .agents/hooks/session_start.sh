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
import subprocess
import sys
import time

root_dir = sys.argv[1]
sys.path.insert(0, os.path.join(root_dir, ".agents", "hooks"))
import _state

data = json.loads(sys.argv[2] or "{}")
conv_id = data.get("conversationId") or "unknown"
state_dir = _state.get_state_dir(root_dir, create=True)

now = time.time()
is_subagent = False

subagent_tokens = []
wf_tokens = []
for entry in os.listdir(state_dir):
    p = os.path.join(state_dir, entry)
    if entry.startswith("spawning.subagent."):
        try:
            mtime = os.path.getmtime(p)
            if now - mtime <= _state.SUBAGENT_TTL:
                subagent_tokens.append((mtime, p))
            else:
                os.remove(p)
        except OSError:
            pass
    elif entry.startswith("spawning.wf."):
        try:
            mtime = os.path.getmtime(p)
            if now - mtime <= _state.WORKFLOW_TTL:
                wf_tokens.append((mtime, p))
            else:
                os.remove(p)
        except OSError:
            pass

if subagent_tokens:
    subagent_tokens.sort(key=lambda item: item[0])
    _, token_path = subagent_tokens[0]
    try:
        os.remove(token_path)
    except OSError:
        pass
    is_subagent = True
elif wf_tokens:
    is_subagent = True

role = "subagent" if is_subagent else "primary"
_state.save_state(state_dir, conv_id, role, 0)

if role == "subagent":
    print(json.dumps({}))
    sys.exit(0)

boot_script = os.path.join(root_dir, ".agents", "skills", "frontal-context", "scripts", "bootstrap.sh")
snapshot = _state.run_bash_script(boot_script, root_dir)

hooks_warn = ""
try:
    hp = subprocess.run(
        ["git", "config", "--get", "core.hooksPath"],
        cwd=root_dir,
        capture_output=True,
        text=True,
    )
    if hp.returncode != 0 or hp.stdout.strip() != ".githooks":
        hooks_warn = "Warning: versioned Git hooks are inactive (run 'git config core.hooksPath .githooks')."
except OSError:
    pass

contract = (
    "Delegate multi-file .rs exploration (>= 8 reads) to invoke_subagent(research) or "
    "audit_workflow.py; run sync_generated.sh after module/command/modal/backend/keybinding/"
    "Cargo.toml/ci.yml changes; keep docs/wiki/ in sync; run quality_gate.sh --fast or "
    "--domain <name> mid-edit and --full before commit; commit via card_lifecycle.sh."
)
parts = [contract]
if hooks_warn:
    parts.append(hooks_warn)
if snapshot:
    parts.append(snapshot)
msg = "\n\n".join(parts)

print(json.dumps({
    "injectSteps": [
        {
            "type": "user_message",
            "content": msg,
        }
    ]
}))
PY
