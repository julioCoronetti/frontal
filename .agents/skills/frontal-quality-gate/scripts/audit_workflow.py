phase("Audit Scope")
targets = args.get("targets") or [
    "crates/frontal-core/src",
    "src/infra",
    "src/ui/app",
    "src/ui",
    "tests/domains",
    "tests/specs",
    "tests/fuzz",
    ".agents/hooks",
    ".agents/scripts",
    ".agents/skills",
    ".agents/docs",
    ".github",
    ".githooks",
    "ARCHITECTURE.md",
    "AGENTS.md",
    "README.md",
    "docs/wiki",
]
objective = args.get("objective") or "Trace architecture invariants, error handling, and test coverage gaps."

phase("Parallel Research")
findings = await parallel(
    targets,
    lambda t: agent(
        (
            f"Inspect {t} in read-only mode for: {objective}\n"
            "Return concise findings citing exact file paths and line ranges only."
        ),
        schema={
            "type": "object",
            "properties": {
                "target": {"type": "string"},
                "summary": {"type": "string"},
                "files": {"type": "array", "items": {"type": "string"}},
                "risks": {"type": "array", "items": {"type": "string"}},
            },
            "required": ["target", "summary", "files", "risks"],
        },
        role=f"Audit {t}",
        type_name="research",
        workspace="inherit",
    ),
)

for item in findings:
    log(f"[{item['target']}] {item['summary']}")
    for r in item["risks"]:
        log(f"  - RISK: {r}")

findings
