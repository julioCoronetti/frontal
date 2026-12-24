import hashlib
import json
import os
import re
import tempfile

SUBAGENT_TTL = 45
WORKFLOW_TTL = 180


def get_state_dir(root_dir, create=False):
    ws_hash = hashlib.md5(root_dir.encode("utf-8")).hexdigest()[:12]
    state_dir = os.path.join(tempfile.gettempdir(), f"frontal-hooks-{ws_hash}")
    if create:
        os.makedirs(state_dir, exist_ok=True)
    return state_dir


def state_file_path(state_dir, conv_id):
    safe_conv = hashlib.sha256(str(conv_id).encode("utf-8")).hexdigest()[:32]
    return os.path.join(state_dir, f"{safe_conv}.json")


def load_state(state_dir, conv_id):
    path = state_file_path(state_dir, conv_id)
    if os.path.isfile(path):
        try:
            with open(path, "r", encoding="utf-8") as f:
                data = json.load(f)
            if isinstance(data, dict):
                return {
                    "role": data.get("role", "primary"),
                    "rs_reads": int(data.get("rs_reads", 0)),
                }
        except Exception:
            pass
    return {"role": "primary", "rs_reads": 0}


def save_state(state_dir, conv_id, role, rs_reads):
    path = state_file_path(state_dir, conv_id)
    with open(path, "w", encoding="utf-8") as f:
        json.dump({"role": role, "rs_reads": int(rs_reads)}, f)


def reset_rs_reads(state_dir, conv_id):
    path = state_file_path(state_dir, conv_id)
    if os.path.isfile(path):
        try:
            with open(path, "r", encoding="utf-8") as f:
                st = json.load(f)
            st["rs_reads"] = 0
            with open(path, "w", encoding="utf-8") as f:
                json.dump(st, f)
        except Exception:
            pass


def spawn_token_path(state_dir, tool_name, tool_id):
    safe_id = re.sub(r"[^A-Za-z0-9._-]", "_", str(tool_id))
    prefix = "spawning.subagent" if tool_name == "invoke_subagent" else "spawning.wf"
    return os.path.join(state_dir, f"{prefix}.{safe_id}")


def token_ttl(entry_name):
    return SUBAGENT_TTL if entry_name.startswith("spawning.subagent.") else WORKFLOW_TTL
