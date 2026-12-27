#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"
source "$ROOT_DIR/.agents/scripts/constants.sh"

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

"$PYTHON_BIN" - "$ROOT_DIR" "$NEAR_CEILING" <<'PY'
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
    prev = " "
    while i < n:
        ch = src[i]
        if ch == "'" and i + 2 < n and src[i + 1] != "\\" and src[i + 2] == "'":
            i += 3
            prev = "'"
            continue
        if ch == "'" and i + 3 < n and src[i + 1] == "\\" and src[i + 3] == "'":
            i += 4
            prev = "'"
            continue
        if ch == "'" and i + 1 < n and src[i + 1] == "\\":
            end = i + 2
            while end < n and end - i <= 10 and src[end] != "\n" and src[end] != "'":
                end += 1
            if end < n and src[end] == "'":
                i = end + 1
                prev = "'"
                continue
        is_ident = prev.isalnum() or prev == "_"
        if not is_ident and (ch == "r" or (ch in ("b", "c") and i + 1 < n and src[i + 1] == "r")):
            r_idx = i if ch == "r" else i + 1
            h = r_idx + 1
            while h < n and src[h] == "#":
                h += 1
            if h < n and src[h] == '"':
                closing = '"' + ("#" * (h - r_idx - 1))
                end = src.find(closing, h + 1)
                if end == -1:
                    break
                i = end + len(closing)
                prev = "#" if h > r_idx + 1 else '"'
                continue
        if ch == '"':
            i += 1
            while i < n:
                if src[i] == "\\":
                    i += 2
                    continue
                if src[i] == '"':
                    i += 1
                    break
                i += 1
            prev = '"'
            continue
        out.append(ch)
        prev = ch
        i += 1
    return "".join(out)

rs_files = []
for base in ("src", "tests"):
    for dirpath, dirnames, filenames in os.walk(os.path.join(root, base)):
        dirnames[:] = [d for d in dirnames if d not in ("target", ".git", ".wiki")]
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
        in_deps = line in ("[dependencies]", "[target.'cfg(unix)'.dependencies]")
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
                for ch in strip_rust_strings(line):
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

layer_edge_counts = {}
fan_in = {}
fan_out = {}
for layer in ("core", "infra", "ui"):
    prefix = f"src/{layer}/"
    layer_files = [
        rel for rel, _ in rs_files
        if rel.startswith(prefix) and not rel.endswith("_tests.rs")
    ]
    submods = set()
    for rel in layer_files:
        rest = rel[len(prefix):]
        sub = rest.split("/", 1)[0]
        if sub.endswith(".rs"):
            sub = sub[:-3]
        if sub != "mod":
            submods.add(sub)
    edges = set()
    single_re = re.compile(rf"\bcrate\s*::\s*{layer}\s*::\s*([A-Za-z_][A-Za-z0-9_]*)")
    group_re = re.compile(rf"\bcrate\s*::\s*{layer}\s*::\s*\{{([^}}]+)\}}")
    for rel in layer_files:
        rest = rel[len(prefix):]
        src_sub = rest.split("/", 1)[0]
        if src_sub.endswith(".rs"):
            src_sub = src_sub[:-3]
        if src_sub == "mod":
            continue
        with open(os.path.join(root, rel), "r", encoding="utf-8") as f:
            prod = strip_rust_strings(strip_cfg_test_items(f.read()))
        targets = set()
        for m in single_re.finditer(prod):
            t = m.group(1)
            if t in submods and t != src_sub:
                targets.add(t)
        for m in group_re.finditer(prod):
            for part in m.group(1).split(","):
                t = part.strip().split("::", 1)[0].split(" as ", 1)[0].strip()
                if t in submods and t != src_sub:
                    targets.add(t)
        for t in targets:
            edges.add((src_sub, t))
    layer_edge_counts[layer] = len(edges)
    for src_sub, dst_sub in edges:
        fan_out[f"{layer}/{src_sub}"] = fan_out.get(f"{layer}/{src_sub}", 0) + 1
        fan_in[f"{layer}/{dst_sub}"] = fan_in.get(f"{layer}/{dst_sub}", 0) + 1

top_in = ", ".join(f"{k}({v})" for k, v in sorted(fan_in.items(), key=lambda x: (-x[1], x[0]))[:3]) or "none"
top_out = ", ".join(f"{k}({v})" for k, v in sorted(fan_out.items(), key=lambda x: (-x[1], x[0]))[:3]) or "none"

print("=== STRUCTURAL HEALTH METRICS ===")
print(f"Rust files: {len(rs_files)} | Max lines: {max_lines} ({max_file}) | Near-ceiling (>={near_ceiling_thresh}): {len(near_ceiling)}")
print(f"Cargo dependencies: {dep_count} | Lint suppressions (#[allow]/#[expect]): {allow_total} | Production unsafe tokens: {unsafe_prod_total}")
print(
    f"Intra-layer coupling: core={layer_edge_counts['core']}, infra={layer_edge_counts['infra']}, ui={layer_edge_counts['ui']} edges | "
    f"Top fan-in: {top_in} | Top fan-out: {top_out}"
)
print(
    "Feature Map: "
    f"{len(fmap.get('commands', []))} commands, "
    f"{len(fmap.get('keybindings', []))} keybindings, "
    f"{len(fmap.get('modals', []))} modals, "
    f"{len(fmap.get('backends', []))} backends, "
    f"{len(fmap.get('test_domains', []))} test domains"
)
PY
