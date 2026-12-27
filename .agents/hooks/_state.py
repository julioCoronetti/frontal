import hashlib
import json
import os
import re
import shutil
import subprocess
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


def convert_msys_path(raw_path):
    if os.name == "nt" and raw_path:
        m = re.match(r"^/([A-Za-z])/(.*)$", raw_path)
        if m:
            return f"{m.group(1).upper()}:/{m.group(2)}"
    return raw_path


def normalize_repo_relpath(root_dir, raw_path):
    if not raw_path:
        return ""
    converted_root = convert_msys_path(root_dir)
    converted_raw = convert_msys_path(raw_path)
    norm_root = os.path.abspath(converted_root)
    if os.path.isabs(converted_raw):
        abs_path = os.path.abspath(converted_raw)
    else:
        abs_path = os.path.abspath(os.path.join(norm_root, converted_raw))
    try:
        rel = os.path.relpath(abs_path, norm_root)
    except ValueError:
        return converted_raw.replace("\\", "/")
    return rel.replace("\\", "/")


def normalize_bin_name(token):
    cleaned = token.strip().strip("'\"")
    if not cleaned:
        return ""
    base = re.split(r"[/\\]", cleaned)[-1].lower()
    for ext in (".exe", ".cmd", ".bat", ".com"):
        if base.endswith(ext) and len(base) > len(ext):
            return base[: -len(ext)]
    return base


def run_bash_script(script_path, cwd):
    if not os.path.isfile(script_path):
        return ""
    bash_bin = shutil.which("bash") or "bash"
    try:
        proc = subprocess.run(
            [bash_bin, script_path],
            cwd=cwd,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
        )
    except OSError:
        return ""
    if proc.returncode == 0:
        return proc.stdout.strip()
    return ""


def find_hardcoded_semver(text):
    cleaned = re.sub(r"https?://\S+", "", text or "")
    trim_chars = "`()[]{}.,;:\"'*_~"
    for raw_tok in cleaned.split():
        tok = raw_tok.strip(trim_chars)
        if not tok:
            continue
        if "=" in tok:
            tok = tok.rsplit("=", 1)[-1].strip(trim_chars)
        body = tok[1:] if tok.startswith("v") else tok
        core = re.split(r"[-+]", body, maxsplit=1)[0]
        parts = core.split(".")
        if (
            len(parts) == 3
            and parts[0].isdigit()
            and parts[1].isdigit()
            and (parts[2].isdigit() or parts[2] == "x")
        ):
            return tok
    return None
