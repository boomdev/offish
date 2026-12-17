# Local development workflow metrics

Offish collects evidence about the existing Codex and Cursor workflow. The collector uses Python 3.11+, Git and native local telemetry. It issues no AI requests. The primary question is whether comparable accepted work consumes fewer Codex tokens under delegation while preserving delivery quality.

Keep collection and summaries local. Only share metrics when the maintainer asks.

## Task lifecycle

The [Codex workflow](../../../.codex/workflow.md) performs these steps during normal work. Run the script from the primary checkout, even when implementation uses an isolated checkout.

```sh
metrics=plans/phases/development-workflow/metrics.py
task=$(python3 -B "$metrics" start "Improve empty-state keyboard navigation" --complexity moderate)
python3 -B "$metrics" package "$task" keyboard
bash .codex/run-cursor.sh --metrics-task "$task" --metrics-package keyboard .codex/work/current-task.md
python3 -B "$metrics" stage "$task" review
python3 -B "$metrics" review "$task" "$run_directory" --decision accepted
python3 -B "$metrics" finish "$task" --status accepted
```

Use the wrapper's printed evidence directory as `run_directory`. Use the same task and package IDs for a corrective run. Record `--decision retry --reason exact-anchors`, or the applicable reason, for the previous attempt. Use `stage TASK rework` before developing the correction. Cursor's exit status and Codex acceptance are separate observations. Use `stage TASK direct` and a finish `--direct-reason` when Codex directly implements. Declare approved direct-only work with `start --strategy direct`.

Start tracking before editing. The initial native Codex turn timestamp defines planning start when available. Otherwise the collector clock marks the start. Classify work as trivial for a localized edit, simple for one straightforward behavior with checks, moderate for coordinated behavior or substantial edge cases, and complex for cross-component or architectural work with substantial uncertainty. Use `--checkout PATH` for an isolated task baseline or a package in a different checkout. The task's final scope comes from its designated checkout, so integrate accepted packages there before closing. Tasks already underway may use `--no-baseline` to leave change counts null.

Resume an existing task by using its ID and marking the stage at the start of the new Codex turn. A new task in the same checkout and cohort supersedes and records an unclosed task as abandoned with unknown change counts. An interrupted task remains visible as open until resumed, closed, or superseded. Use `accepted`, `partially-completed`, `failed`, or `abandoned` at explicit completion.

Use a short, non-sensitive task label. Keep prompts, internal file paths, and private details out of labels and provenance. Use `--category workflow`, `diagnostic`, or `smoke` for work outside the normal development population. Earlier trial traces remain in the private delegation archive.

## Data and schema version 1

The ledger is `.offish-metrics/events.jsonl` at the primary checkout root. Git ignores the directory. New directories and files are private by default. The collector holds an advisory lock and flushes complete JSONL records. If an interrupted write leaves a final line fragment, the next reader removes only that fragment. Identical events are idempotent. Native re-collection may append a newer usage observation for the same native turn. Reports select the latest observation for that turn; earlier snapshots remain audit history.

Each line has `schema` (integer), `kind` (string), and `id` (stable deduplication key). All records except `review_due` have a parent `task` UUID. Timestamps are UTC ISO 8601. A missing value is null or an absent optional field. Consumers must preserve nulls, exclude them from latency percentiles, and keep their denominators visible.

| Kind | Fields and interpretation |
| --- | --- |
| `task_started` | `description`, `category`, `strategy`, `complexity`, `started_at`, `started_source`, designated `checkout`, optional `provenance` and change `baseline`. The baseline contains initial HEAD and path/content fingerprints for dirty files. |
| `turn_bound` | Native `thread`, `turn`, `root_turn`, native start `at` and initial `stage`. One task owns a bound turn. Use `--session THREAD --turn TURN` only for an independently verified native turn. |
| `stage` | Native `turn`, `at`, `stage` of `planning`, `review`, `rework`, `direct`, or `unattributed`. |
| `telemetry_gap` | A stage without a verifiable native turn. The task consumption stays incomplete. |
| `package` | Stable `package` key, assigned `checkout`, and registration `at`. Multiple attempts share the key. |
| `attempt` | Wrapper-generated attempt ID, package, start, requested and effective effort, effective model, state, exit, failure reason, duration, first meaningful edit, preceding reads/searches, validation summaries, usage and total source. Catalog-only infrastructure failures are flagged `pre_inference`. |
| `attempt_review` | Attempt reference, one independent decision, sanitized reason code, and timestamp. |
| `codex_turn` | Thread/turn/root IDs, native model and effort, stage and model/effort usage breakdowns, terminal status, latest observation timestamp, coverage and collector source. |
| `task_finished` | Final status, completion time `at`, changes (`files`, `added`, `removed`, `overlap_files`), direct intervention and its reason. |
| `review_due` | First 20-closed-development-task checkpoint, aggregate and bottleneck observations. It is a dated snapshot. Use the current report for reconciled values. |

The ledger contains no raw prompts, tool arguments, tool output or logs. Attempt validation keeps recognized command names and the shell exit, without shell arguments or output. A grouped shell exit applies to the invocation as a whole. The wrapper's private evidence remains the source for individual command details. Failure and retry reasons are normalized codes. CSV omits checkout paths and Git fingerprints. Scope includes Git-visible tracked and untracked changes since the task baseline. Binary changes and changes that overlap an already dirty file give null line totals. Background unrelated changes made during the task can affect scope counts. Use an isolated checkout where scope needs to be exact.

## Usage and coverage

- **Measured.** Codex uses the native rollout log's cumulative and last-use counters. The collector takes deltas once, using the preceding session counter even for unrelated turns. Replayed rows and zero deltas are ignored. A reset uses matched last-use counters. Missing context or unverified deltas reduce coverage. Codex's native total includes input and output. Cached input and reasoning remain separate fields and are not added again. Native specialist turns linked to the bound root turn are counted independently. An unrelated turn on the same thread is excluded.
- **Measured where available.** Cursor uses terminal `usage.json` or the terminal event that produced it. If a terminal total is absent, the collector labels the arithmetic input-plus-output total as calculated. It retains cached input and reasoning separately and does not assume how the provider bills them. The observed CLI exposes no per-attempt subscription consumption. That field is null.
- **Calculated.** Stage attribution follows the stage marker in effect when each native usage event arrives. This is a boundary-based allocation, so work in flight across a transition can land on either side. Task elapsed time is wall time from the native planning start or collector start to acceptance or other closure. Task scope uses Git measurements against its baseline.
- **Unavailable.** Some Codex surfaces or ephemeral sessions omit local telemetry. Specialist usage requires visible native lineage or an explicitly bound native turn. Missing or pruned rollouts cannot be reconstructed. A Cursor timeout can consume tokens without emitting a terminal usage record. If the supervisor dies after writing its correlation marker, the collector keeps the attempt and available progress or usage. A failure before creation of any evidence directory cannot be correlated automatically. The collector uses the Linux process start identity to avoid treating a still-live attempt as interrupted.
- **Provisional.** The final Codex response can be metered after the finish command. The completion line reports observed usage as incomplete when the turn is still open. Starting the next tracked task reconciles the most recent closed task, and a report or summary can reconcile earlier tasks locally. No values are estimated.

Complete usage means every bound Codex turn has complete primary totals, no known attribution gap, every registered package has linked evidence, and every recorded Cursor inference attempt has a primary total. Optional cached/reasoning/subscription fields can still be null. Direct-only tasks have a known zero Cursor total when there were no Cursor attempts. The reports distinguish observed lower bounds from complete quotients. They do not interpret missing consumption as zero.

## Reports and comparison

```sh
python3 -B plans/phases/development-workflow/metrics.py report
python3 -B plans/phases/development-workflow/metrics.py report --from 2026-11-01 --to 2026-11-30 --complexity moderate --model "Grok 4.7" --effort medium
python3 -B plans/phases/development-workflow/metrics.py csv --view attempts > attempts.csv
python3 -B plans/phases/development-workflow/metrics.py csv --view codex > codex-usage.csv
python3 -B plans/phases/development-workflow/metrics.py report --review
```

The default population is development. Use `--category all` to view all cohorts or name a cohort explicitly. Dates are inclusive UTC task-start dates. Model and effort select tasks containing a matching native route. Their full task costs stay in the denominator and numerator. Token-per-accepted-task uses all observed consumption in the population, including open and unsuccessful work. Exact quotients require complete totals. Rates use attempts with independent Cursor review outcomes for successful counts and retain eligible incomplete work in the denominator. First-attempt acceptance requires an accepted task with every package accepted on its first implementation attempt and no direct fallback. Catalog or infrastructure failures do not count as implementation attempts. Percentiles use nearest rank for P90 and the conventional median. Latency reports include sample counts.

The 20-closed-task notice records the first aggregate and draws attention to measured bottlenecks and missing baselines. It changes no workflow settings. Compare cohorts by complexity, changed files and lines, then inspect comparable features and independent acceptance criteria. No duplicate work is launched to create a baseline. A reviewer can import a verified historical direct task from a local JSON manifest with `description`, `provenance`, `complexity`, `status`, `completed_at`, exact native `turns` as `[{"thread":"…","turn":"…"}]`, and optional measured Git `changes`. Use `metrics.py import-direct MANIFEST`. Historical tasks remain in the separate historical cohort. Mixed old sessions without verifiable task boundaries or a direct implementation record are unsuitable for automatic import.
