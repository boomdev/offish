# Development workflow rollout

This internal rollout applies across delivery phases. Offish's product agent boundary remains governed by [ADR-0005](../../decisions/ADR-0005-mediated-agent-integration.md).

| ID | Deliverable | Acceptance evidence |
| --- | --- | --- |
| DEV-01 | Preserve repository rules and encode planning, review, retry and completion gates | Review the instruction diff and compare validation commands with CI |
| DEV-02 | Configure Codex's default route and read-only reasoning roles | Check configuration, fresh-session discovery, and live model and effort evidence |
| DEV-03 | Run Cursor headlessly with the exact requested model and capture evidence | Verify the account catalog, run a no-edit smoke test, and check logs and exit codes |
| DEV-04 | Preserve source, tests, user edits and workflow controls | Inspect the final Git diff, ignore rules and protection settings |

## Verification

Verified on 2026-11-29. Initial Git state was clean at `c393341`.

- **DEV-01**. Preserved the existing planning and ADR rules. Compared the documented validation sequence with the GitHub Actions job and desktop package. The additional Rust checks use Cargo's type checker and Clippy. Offish application checks were outside the scope of this workflow smoke test.
- **DEV-02**. Codex CLI 0.172.0 discovered the root instructions in a fresh session. A live default request reported `gpt-6.2-sol` at `medium`. A native `strategic_planner` request with fresh context completed, and its child turn metadata recorded `gpt-6.2-astra` at `high`. Both model slugs and effort levels appear in the CLI catalog. The other specialist definitions passed static checks. Ephemeral sessions may fail when a subagent tries to inherit history, so the workflow requests fresh specialist context.
- **DEV-03**. Cursor CLI 2026.11.22-e9042b2 accepted the project permissions-only JSON. The signed-in catalog listed exact slug `grok-4.7-xhigh`. The final wrapper returned `OFFISH_CURSOR_SMOKE` with zero catalog and agent exit codes, and the startup event reported `Grok 4.7 256K Extra High`. The smoke used no tools. Synthetic runner checks also covered report extraction, failure status propagation and workflow-file change detection.
- **DEV-04**. Git ignore checks, `git diff --check`, `bash -n`, TOML and JSON parsing and the source/test change check passed. The managed session mounted `.codex` read-only and needed scoped approval for setup and smoke execution. Cursor's direct edit denies and the wrapper's change detection complement any shell-level protection supplied by the host sandbox.
