#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"
source "$ROOT_DIR/.agents/scripts/constants.sh"

python3 - "$ROOT_DIR" "$NEAR_CEILING" <<'PY'
import json
import os
import re
import sys

root = sys.argv[1]
near_ceiling_thresh = int(sys.argv[2])

def strip_rust_strings(src):
    out = []
    i = 0
    n = len(src)
    while i < n:
        ch = src[i]
        if ch == 'r' and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == '_')):
            h = i + 1
            while h < n and src[h] == '#':
                h += 1
            if h < n and src[h] == '"':
                closing = '"' + ('#' * (h - i - 1))
                end = src.find(closing, h + 1)
                if end == -1:
                    break
                i = end + len(closing)
                continue
        if ch == '"':
            i += 1
            while i < n:
                if src[i] == '\\':
                    i += 2
                    continue
                if src[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        out.append(ch)
        i += 1
    return "".join(out)

rs_files = []
for base in ("src", "tests"):
    for dirpath, _, filenames in os.walk(os.path.join(root, base)):
        for fn in sorted(filenames):
            if fn.endswith(".rs"):
                full = os.path.join(dirpath, fn)
                rel = os.path.relpath(full, root).replace("\\", "/")
                with open(full, "r", encoding="utf-8") as f:
                    lines = sum(1 for _ in f)
                rs_files.append((rel, lines))

max_file, max_lines = max(rs_files, key=lambda x: x[1])
near_ceiling = [x for x in rs_files if x[1] >= near_ceiling_thresh]

with open(os.path.join(root, ".agents", "feature_map.json"), "r", encoding="utf-8") as f:
    fmap = json.load(f)

with open(os.path.join(root, "Cargo.toml"), "r", encoding="utf-8") as f:
    manifest = f.read()

in_deps = False
dep_count = 0
for raw in manifest.splitlines():
    line = raw.strip()
    if line.startswith("[") and line.endswith("]"):
        in_deps = line == "[dependencies]"
        continue
    if in_deps and line and not line.startswith("#") and "=" in line:
        dep_count += 1

def strip_cfg_test_items(src):
    lines = src.splitlines()
    out = []
    i = 0
    while i < len(lines):
        if lines[i].strip() == "#[cfg(test)]":
            i += 1
            while i < len(lines) and lines[i].strip().startswith("#["):
                i += 1
            depth = 0
            saw_brace = False
            while i < len(lines):
                line = lines[i]
                for ch in line:
                    if ch == "{":
                        depth += 1
                        saw_brace = True
                    elif ch == "}":
                        depth -= 1
                i += 1
                if (saw_brace and depth <= 0) or (not saw_brace and line.rstrip().endswith(";")):
                    break
            continue
        out.append(lines[i])
        i += 1
    return "\n".join(out)

allow_re = re.compile(r"#!?\s*\[[^\]]*\b(?:allow|expect)\s*\(")
unsafe_re = re.compile(r"\bunsafe\b")
allow_total = 0
unsafe_prod_total = 0
for rel, _ in rs_files:
    with open(os.path.join(root, rel), "r", encoding="utf-8") as f:
        raw_src = f.read()
    allow_total += len(allow_re.findall(strip_rust_strings(raw_src)))
    if rel.startswith("src/") and not rel.endswith("_tests.rs"):
        prod_src = strip_cfg_test_items(raw_src)
        unsafe_prod_total += len(unsafe_re.findall(strip_rust_strings(prod_src)))

print("=== STRUCTURAL HEALTH METRICS ===")
print(f"Rust files: {len(rs_files)} | Max lines: {max_lines} ({max_file}) | Near-ceiling (>={near_ceiling_thresh}): {len(near_ceiling)}")
print(f"Cargo dependencies: {dep_count} | Lint suppressions (#[allow]/#[expect]): {allow_total} | Production unsafe tokens: {unsafe_prod_total}")
print(
    "Feature Map: "
    f"{len(fmap.get('commands', []))} commands, "
    f"{len(fmap.get('keybindings', []))} keybindings, "
    f"{len(fmap.get('modals', []))} modals, "
    f"{len(fmap.get('backends', []))} backends, "
    f"{len(fmap.get('test_domains', []))} test domains"
)
PY
