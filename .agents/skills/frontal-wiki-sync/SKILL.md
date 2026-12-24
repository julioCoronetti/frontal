---
name: frontal-wiki-sync
description: Audits wiki documentation invariants in docs/wiki/ (published automatically to GitHub Wiki on releases to main via sync-wiki.yml).
---

## Wiki Governance
- Canonical wiki pages live inside the repository under `docs/wiki/` (`Home.md`, `Frontal-Architecture.md`) and are reviewed in normal PRs targeting `develop`.
- GitHub Wiki (`frontal.wiki.git`) is published automatically on release merges to `main` via `.github/workflows/sync-wiki.yml` (never maintain or push a manual `.wiki/` mirror).
- Never hardcode package versions in `docs/wiki/` Markdown (`Cargo.toml` is the single source of truth).

## Steps
1. Inspect `docs/wiki/` working tree status:
   `.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh status`
2. Verify clean state and invariants (must exit `0`):
   `.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh check`
3. Run invariant checks only (used by CI and `quality_gate.sh`):
   `.agents/skills/frontal-wiki-sync/scripts/wiki_sync.sh check-invariants`
