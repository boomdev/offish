# Offish Codex development workflow

Codex owns planning, architecture, handoff documents, independent review and acceptance. Cursor implements and validates a scoped specification. The user relays all handoffs. Follow the shared conventions in root `AGENTS.md`. This workflow governs repository development. Offish's in-app AI integration follows its own ADRs.

Read the [master plan](../plans/MASTER_PLAN.md) before architectural changes. Update the applicable [phase plan](../plans/README.md) before substantial work, tie tasks and checks to stable requirement IDs, and record significant decisions in ADRs. Keep plans, decisions and the planning index consistent. Seek agreement before changing product scope.

## Document collaboration exception

For the [Phase 3 document collaboration plan](../plans/phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md), Codex owns analysis, implementation, testing, fixes and acceptance. Follow its per-phase model table in place of the default routes. Use direct tracking and skip all user-mediated work packages and Cursor handoffs for this scope.

## Codex routing

| Work | Route | Model | Effort |
| --- | --- | --- | --- |
| Routine planning and review | Current Codex orchestrator | gpt-6.2-sol | medium |
| Complex feature planning | `complex_planner` | gpt-6.2-sol | high |
| Complex code review | `complex_reviewer` | gpt-6.2-sol | high |
| Architectural decisions | `architect` | gpt-6.2-astra | medium |
| Major phase planning and architectural deadlocks | `strategic_planner` | gpt-6.2-astra | high |

Use a fresh trusted Codex session to establish project model defaults and named agents. Identify the current execution surface and any managed overrides. Handle routine reasoning locally. When a specialist is justified and authorized, send one focused question with fresh context, file references and acceptance criteria. Specialists return findings without edits or further delegation. Use Astra high for complex diagnosis and write a handoff for the user to relay when implementation is needed. If native routing is unavailable, use a permission-preserving, read-only headless session from the root with `codex -a never exec --ephemeral --sandbox read-only --model MODEL -c 'model_reasoning_effort="EFFORT"' --json -`. Verify live session metadata and account access before establishing a route. Report unavailable routes and overrides. Use the exact model and effort.

## Local metrics

At the beginning of each development task, before planning or editing, run
`python3 -B plans/phases/development-workflow/metrics.py start "Short non-sensitive task label" --complexity moderate`.
Use the actual complexity and keep the returned task ID in the work package. Use `--strategy direct` for explicitly authorized direct-only work. Use `--category workflow`, `diagnostic` or `smoke` for those tasks. Add `--checkout PATH` if the task's changes will be reviewed in an isolated checkout. Use the script from the primary Offish checkout so isolated work still shares its ledger.

For a resumed task, keep its ID and run `metrics.py stage TASK planning` (or the applicable stage) at the start of each new Codex turn. Invoke the same script with `python3 -B` for every command below. Mark transitions to `review`, `rework` and `direct` before performing that work. Native specialist telemetry is discovered through its root turn. Bind an already-run detached specialist with `metrics.py stage TASK STAGE --session THREAD --turn TURN` when the native identifiers are available. Never launch a model call for metrics.

Register each assigned work package with `metrics.py package TASK PACKAGE` and add `--checkout PATH` when it runs in a different checkout. Include the task ID and package key in the handoff so the user can link any wrapper run. When the user supplies a wrapper run, after independent review use `metrics.py review TASK RUN_DIRECTORY --decision accepted`, or record `retry` or `rejected` with the applicable `--reason` from CLI help. Register the same package key for retries.

At task end run `metrics.py finish TASK --status accepted`, or use `partially-completed`, `failed` or `abandoned` as appropriate. Record the applicable reason for any direct work the user explicitly assigns to Codex. Keep metrics local. Omit usage, summaries and telemetry gaps from user-facing updates and completion reports unless the user requests them. Treat usage shown before the native turn closes as provisional. Later reports reconcile the final counters locally. Resume an interrupted task by ID. An explicitly new task in the same checkout and cohort closes a superseded open task as abandoned.

Metrics are best effort. Keep implementation moving if telemetry or storage is unavailable and never estimate missing token counts. Avoid reading aggregate history during normal work. At the 20-task review notice, the recorded aggregate is available with `metrics.py report --review`. Routing and thresholds require a separate decision. See the [schema and runbook](../plans/phases/development-workflow/METRICS.md).

## User-mediated work packages

1. Record the starting HEAD, staged and unstaged status, and untracked files. Preserve user changes and keep one active work package per checkout. Keep private artifacts in `.codex/work/`.
2. Write an initial Markdown handoff, for example `.codex/work/<task>-handoff.md`, with the objective, requirement and decision references, assigned paths, expected behavior, edge cases, checks, acceptance criteria, exclusions, and metrics identifiers. Keep sensitive data out of the handoff. Return the exact path relative to the project root and end the turn so the user can pass it to Cursor. Codex must never launch Cursor, run its wrapper, contact it, or transfer work to it through another tool.
3. When the user reports that Cursor has finished or otherwise asks for acceptance review, inspect the changes against the handoff and baseline. Review requirements, regressions, maintainability, security, performance and architecture. Run the applicable checks independently. Use any evidence the user shares.
4. If fixes are needed, preserve the original handoff and write a second document, for example `.codex/work/<task>-correction-1.md`. Reference the initial handoff and give precise findings, affected files, new instructions and acceptance checks. Return the exact project-root-relative path and end the turn so the user can relay it. Apply the same review and correction process after each user-reported completion. Implement fixes directly only when the user explicitly assigns them to Codex. Workflow maintenance is separate.
5. Accept only after review and applicable checks pass. Record checks, decisions and remaining gaps. Record durable decisions and evidence in plans. Close the task's local metrics record.

The maintainer can run the optional Cursor wrapper and share its evidence. The [development workflow plan](../plans/phases/development-workflow/PLAN.md) records the model variants and earlier supervised runs.

## Validation

Use the root unless a command specifies a subdirectory. Run the applicable phase checks. Use the CI sequence for changes spanning Rust and the editor.

```sh
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
node --test apps/desktop/tests/*.test.mjs
cargo fmt --all --check
cargo test --locked --no-default-features
cargo build --locked
```

The native build requires the Tauri libraries documented in the README and CI. Use `cargo check --locked` and `cargo clippy --locked --no-default-features --all-targets` where applicable. The editor uses esbuild and Node tests. Include task-specific checks from the applicable phase.
