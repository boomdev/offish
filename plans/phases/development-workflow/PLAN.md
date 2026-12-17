# Development workflow rollout

This internal rollout applies across delivery phases. Offish's product agent boundary remains governed by [ADR-0005](../../decisions/ADR-0005-mediated-agent-integration.md).

The [document collaboration phases](../03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md) use Codex directly for all stages under the maintainer’s 2026-12-17 exception. Local metrics stay private unless requested across all Codex work.

Since 2026-12-10, the maintainer relays all agent handoffs. Codex returns the project-root-relative path to the initial specification. When the maintainer returns completed work for review, the reviewing agent runs the checks and provides a separate correction handoff by project-root-relative path if needed. The wrapper trials below record the earlier workflow. The wrapper remains available for the maintainer to run. [ADR-0017](../../decisions/ADR-0017-adaptive-executor-workflow.md#user-mediated-handoff).

| ID | Deliverable | Acceptance evidence |
| --- | --- | --- |
| DEV-01 | Preserve repository rules and encode planning, review, retry and completion gates | Review the instruction diff and compare validation commands with CI |
| DEV-02 | Configure Codex's default route and read-only reasoning roles | Check configuration, fresh-session discovery, and live model and effort evidence |
| DEV-03 | Run Cursor headlessly with the exact requested model and capture evidence | Verify the account catalog, run a no-edit smoke test, and check logs and exit codes |
| DEV-04 | Preserve source, tests, user edits and workflow controls | Inspect the final Git diff, ignore rules and protection settings |
| DEV-05 | Diagnose stalled Cursor implementation runs and expose progress | Analyze existing event streams, run disposable edit probes with the pinned route and verify a live view that omits prompt and file contents |
| DEV-06 | Isolate planner and executor instructions | Fresh CLI probes demonstrate role-specific discovery and shared guidance |
| DEV-07 | Compare Grok 4.7 instruction sets and effort variants | Matched serial trials retain route metadata, telemetry, diffs, validation and acceptance review |
| DEV-08 | Detect stalls and support evidence-based retries | Automated traces and process tests cover interruption, safe handling of active tools, exit evidence and meaningful-progress detection |
| DEV-09 | Verify end-to-end delegation | Cursor delivers a behavioral change with tests from a Codex specification, and Codex accepts it after independent review and validation |
| DEV-10 | Collect local workflow metrics without changing delegation | Native log fixtures demonstrate task/turn/attempt correlation, deduplication, partial telemetry and interrupted work recovery |
| DEV-11 | Report comparable outcomes and costs | Aggregate and CSV fixtures include unsuccessful work, isolate non-development cohorts and flag the 20-task review threshold |

### Metrics scope

Record development and non-development work in the same versioned local ledger with separate cohorts. Use native Codex turn attribution and the Cursor wrapper's existing outputs. Require independent acceptance and disclose incomplete usage rather than estimating tokens. Compare direct and delegated strategies only when provenance, complexity and scope support the comparison. Preserve routing and supervision behavior.

### DEV-10 and DEV-11 verification

The [local metrics schema and runbook](METRICS.md) define task boundaries, stage attribution, typed nulls, stable CSV views and the 20-closed-task review checkpoint. The ledger is Git-ignored under `.offish-metrics/`. A start, stage, package, independent review and finish record connect tasks with native Codex turns and Cursor attempts. Cursor writes correlation metadata without changing its model or supervision settings.

Existing native logs reproduced 62,120 Codex orchestrator tokens and 20,191 specialist tokens on the same prior root turn, with no additional model request. Archived Cursor evidence yielded its completed run's 18,106 input-plus-output tokens, exit-zero validation, and a null token total for the stalled run. The earlier workflow setup and diagnostic traces remain outside the development totals. No historical direct implementation was imported because a comparable accepted task with independently verified turn boundaries and scope was unavailable.

All 25 workflow tests passed. Coverage includes resumed and replayed counters, gaps in cumulative usage, native model transitions and specialist attribution, attempt linkage, concurrent deduplication, interrupted recovery, late final-turn reconciliation, filters, aggregates, cohort isolation, CSV and the review threshold. Wrapper syntax and diff checks passed. Application and staged diffs against their starting state remained empty.

### Delegation revision scope and success criteria

This is workflow maintenance in a managed Codex session. The active session already inherited the old root instructions and its host permissions remain in force. Fresh trusted CLI sessions must discover the revised instructions from disk. Application trials use disposable clones and the existing sandboxed Cursor CLI.

Accept a trial only when the route is verified from the live init event, edits stay within scope, original behavior and edge cases pass review, and the requested checks ran successfully. Compare time and completed reads/searches to the first accepted source edit as secondary measures. Report useful partial work separately from accepted trials. A workflow acceptance run should require no Codex-authored application patch, target one accepted Cursor attempt, and record attempts, review work and available token counters. A single task cannot establish a feature-level Codex token savings trend.

Flag the first review after 20 closed real development tasks. Record first-attempt acceptance rate, implementation attempts and Codex fallback per feature. Where usage is available, sum Codex planning, correction and review tokens per accepted feature and retain cache counters separately. Compare comparable scopes and keep the same acceptance bar. Lower token counts count as an improvement only when independent acceptance and fallback outcomes hold.

### Cursor stall investigation

Use the Empty Trash traces to distinguish model activity, tool failures and wrapper termination. In an isolated checkout, progress from a Markdown edit to a JavaScript edit with validation and a multi-file change with tests. Record observed writes, tool timing and terminal outcomes. Keep application files out of the workflow changes.

Run the wrapper normally. In a second terminal, pass its printed evidence directory to the monitor. Omit `--follow` to inspect a finished or interrupted run.

```sh
python3 plans/phases/development-workflow/show-cursor-progress.py .codex/work/logs/cursor.EXAMPLE --follow
```

The monitor displays the startup model, tool start and completion events, paths, recorded shell exits, tool durations when available and a heartbeat. The private `events.jsonl` contains the full payloads Cursor emitted, including file contents and command output. The wrapper saves stderr separately and extracts the final report on success. [Cursor's event format](https://prod.cursor.com/docs/cli/reference/output-format)

Use recent activity and pending tool calls to tell ongoing exploration from a long-running tool or a quiet stream. Check the Git diff to verify a write and `report.md` for the wrapper's successful report extraction. The current supervisor records its final status in `wrapper.exit` and `outcome.json`. Older logs may lack an exit marker after an external timeout. For those runs, preserve the external supervisor's exit and stop the follower after the run ends.

## Verification

Verified on 2026-11-29. Initial Git state was clean at `c393341`.

- **DEV-01**. Preserved the existing planning and ADR rules. Compared the documented validation sequence with the GitHub Actions job and desktop package. The additional Rust checks use Cargo's type checker and Clippy. Offish application checks were outside the scope of this workflow smoke test.
- **DEV-02**. Codex CLI 0.172.0 discovered the root instructions in a fresh session. A live default request reported `gpt-6.2-sol` at `medium`. A native `strategic_planner` request with fresh context completed, and its child turn metadata recorded `gpt-6.2-astra` at `high`. Both model slugs and effort levels appear in the CLI catalog. The other specialist definitions passed static checks. Ephemeral sessions may fail when a subagent tries to inherit history, so the workflow requests fresh specialist context.
- **DEV-03**. Cursor CLI 2026.11.22-e9042b2 accepted the project permissions-only JSON. The signed-in catalog listed exact slug `grok-4.7-xhigh`. The final wrapper returned `OFFISH_CURSOR_SMOKE` with zero catalog and agent exit codes, and the startup event reported `Grok 4.7 256K Extra High`. The smoke used no tools. Synthetic runner checks also covered report extraction, failure status propagation and workflow-file change detection.
- **DEV-04**. Git ignore checks, `git diff --check`, `bash -n`, TOML and JSON parsing and the source/test change check passed. The managed session mounted `.codex` read-only and needed scoped approval for setup and smoke execution. Cursor's direct edit denies and the wrapper's change detection complement any shell-level protection supplied by the host sandbox.

### DEV-05 verification

The investigation started from a clean checkout at `fb41f8b`. All disposable implementations used Cursor CLI 2026.11.22-e9042b2, the existing wrapper and the live `Grok 4.7 256K Extra High` route. One managed-sandbox launch failed before emitting an event because Cursor could not create its project session directory under `~/.cursor/projects`. Scoped host approval resolved that launch failure, with Cursor's own sandbox still enabled.

| Run | Evidence | Outcome |
| --- | --- | --- |
| Original Empty Trash attempts | `cursor.5vLrzP`, `cursor.moyXbm` | Completed 91 and 81 read/search calls before interruption with exit 130 and zero edit calls |
| Original frontend wiring | `cursor.to50OS` | Completed 26 read/search calls with zero edit calls. The supervising timeout returned 124 and the wrapper did not write `agent.exit` |
| Original Markdown and HTML controls | `cursor.4pHUcE`, `cursor.V6p4pk` | Both wrote the assigned files and exited 0 |
| Disposable Markdown edit | `cursor.3heQTq` | Correct edit and readback, exit 0, 12 seconds in the agent |
| Disposable JavaScript edit and syntax check | `cursor.MYb58r` | Correct edit, `node --check` exit 0 and agent exit 0, 24 seconds in the agent |
| Disposable multi-file JavaScript change and tests | `cursor.V1MRkT` | Correct changes, four passing Node tests, agent exit 0, 35 seconds in the agent |
| Replay of original frontend prompt | `cursor.Do9hdB` | Completed 38 read/search calls. Four-minute timeout returned 124 with zero edit calls |
| Frontend prompt with named first edit and file slices | `cursor.ljf8fi` | First edit 213 seconds after the first tool call. Four edits landed before the four-minute timeout, which returned 124 before validation or a report |
| Isolated production CSS change | `cursor.HzbnlE` | Exact CSS change and successful diff check, agent exit 0, 33 seconds in the agent |
| Isolated production JavaScript guards | `cursor.7nRD38` | Both guards changed as requested, syntax and diff checks passed, agent exit 0, 40 seconds in the agent |
| Isolated dialog handlers | `cursor.Z0ygRy` | Completed 25 read/search calls. The 150-second timeout returned 124 with zero edit calls |

All tool calls recorded in the three original interrupted runs completed. The longest took about 155 ms, and the final event in each stream was a model activity event. The traces locate the delay before the first edit call. They cannot establish why the model chose to keep exploring.

The frontend replay restored the historical tracked baseline and the exact HTML produced by the earlier markup step. The original live checkout also had an in-progress phase-plan edit. The comparison runs used fresh sessions and overlapped in separate clones, so the run-to-run timing is observational. The comparison confirmed writes to the same stylesheet and editor when the tasks were reduced to specific local changes. The handler-only run shows that reducing the file count alone can still leave a stall. For follow-up attempts, give Cursor one independently verifiable behavior per handoff and watch the time to the first edit.

The production source and the wrapper in the working checkout were untouched. Four monitor tests passed using `python3 -B -m unittest discover -s plans/phases/development-workflow -p 'test_*.py'`. Live follow mode displayed tool timings and a heartbeat while Cursor was thinking between calls. Disposable logs and specifications are in the corresponding clones under `/tmp/offish-cursor-diagnose.NXfK52`.

## Role isolation and adaptive routing

### Instruction audit

- Root `AGENTS.md` was the only applicable repository-wide instruction file in the old checkout. Both CLIs discover root guidance. Cursor also received a wrapper preamble explicitly directing it back to that file. The source-edit restriction was phrased for Codex, but Cursor had to interpret the role boundary while receiving the planning, delegation, routing and three-attempt rules.
- Codex CLI 0.172.0 uses the trusted project's `.codex/config.toml` defaults, `gpt-6.2-sol` at Medium, in preference to the user's `gpt-6-luna` default. The audit found no global Codex `AGENTS.md` or override and no configured fallback names in the accessible user and project config. The user command rules are an execution permission layer. The managed session performing this rollout inherited the old guidance and protected the active `.codex` directory. Those host constraints are separate from defaults for newly launched local sessions. [Codex repository instructions](https://developers.openai.com/cookbook/examples/gpt-5/codex_prompting_guide#using-agentsmd)
- Cursor CLI 2026.11.22-e9042b2 loaded the shared marker from root `AGENTS.md` and the executor marker from an always-applied `.cursor/rules/executor.mdc` without tools. It reported the separate Codex workflow marker unavailable. The audit found no nested agent instruction files, global CLI configuration, global rule files, or accessible user-rule entries in the checked local settings. Account or administrator-managed rules cannot be ruled out from local inspection. Existing project permissions remained active. [Cursor CLI rules](https://cursor.com/docs/cli/using#rules)

Shared conventions and role selection live in `AGENTS.md`. Codex follows its explicit pointer to `.codex/workflow.md`. Cursor automatically receives the executor rule and the runner supplies the work specification. The executor rule targets a first meaningful edit within ten reads or searches as guidance. [ADR-0017](../../decisions/ADR-0017-adaptive-executor-workflow.md)

### Delegation matrix

The four trials ran serially with fresh sessions in disposable clones at `a03bc77`. Each clone had identical prior HTML, stylesheet and JavaScript guard changes. All four used the same historical handler specification, wrapper build, sandbox flags, execution environment and 150-second limit. The original instruction variant kept the old root guidance and wrapper preamble. The isolated variant used the shared root, always-applied executor rule and short role preamble. Scoped host approval let Cursor create its session state and left its own sandbox enabled.

First-edit time measures from agent launch to the first completed edit that changed source. Total includes agent startup. Duplicate counts use substantially identical paths, ranges and search filters with presentation flags omitted. Tokens are Cursor-reported input, output, reasoning and cache reads in that order. The fields are reported individually because reasoning and output may overlap.

| Trial | Live effort and instructions | First edit | Reads/searches before edit or timeout | Duplicates | Total | Outcome | Tokens (input / output / reasoning / cache read) |
| --- | --- | ---: | ---: | ---: | ---: | --- | --- |
| A | Medium, original | 57.55 s | 14 | 0 | 67.39 s | Accepted, exit 0 | 26,470 / 4,056 / 2,526 / 180,352 |
| B | Medium, isolated | 54.86 s | 11 | 0 | 63.48 s | Accepted, exit 0 | 17,776 / 4,012 / 2,741 / 183,552 |
| C | Extra High, original | — | 19 | 0 | 150.04 s | Deadline, exit 124, no edit or validation | Unavailable |
| D | Extra High, isolated | 111.36 s | 14 | 0 | 118.67 s | Accepted, exit 0 | 42,556 / 7,777 / 6,344 / 176,384 |

All live labels used the `Grok 4.7 256K` family prefix and the selected effort. A, B and D ran `node --check apps/desktop/editor.mjs` and `git diff --check` successfully. Independent review exercised open guards, focus and cancellation, exactly one IPC call while pending, retry after failure, status and focus restoration with mocked DOM and IPC. The three implementations passed. C's final events showed model activity after all reads completed. The private `.codex/work/logs/delegation-2026-11-29/` archive contains raw events, specifications, the trial wrapper and independent review harnesses.

The audit confirms that Cursor received Codex-only material. The B–A comparison is consistent with reduced exploration and input usage after isolation, and D completed where C timed out. Both Medium runs met the quality gate, and the successful Extra High run took nearly twice as long to reach its first edit as the isolated Medium run. These observations support Medium as the first-attempt default for planned work. They do not establish an effort effect independent of task, prompt and ordinary run-to-run variance. The representative trial provides a different task as a check on the default.

### Stall policy and rework

The live catalog lists `grok-4.7-low`, `grok-4.7-medium`, `grok-4.7-high` and `grok-4.7-xhigh` alongside Fast variants. The runner uses the verified non-Fast Medium variant by default and accepts `--effort high` and `--effort extra-high` explicitly. An exploration failure calls for a clearer handoff or focused scope, usually at the same effort. Use higher effort for a specific implementation or review failure when its complexity warrants it. Low remains untested and is not routed.

The defaults are 15 completed reads or searches since the last substantive edit, three equivalent reads or searches, 90 seconds before the first edit at Medium, 135 seconds at higher efforts, and 120 seconds without progress after an edit. A and B stayed below the Medium limits. C crossed 15 reads at 40 seconds. D needed 111 seconds before its edit, which motivated the larger first-edit window for higher efforts. Change limits explicitly for an unusually broad work package. The CLI exposes `--read-limit`, `--repeat-limit`, `--first-edit-seconds` and `--idle-seconds`; zero disables a check.

The supervisor differentiates exploration, repeated exploration, reasoning without progress, quiet streams, active edits, pending tools and validation. Pending tools are exempt from inactivity cutoffs. Run long checks in the foreground so their tool calls stay pending. A normal validation completion grants time to interpret the result. A separately configured `--timeout` is a hard execution deadline. New working-tree content is a progress proxy. The detector filters blank-line and trailing-space churn, recognized source-comment-only additions and returns to previously seen content. Codex checks actual scope and behavior during acceptance.

Exit 76 records a stall. Exit 69 covers infrastructure and unverified model routes. An explicit deadline returns 124. SIGINT and SIGTERM preserve the exact interruption and before/after evidence. SIGKILL cannot be handled. Inspect `outcome.json`, `progress.json`, before/after snapshots and the diff before writing a materially different retry. Keep useful edits and count only implementation attempts toward the three-attempt ceiling.

### Workflow acceptance evidence

- Fresh Codex discovery used the installed CLI from the trusted Offish root, with an ephemeral read-only session and no model override. Its first tool opened `.codex/workflow.md`, and it reported the development roles, the three-attempt limit and Cursor's Medium default. It did not open the executor rule. The managed host required scoped approval for Codex's own session initialization. The CLI reported 41,531 input tokens, including 27,392 cached, and 323 output tokens for this discovery turn. Those are discovery costs, not implementation planner costs.
- The live High smoke verified `Grok 4.7 256K High`. A deliberate one-second watchdog probe exercised live stall handling. The wrapper returned 76, recorded a quiet stream and an overdue first edit, and saved the Cursor exit 143 and workspace snapshots.
- The first pane-allocation implementation attempt ran at the default Medium and stopped with exit 76 after 92.39 seconds from agent launch. Three reads/searches had completed, model events were recent, and the application baseline was intact. Codex checked the resize caller and prepared a materially different correction with concrete allocation arithmetic, examples, and explicit exclusions at the same effort.
- Cursor implemented the corrected pane allocation and tests at Medium. First edit was 65.69 seconds after launch and four reads/searches. The run exited 0 after 79.52 seconds. Cursor ran the six Node tests and the diff check. Codex reviewed both application files, reran the tests, and accepted after a separate harness passed eight edge cases, the old API checks and 400 generated combinations. The same harness failed against the prior baseline. This used two implementation attempts and zero Codex-authored application edits. Cursor reported 12,621 input, 5,485 output, 4,413 reasoning and 70,272 cache-read tokens on the successful attempt. Managed Codex planner usage for the feature was unavailable, so the run establishes delivery and retry behavior, not a token-savings baseline.
- Fifteen workflow and monitor tests passed using `python3 -B -m unittest discover -s plans/phases/development-workflow -p 'test_*.py'`. Coverage includes early route verification, infrastructure errors, duplicate searches, cosmetic edits, partial changes and same-effort retry, pending foreground validation, explicit deadlines, SIGTERM and monitor completion. Bash syntax and diff checks passed. The active application checkout stayed at `fb41f8b` with its application diff empty.
