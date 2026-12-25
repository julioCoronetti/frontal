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
import re
import subprocess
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

state_dir = _state.get_state_dir(root_dir, create=True)
state = _state.load_state(state_dir, conv_id)
role = state["role"]
rs_reads = state["rs_reads"]

GENERATED_FILES = {
    ".agents/feature_map.json",
    ".agents/docs/structure.md",
}

VERSION_BANNED_DOCS = {
    "agents.md",
    "architecture.md",
    "readme.md",
}


def save_state():
    _state.save_state(state_dir, conv_id, role, rs_reads)


def deny(reason):
    print(json.dumps({"decision": "deny", "reason": reason}))
    sys.exit(0)


def allow(overwrite=None):
    out = {"decision": "allow"}
    if overwrite:
        out["overwrite"] = overwrite
    print(json.dumps(out))
    sys.exit(0)


def split_shell_segments(cmd):
    segments = []
    cur = []
    buf = []
    in_single = False
    in_double = False
    i = 0
    n = len(cmd)

    def flush_word():
        if buf:
            cur.append("".join(buf))
            buf.clear()

    def flush_seg():
        flush_word()
        if cur:
            segments.append(list(cur))
            cur.clear()

    while i < n:
        ch = cmd[i]
        if ch == "\\" and not in_single and i + 1 < n:
            nxt = cmd[i + 1]
            if (in_double and nxt == '"') or (
                not in_double and nxt in (" ", "\t", "'", '"', ";", "|", "&")
            ):
                buf.append(nxt)
                i += 2
                continue
        if ch == "'" and not in_double:
            in_single = not in_single
            i += 1
            continue
        if ch == '"' and not in_single:
            in_double = not in_double
            i += 1
            continue
        if not in_single and not in_double:
            if ch in (";", "\n", "|", "&", "(", ")"):
                flush_seg()
                if ch in ("&", "|", ";") and i + 1 < n and cmd[i + 1] == ch:
                    i += 2
                else:
                    i += 1
                continue
            if ch.isspace():
                flush_word()
                i += 1
                continue
        buf.append(ch)
        i += 1
    flush_seg()
    return segments


def unwrap_command(seg):
    idx = 0
    wrappers = {"env", "command", "builtin", "exec", "nohup", "time"}
    while idx < len(seg):
        tok = seg[idx]
        if re.match(r"^[A-Za-z_][A-Za-z0-9_]*=.*", tok):
            idx += 1
            continue
        base = _state.normalize_bin_name(tok)
        if base in wrappers:
            idx += 1
            while idx < len(seg) and seg[idx].startswith("-"):
                idx += 1
            continue
        if base == "timeout":
            idx += 1
            while idx < len(seg) and seg[idx].startswith("-"):
                if seg[idx] in ("-k", "--kill-after", "-s", "--signal") and idx + 1 < len(seg):
                    idx += 2
                else:
                    idx += 1
            if idx < len(seg):
                idx += 1
            continue
        return base, seg[idx:]
    return "", []


def extract_git_subcommand(git_args):
    value_flags = {
        "-C",
        "-c",
        "--git-dir",
        "--work-tree",
        "--namespace",
        "--super-prefix",
        "--exec-path",
        "--config-env",
    }
    i = 0
    while i < len(git_args):
        tok = git_args[i]
        if tok == "--":
            return git_args[i + 1] if i + 1 < len(git_args) else ""
        if tok in value_flags:
            i += 2
            continue
        if tok.startswith("-"):
            i += 1
            continue
        return tok
    return ""


def scan_rust_violations(text, forbid_allow_expect=False):
    if not text:
        return None
    n = len(text)
    i = 0
    prev = " "
    while i < n:
        ch = text[i]
        if ch == "'" and i + 2 < n and text[i + 1] != "\\" and text[i + 2] == "'":
            i += 3
            prev = "'"
            continue
        if ch == "'" and i + 3 < n and text[i + 1] == "\\" and text[i + 3] == "'":
            i += 4
            prev = "'"
            continue
        is_ident = prev.isalnum() or prev == "_"
        if not is_ident and (ch == "r" or (ch in ("b", "c") and i + 1 < n and text[i + 1] == "r")):
            r_idx = i if ch == "r" else i + 1
            h = r_idx + 1
            while h < n and text[h] == "#":
                h += 1
            if h < n and text[h] == '"':
                hashes = h - (r_idx + 1)
                closing = '"' + ("#" * hashes)
                end = text.find(closing, h + 1)
                if end == -1:
                    return None
                i = end + len(closing)
                prev = "#" if hashes > 0 else '"'
                continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            prev = '"'
            continue
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            return "line comment '//'"
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            return "block comment '/* ... */'"
        if ch == "#":
            j = i + 1
            while j < n and text[j].isspace():
                j += 1
            if j < n and text[j] == "!":
                j += 1
                while j < n and text[j].isspace():
                    j += 1
            if j < n and text[j] == "[":
                depth = 1
                k = j + 1
                while k < n and depth > 0:
                    if text[k] == "[":
                        depth += 1
                    elif text[k] == "]":
                        depth -= 1
                    k += 1
                attr_body = "".join(text[j + 1 : max(j + 1, k - 1)].split())
                if attr_body.startswith("doc") or re.search(r"\bdoc\s*[=(]", attr_body):
                    return "doc attribute"
                if "rustfmt::skip" in attr_body:
                    return "rustfmt::skip attribute"
                if forbid_allow_expect and re.search(r"\b(?:allow|expect)\(", attr_body):
                    return "#[allow]/#[expect] attribute"
        if ch == "i" and not is_ident:
            seg = "".join(text[i : i + 24].split())
            if re.match(r"include(?:_str|_bytes)?![(\[{]", seg):
                return "include*! macro"
        prev = ch
        i += 1
    return None


def collect_write_payloads(t_name, t_args):
    if t_name == "write_file":
        return [str(t_args.get("Content") or "")]
    payloads = []
    if t_args.get("Replacement") is not None:
        payloads.append(str(t_args.get("Replacement") or ""))
    edits = t_args.get("Edits")
    if isinstance(edits, list):
        for item in edits:
            if isinstance(item, dict) and item.get("Replacement") is not None:
                payloads.append(str(item.get("Replacement") or ""))
    return payloads


if tool_name in ("invoke_subagent", "run_workflow"):
    if tool_name == "invoke_subagent" and args.get("TypeName") == "self":
        ws = args.get("Workspace") or "inherit"
        if ws not in ("branch", "share"):
            deny(
                "Subagent 'self' requires isolated Workspace ('branch' or 'share'); "
                "use TypeName='research' for read-only investigation."
            )
    if role == "primary":
        rs_reads = 0
        save_state()
    with open(_state.spawn_token_path(state_dir, tool_name, tool_id), "w", encoding="utf-8") as f:
        f.write(conv_id)
    allow()

if tool_name == "manage_task":
    action = str(args.get("Action") or "").lower()
    if action in ("status", "list"):
        deny("Polling via manage_task is prohibited. End the turn to wait for reactive completion notifications.")
    allow()

if tool_name == "read_file":
    path = str(args.get("Path") or "")
    if role == "primary" and path.lower().endswith(".rs"):
        if rs_reads >= 8:
            deny(
                f"Context guard: primary agent already read {rs_reads} .rs files sequentially without editing or delegating. "
                "Delegate multi-file exploration to invoke_subagent(TypeName='research') or run_workflow(audit_workflow.py)."
            )
        rs_reads += 1
        save_state()
    allow()

if tool_name in ("edit_file", "write_file"):
    path = str(args.get("Path") or "")
    rel = _state.normalize_repo_relpath(root_dir, path)
    rel_lower = rel.lower()
    if role == "primary":
        rs_reads = 0
        save_state()
    if rel_lower in GENERATED_FILES:
        deny(f"Auto-generated file '{rel}' cannot be edited directly. Run '.agents/scripts/sync_generated.sh' instead.")
    payloads = collect_write_payloads(tool_name, args)
    if rel_lower.endswith(".rs"):
        forbid_allow = (rel_lower.startswith("src/") or rel_lower.startswith("tests/")) and rel_lower != "tests/suite.rs"
        for text in payloads:
            violation = scan_rust_violations(text, forbid_allow_expect=forbid_allow)
            if violation:
                deny(f"AGENTS.md invariant violation: {violation} is forbidden in Rust source files ({os.path.basename(path)}).")
    if rel_lower in VERSION_BANNED_DOCS or (
        (rel_lower.startswith("docs/wiki/") or rel_lower.startswith(".agents/docs/"))
        and rel_lower.endswith(".md")
    ):
        for text in payloads:
            found = _state.find_hardcoded_semver(text)
            if found:
                deny(f"Single-source version violation: hardcoded SemVer '{found}' is forbidden in {rel} (Cargo.toml is the sole version source).")
    allow()

if tool_name == "run_command":
    cmd = str(args.get("CommandLine") or "")
    segments = split_shell_segments(cmd)
    invokes_quality_gate_directly = False

    for seg in segments:
        base, cmd_tokens = unwrap_command(seg)
        if not base:
            continue
        if base == "rg":
            deny("ripgrep ('rg') is not installed in this environment. Use 'grep -rn', 'git grep', or PowerShell 'Select-String' instead.")
        if base == "git":
            sub = extract_git_subcommand(cmd_tokens[1:])
            if sub in ("commit", "tag"):
                deny("Direct 'git commit' or 'git tag' by the agent is blocked. Use card_lifecycle.sh commit/tag.")
        if base == "advisor.sh":
            f_count = sum(1 for t in cmd_tokens[1:] if t in ("-f", "--file") or t.startswith("--file="))
            if f_count > 4:
                deny(f"Too many -f attachments ({f_count}) for advisor.sh; attach at most 4 files to prevent 115s print timeouts.")
        if base == "quality_gate.sh":
            gate_args = cmd_tokens[1:]
            if not any(a in ("-h", "--help", "--fast", "--full", "--domain") or a.startswith("--domain=") for a in gate_args):
                invokes_quality_gate_directly = True

    overwrite = {}
    if not args.get("IsDaemon") and int(args.get("WaitMsBeforeAsync") or 0) < 10000:
        overwrite["WaitMsBeforeAsync"] = 10000

    if invokes_quality_gate_directly and "card_lifecycle.sh" not in cmd:
        st = subprocess.run(["git", "status", "--porcelain", "--untracked-files=no"], cwd=root_dir, capture_output=True, text=True)
        lines = [l for l in st.stdout.splitlines() if len(l) >= 2]
        staged = sum(1 for l in lines if l[0] != " ")
        unstaged = sum(1 for l in lines if l[1] != " ")
        if staged == 0 and unstaged > 0:
            new_cmd = re.sub(r"(quality_gate\.sh)\b", r"\1 --fast", cmd, count=1)
            if new_cmd != cmd:
                overwrite["CommandLine"] = new_cmd

    allow(overwrite if overwrite else None)

allow()
PY
