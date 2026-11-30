# Offish Codex development workflow

Codex owns planning, architecture, delegation, review and acceptance. Cursor implements and validates a scoped specification. Follow the shared conventions in root `AGENTS.md`. This workflow governs repository development. Offish's in-app AI integration follows its own ADRs.

Read the [master plan](../plans/MASTER_PLAN.md) before architectural changes. Update the applicable [phase plan](../plans/README.md) before substantial work, tie tasks and checks to stable requirement IDs, and record significant decisions in ADRs. Keep plans, decisions and the planning index consistent. Seek agreement before changing product scope.

## Codex routing

| Work | Route | Model | Effort |
| --- | --- | --- | --- |
| Routine planning and review | Current Codex orchestrator | gpt-6.2-sol | medium |
| Complex feature planning | `complex_planner` | gpt-6.2-sol | high |
| Complex code review | `complex_reviewer` | gpt-6.2-sol | high |
| Architectural decisions | `architect` | gpt-6.2-astra | medium |
| Major phase planning and architectural deadlocks | `strategic_planner` | gpt-6.2-astra | high |

Use a fresh trusted Codex session to establish project model defaults and named agents. Identify the current execution surface and any managed overrides. Handle routine reasoning locally. When a specialist is justified and authorized, send one focused question with fresh context, file references and acceptance criteria. Specialists return findings without edits or further delegation. Use Astra high for complex diagnosis and return implementation to Cursor. If native routing is unavailable, use a permission-preserving, read-only headless session from the root with `codex -a never exec --ephemeral --sandbox read-only --model MODEL -c 'model_reasoning_effort="EFFORT"' --json -`. Verify live session metadata and account access before establishing a route. Report unavailable routes and overrides. Use the exact model and effort.

## Local metrics

At the beginning of each development task, before planning or editing, run
`python3 -B plans/phases/development-workflow/metrics.py start "Short non-sensitive task label" --complexity moderate`.
Use the actual complexity and keep the returned task ID in the work package. Use `--strategy direct` for explicitly authorized direct-only work. Use `--category workflow`, `diagnostic` or `smoke` for those tasks. Add `--checkout PATH` if the task's changes will be reviewed in an isolated checkout. Use the script from the primary Offish checkout so isolated work still shares its ledger.

For a resumed task, keep its ID and run `metrics.py stage TASK planning` (or the applicable stage) at the start of each new Codex turn. Invoke the same script with `python3 -B` for every command below. Mark transitions to `review`, `rework` and `direct` before performing that work. Native specialist telemetry is discovered through its root turn. Bind an already-run detached specialist with `metrics.py stage TASK STAGE --session THREAD --turn TURN` when the native identifiers are available. Never launch a model call for metrics.

Register each assigned work package with `metrics.py package TASK PACKAGE` and add `--checkout PATH` when it runs in a different checkout. Pass `--metrics-task TASK --metrics-package PACKAGE` to the Cursor wrapper. After independent review use `metrics.py review TASK RUN_DIRECTORY --decision accepted`, or record `retry` or `rejected` with the applicable `--reason` from CLI help. Register the same package key for retries.

At task end run `metrics.py finish TASK --status accepted`, or use `partially-completed`, `failed` or `abandoned` as appropriate. Pass `--direct-reason three-attempt-fallback` for justified fallback, or the corresponding reason for other direct work. Include only the command's compact summary in the completion report. Treat usage shown before the native turn closes as provisional. Later reports reconcile the final counters locally. Resume an interrupted task by ID. An explicitly new task in the same checkout and cohort closes a superseded open task as abandoned.

Metrics are best effort. Keep implementation moving if telemetry or storage is unavailable, report the gap, and never estimate missing token counts. Avoid reading aggregate history during normal work. At the 20-task review notice, the recorded aggregate is available with `metrics.py report --review`. Routing and thresholds require a separate decision. See the [schema and runbook](../plans/phases/development-workflow/METRICS.md).

## Work package

1. Record initial HEAD, staged and unstaged status and diff summaries, including untracked files. Preserve user changes or safely isolate overlapping work. Keep one active work package per checkout and private task artifacts in `.codex/work/`.
2. Write `.codex/work/current-task.md` with objective, requirement and decision references, assigned paths, expected behavior, edge cases, checks, acceptance criteria and exclusions. Give Cursor the implementation direction without supplying a complete patch. Keep sensitive data out of prompts and evidence.
3. From the root run `bash .codex/run-cursor.sh .codex/work/current-task.md`. The runner verifies the exact account route and live init label, uses sandboxed print mode, and records a private log directory. Follow the applicable host sandbox and approval policy. A permission grant for repository evidence is separate from Cursor's sandbox setting.
4. Read `outcome.json`, relevant tool and check output, and the final report when available. Compare Git status, changed paths and diffs with the baseline. Review requirements, regressions, maintainability, security, performance and architecture. Independently verify missing or uncertain evidence.
5. On an unsuccessful implementation, inspect useful partial edits before retrying. Keep the original specification and write a materially different correction with exact gaps, references and affected checks. Address exploration with clearer requirements, anchors, less context or an independently verifiable slice. For implementation or review failures, target the failure directly and raise effort only when complexity warrants it. On a quiet stream, inspect the terminal and transport evidence before choosing a retry. Track authentication, account, permission and other infrastructure failures separately and resolve them before retrying.
6. Allow three implementation attempts including the first. After three failed implementation attempts on the work package, diagnose the cause and use the narrowest justified Codex fallback with applicable checks. Direct Codex edits to application code, tests or implementation configuration are reserved for this fallback. Workflow maintenance is separate. Preserve partial work and disclose direct intervention.
7. Accept only after review and applicable checks pass. Record routes, attempt count, checks, decisions, gaps and fallback in `.codex/work/execution-report.md`. Record durable decisions and evidence in plans. Close the task's local metrics record and include its compact summary.

Start with Grok 4.7 Medium. Use `--effort high` for a focused implementation or review correction when stronger reasoning is justified. Reserve `--effort extra-high` for remaining implementation complexity. These are options within the three-attempt limit. A stall caused by exploration calls for a changed handoff and can stay on Medium.

The [development workflow plan](../plans/phases/development-workflow/PLAN.md) documents the exact Cursor variants, stall settings, outcomes and evidence. Use the live monitor to distinguish tools, validation, model activity and a quiet stream. Treat exit 76 as a stall with partial changes to inspect. Exit 69 identifies an infrastructure or unverified route issue. A hard deadline is optional and can terminate an active check.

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
