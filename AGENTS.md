# Working on Offish

- Read [the master plan](plans/MASTER_PLAN.md) before architectural changes. Read the applicable phase plan and accepted records in [plans/decisions](plans/decisions) before implementation. Surface conflicts between instructions, plans, and decisions before proceeding with the affected work.
- Create or update the applicable phase plan before substantial work. Tie tasks and acceptance tests to stable requirement IDs. Keep tasks small, testable, and reviewable.
- Prefer open standards and maintained open-source components. Assess licensing, portability, and maintenance before adding dependencies. Avoid unnecessary dependencies and abstractions without a concrete use.
- Write automated tests for implemented functionality, run the relevant checks, and record results. Mark work complete only when it is implemented and the required verification has passed.
- Record significant decisions in ADRs, including considered options, evidence, consequences, status, and how the decision can be revisited. Supersede accepted ADRs with linked records when decisions change.
- Keep plans, decisions, and implementation consistent. Report blockers, assumptions, unresolved questions, and verification gaps. Seek agreement before changing the product vision or expanding the agreed scope.
- Write project documentation in English. Keep phase plans under `plans/phases/` and keep the planning index current.

## Development roles

Codex plans, makes architectural decisions, delegates, reviews and accepts changes. Cursor explores the repository, implements the specification, writes tests, runs validation and diagnoses failures. Cursor works only within the assigned scope and reports decisions that need the planner. It must not delegate, change workflow controls, commit, push or use shell commands to evade write restrictions. This workflow governs repository development. Offish's in-app AI integration follows its own ADRs.

Codex only edits application source, tests or implementation configuration as a justified fallback after three unsuccessful Cursor implementation attempts on the same work package. Explicit workflow maintenance is a separate task. Preserve user edits and avoid unrelated refactoring, dependencies and scope changes. Ask only when a material requirement cannot be inferred or an action needs authorization.

## Model routing

| Work | Route | Model | Effort |
| --- | --- | --- | --- |
| Routine planning and review | Current Codex orchestrator | gpt-6.2-sol | medium |
| Complex feature planning | `complex_planner` | gpt-6.2-sol | high |
| Complex code review | `complex_reviewer` | gpt-6.2-sol | high |
| Architectural decisions | `architect` | gpt-6.2-astra | medium |
| Major phase planning and architectural deadlocks | `strategic_planner` | gpt-6.2-astra | high |
| Implementation, debugging and validation | Cursor CLI | grok-4.7-xhigh | extra high, via the model variant |

Start a fresh Codex session in the trusted repository to load the project defaults and named agents. Assess complexity before planning and review. Reassess when new evidence changes the expected benefit of escalation. Handle routine reasoning locally. Use one focused native specialist with fresh context when a stronger route is justified. Provide the question, file references and acceptance criteria. Specialists return findings or decisions to the orchestrator, with no edits or further delegation. Use Astra high for complex debugging that needs an architectural diagnosis and send implementation back to Cursor.

Use the project TOML definitions when the native interface exposes named agents. If it only exposes explicit model and effort options, use the matching pair. If native routing is unavailable, use a permission-preserving, read-only headless session from the root with `codex -a never exec --ephemeral --sandbox read-only --model MODEL -c 'model_reasoning_effort="EFFORT"' --json -`, supplying a focused prompt on stdin and substituting the exact pair. Inspect session or agent metadata for the effective model and effort and check account availability when establishing or diagnosing a route. A bundled catalog establishes CLI support. A successful live request is needed to establish access. Report missing evidence, unavailable routes or managed overrides explicitly. Never silently substitute a model or effort.

## Plan, execute and review

1. Record the initial HEAD, staged and unstaged status and diff summaries, including untracked files, before edits. Identify any overlap with the intended work. Use safe isolation if those edits cannot be preserved in place. Keep private task state in `.codex/work/` and use a single active work package per checkout unless packages are independent and isolated.
2. Write `.codex/work/current-task.md` with objective, relevant paths, linked requirement IDs and decisions, constraints, expected behavior and edge cases, tests, explicit acceptance criteria and exclusions. Split larger tasks by independently reviewable outcome. Reference repository guidance instead of copying it. Keep credentials, sensitive configuration and private data out of prompts and logs.
3. From the repository root run `bash .codex/run-cursor.sh .codex/work/current-task.md` and wait for it to finish. The wrapper checks the account catalog, uses headless print mode with the exact model and sandbox enabled, captures streams and records exit codes. Run under the applicable sandbox and approval policy. If the host protects `.codex/work/`, use the authorized work-path permission or report the blocker. Permission to write workflow files does not grant Cursor permission to operate outside the host sandbox. Check the live model metadata against the exact requested catalog entry, including the effort variant. Stop on an unverified or different route. The wrapper checks the initialization label for the Grok 4.7 Extra High variant and tolerates the optional context size. Treat a changed label as an unverified route until investigated.
4. Inspect Git status, staged and unstaged diff stats, relevant diffs and newly created files against the initial state. Review code and tests for requirements, regressions, maintainability, security, performance and accepted architectural decisions. Inspect actual command outputs and exit codes. Read the execution report and only the relevant log entries. Use independent targeted checks when evidence is missing or uncertain.
5. For an unsuccessful implementation, write focused corrections in `.codex/work/`, with file references, acceptance gaps and short excerpts or log references. Invoke the same wrapper with that correction file. Keep the original specification and rerun applicable checks invalidated by changes. Allow three implementation attempts per work package including the first. Track authentication, model, permission and other infrastructure failures separately and resolve their cause before retrying. After three implementation failures, diagnose the cause, reassess the specification and routing, and make any justified direct fix narrowly. Run all applicable checks after a direct fix and disclose it.
6. Accept only when review and all applicable checks pass. Maintain `.codex/work/execution-report.md` with the routes and escalation rationale, implementation attempt count, changes, verification evidence, assumptions, deviations, blockers and any Codex fallback. Record durable decisions and verification in the relevant plans. Keep the user-facing report concise and continue between ordinary stages without asking for confirmation.

## Validation commands

Use the root unless a command specifies a subdirectory. Use the CI sequence for changes spanning Rust and the editor, and include task-specific checks from the applicable phase plan.

```sh
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
node --test apps/desktop/tests/*.test.mjs
cargo fmt --all --check
cargo test --locked --no-default-features
cargo build --locked
```

The native build needs the Tauri desktop libraries documented in the README and CI. For applicable Rust type and lint checks use `cargo check --locked` and `cargo clippy --locked --no-default-features --all-targets`. Cargo build includes Rust type checking. The editor is JavaScript bundled by esbuild and tested with Node. It has no standalone formatter, lint or type-check script. Treat additional task-specific checks as acceptance evidence when required by the phase plan.
