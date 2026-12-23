#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(git rev-parse --show-toplevel)"
cd "$ROOT_DIR"

MODE="write"
if [[ "${1:-}" == "--check" ]]; then
  MODE="check"
elif [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
  echo "Usage: $0 [--check]"
  exit 0
elif [[ -n "${1:-}" ]]; then
  echo "Error: Unknown argument '$1'." >&2
  exit 1
fi

PYTHON_BIN="${PYTHON_BIN:-python3}"
if ! "$PYTHON_BIN" --version >/dev/null 2>&1; then
  PYTHON_BIN="python"
fi

"$PYTHON_BIN" - "$ROOT_DIR" "$MODE" <<'PY'
import json
import os
import re
import sys

root = sys.argv[1]
mode = sys.argv[2]


def read_text(rel_path):
    with open(os.path.join(root, rel_path), "r", encoding="utf-8") as f:
        return f.read()


def parse_commands():
    src = read_text("src/ui/commands_registry.rs")
    arr_match = re.search(r"pub\s+const\s+COMMANDS\s*:\s*&\[CommandDef\]\s*=\s*&\[(.*?)\];", src, re.S)
    if not arr_match:
        raise RuntimeError("Could not find COMMANDS array in src/ui/commands_registry.rs")
    blocks = re.findall(r"CommandDef\s*\{(.*?)\}", arr_match.group(1), re.S)
    commands = []
    for blk in blocks:
        def str_field(name):
            m = re.search(rf"\b{name}\s*:\s*\"([^\"]*)\"", blk)
            return m.group(1) if m else ""

        def opt_str_field(name):
            m = re.search(rf"\b{name}\s*:\s*Some\(\s*\"([^\"]*)\"\s*\)", blk)
            return m.group(1) if m else None

        def bool_field(name):
            m = re.search(rf"\b{name}\s*:\s*(true|false)", blk)
            return m.group(1) == "true" if m else False

        commands.append({
            "id": str_field("id"),
            "slash": opt_str_field("slash"),
            "alias": opt_str_field("alias"),
            "shortcut": str_field("shortcut"),
            "in_palette": bool_field("in_palette"),
            "allows_args": bool_field("allows_args"),
            "source": "src/ui/commands_registry.rs",
        })
    return commands


def parse_enum_variants(rel_path, enum_name):
    src = read_text(rel_path)
    m = re.search(rf"\bpub\s+enum\s+{enum_name}\s*\{{", src)
    if not m:
        raise RuntimeError(f"Could not find pub enum {enum_name} in {rel_path}")
    i = m.end()
    depth = 1
    body_start = i
    while i < len(src) and depth > 0:
        if src[i] == "{":
            depth += 1
        elif src[i] == "}":
            depth -= 1
        i += 1
    body = src[body_start : i - 1]
    variants = []
    cur_depth = 0
    buf = []
    for ch in body:
        if ch in "({":
            cur_depth += 1
        elif ch in ")}":
            cur_depth -= 1
        elif ch == "," and cur_depth == 0:
            variants.append("".join(buf))
            buf = []
            continue
        if cur_depth == 0:
            buf.append(ch)
    if "".join(buf).strip():
        variants.append("".join(buf))

    result = []
    for raw in variants:
        cleaned = re.sub(r"#\[[^\]]*\]", "", raw).strip()
        vm = re.match(r"([A-Za-z_][A-Za-z0-9_]*)", cleaned)
        if vm:
            result.append(vm.group(1))
    return result


def to_snake(name):
    s = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", name)
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s).lower()


def resolve_modal_source(variant):
    snake = to_snake(variant)
    candidates = [
        f"src/ui/modal/{snake}.rs",
        f"src/ui/modal/{snake}/mod.rs",
        f"src/ui/modal/{snake.split('_')[0]}.rs",
        f"src/ui/modal/{snake.split('_')[0]}/mod.rs",
    ]
    for cand in candidates:
        if os.path.isfile(os.path.join(root, cand)):
            return cand
    return "src/ui/modal/mod.rs"


def resolve_backend_adapter(variant):
    for stem in (variant.lower(), to_snake(variant)):
        cand = f"src/infra/backends/{stem}.rs"
        if os.path.isfile(os.path.join(root, cand)):
            return cand
    return "src/infra/backends/mod.rs"


def parse_test_domains():
    domains_dir = os.path.join(root, "tests", "domains")
    entries = []
    for name in sorted(os.listdir(domains_dir)):
        if name == "mod.rs":
            continue
        full = os.path.join(domains_dir, name)
        if os.path.isdir(full):
            entries.append(f"{name}/")
        elif name.endswith(".rs"):
            entries.append(name)
    return entries


def parse_dependencies():
    manifest = read_text("Cargo.toml")
    deps = []
    in_deps = False
    for raw in manifest.splitlines():
        line = raw.strip()
        if line.startswith("[") and line.endswith("]"):
            in_deps = line in ("[dependencies]", "[target.'cfg(unix)'.dependencies]")
            continue
        if in_deps and line and not line.startswith("#") and "=" in line:
            deps.append(line.split("=", 1)[0].strip())
    return sorted(deps)


def parse_keybindings():
    src = read_text("src/ui/app/events/keyboard.rs")
    keys = set()
    for m in re.finditer(
        r"KeyModifiers::CONTROL\)\s*&&\s*key\.code\s*==\s*KeyCode::Char\('([a-zA-Z])'\)",
        src,
    ):
        keys.add(f"Ctrl+{m.group(1).upper()}")
    for m in re.finditer(
        r"key\.code\s*==\s*KeyCode::Char\('([a-zA-Z])'\)\s*&&\s*key\.modifiers\.contains\(KeyModifiers::CONTROL\)",
        src,
    ):
        keys.add(f"Ctrl+{m.group(1).upper()}")
    if "KeyModifiers::ALT" in src and "(1..=9)" in src:
        keys.add("Alt+1..9")
    if "KeyCode::Char('v')" in src and "KeyModifiers::CONTROL" in src and "KeyModifiers::ALT" in src:
        keys.add("Ctrl+V")
        keys.add("Alt+V")
    if "KeyCode::Enter" in src and "KeyModifiers::SHIFT" in src:
        keys.add("Shift+Enter")
    if "KeyCode::Enter" in src and "KeyModifiers::ALT" in src:
        keys.add("Alt+Enter")
    for code, label in (
        ("KeyCode::Tab", "Tab"),
        ("KeyCode::BackTab", "Shift+Tab"),
        ("KeyCode::Esc", "Esc"),
        ("KeyCode::PageUp", "PageUp"),
        ("KeyCode::PageDown", "PageDown"),
    ):
        if code in src:
            keys.add(label)
    return [
        {"key": k, "source": "src/ui/app/events/keyboard.rs"}
        for k in sorted(keys)
    ]


def build_feature_map():
    modals = [
        {"variant": v, "source": resolve_modal_source(v)}
        for v in parse_enum_variants("src/ui/modal/mod.rs", "Modal")
    ]
    backends = [
        {"variant": v, "adapter": resolve_backend_adapter(v)}
        for v in parse_enum_variants("src/core/backend.rs", "BackendKind")
    ]
    return {
        "generated_by": ".agents/scripts/sync_generated.sh",
        "schema_version": 2,
        "dependencies": parse_dependencies(),
        "commands": parse_commands(),
        "keybindings": parse_keybindings(),
        "modals": modals,
        "backends": backends,
        "test_domains": parse_test_domains(),
    }


def list_rs_grouped(rel_dir):
    base = os.path.join(root, rel_dir)
    top_files = []
    subdirs = {}
    for entry in sorted(os.listdir(base)):
        full = os.path.join(base, entry)
        if os.path.isfile(full) and entry.endswith(".rs"):
            top_files.append(entry)
        elif os.path.isdir(full):
            sub_files = []
            for dp, _, fns in os.walk(full):
                for fn in sorted(fns):
                    if fn.endswith(".rs"):
                        sub_files.append(os.path.relpath(os.path.join(dp, fn), full).replace("\\", "/"))
            if sub_files:
                subdirs[entry] = sorted(sub_files)
    return top_files, subdirs


def format_layer_section(title, rel_dir):
    top_files, subdirs = list_rs_grouped(rel_dir)
    lines = [f"## {title} (`{rel_dir}/`)"]
    for fn in top_files:
        lines.append(f"- `{rel_dir}/{fn}`")
    for sub, files in sorted(subdirs.items()):
        joined = ", ".join(f"`{f}`" for f in files)
        lines.append(f"- `{rel_dir}/{sub}/`: {joined}")
    return "\n".join(lines)


def build_structure_md():
    src_root_files = sorted(
        fn
        for fn in os.listdir(os.path.join(root, "src"))
        if fn.endswith(".rs") and os.path.isfile(os.path.join(root, "src", fn))
    )
    sections = [
        "# Frontal Repository Structure",
        "",
        "> Auto-generated from the live filesystem by `.agents/scripts/sync_generated.sh`. Do not edit manually.",
        "",
        format_layer_section("Core Domain", "src/core"),
        "",
        format_layer_section("Infrastructure & IPC", "src/infra"),
        "",
        format_layer_section("Terminal Interface", "src/ui"),
        "",
        "## Entrypoints (`src/`)",
        *[f"- `src/{fn}`" for fn in src_root_files],
        "",
        format_layer_section("Integration Test Domains", "tests/domains"),
        "",
        "## Test Harness (`tests/`)",
        "- `tests/suite.rs`",
        "- `tests/common/mod.rs`",
        "",
    ]
    return "\n".join(sections)


outputs = {
    ".agents/feature_map.json": json.dumps(build_feature_map(), indent=2) + "\n",
    ".agents/docs/structure.md": build_structure_md(),
}

drifted = []
for rel_path, expected in outputs.items():
    full_path = os.path.join(root, rel_path)
    current = None
    if os.path.isfile(full_path):
        with open(full_path, "r", encoding="utf-8") as f:
            current = f.read()
    if current != expected:
        drifted.append(rel_path)
        if mode == "write":
            os.makedirs(os.path.dirname(full_path), exist_ok=True)
            with open(full_path, "w", encoding="utf-8") as f:
                f.write(expected)

if mode == "check":
    if drifted:
        print(
            "Error: Generated metadata drifted from source code: "
            + ", ".join(drifted)
            + ". Run `.agents/scripts/sync_generated.sh` to regenerate.",
            file=sys.stderr,
        )
        sys.exit(1)
    print("Generated metadata check passed (.agents/feature_map.json, .agents/docs/structure.md).")
else:
    if drifted:
        print("Regenerated: " + ", ".join(drifted))
    else:
        print("Generated metadata already up to date.")
PY
