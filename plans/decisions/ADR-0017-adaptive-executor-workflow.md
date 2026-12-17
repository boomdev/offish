# ADR-0017 — Isolate executor guidance and default to Grok 4.7 Medium

Status: Accepted for repository development.\
Date: 2026-11-29\
Supersedes: [ADR-0016](ADR-0016-development-agent-workflow.md).\
Requirements: [DEV-06 through DEV-09](../phases/development-workflow/PLAN.md).

## Scoped exception of 2026-12-17

The maintainer assigned the [document collaboration phases](../phases/03-versioning-and-interoperability/DOCUMENT_COLLABORATION.md) entirely to Codex, including implementation, verification and fixes. Their model table supersedes default routing for that work. No executor handoffs apply. Codex metrics remain local across the repository unless requested.

## User-mediated handoff

On 2026-12-10, the maintainer replaced automatic Cursor launches and retries with manual handoffs. Codex writes the specification and returns a path relative to the project root. The maintainer passes it to Cursor and tells the reviewing agent when work is ready to check. The reviewer runs the applicable checks and returns a separate correction document with its project-root-relative path for any required fixes. The maintainer may still run the wrapper and share its evidence.

## Context

Cursor sometimes explored for minutes before making an edit. Both CLIs load root guidance, and the old file mixed Cursor's duties with Codex's planning, delegation, editing restrictions and routing. A fresh Cursor probe returned the shared and executor markers without tools and reported the separate Codex workflow marker unavailable.

Two Medium trials completed the historical dialog handlers and passed the same independent behavior checks. With Extra High, the original instructions timed out before an edit, and isolated instructions produced correct code with a first edit after 111 seconds. The isolated Medium trial made fewer reads and used fewer reported input tokens than the original Medium trial. These are four runs on one task. The evidence supports a practical default and leaves the size and generality of each effect uncertain. [Matrix and runbook](../phases/development-workflow/PLAN.md#delegation-matrix)

## Decision

Keep repository conventions and role selection in root `AGENTS.md`. It directs Codex to read `.codex/workflow.md`. Cursor loads `.cursor/rules/executor.mdc` as an always-applied project rule, and the runner supplies the task file body with a short role prompt. Keep task specifications and private evidence in `.codex/work/`.

Use the catalog-verified Grok 4.7 Medium route for the first attempt. Keep High and Extra High as explicit options when a targeted failure requires stronger reasoning. Correct an exploration failure through the handoff or scope first. Preserve the three-attempt limit, exclude infrastructure failures from that count, and reserve direct Codex work for justified fallback. Cursor retains independent implementation and validation responsibility.

Supervise the Cursor process group and record partial-change evidence and the reason for any interruption. Use verified textual working-tree changes as a progress proxy; Codex reviews real behavior and scope. Protect active tools from inactivity checks and require a separate explicitly configured hard deadline to force a time limit during an active tool.

## Alternatives and reconsideration

Keeping Extra High pinned preserves the previous route but costs extra exploration time on this task. A blind Medium–High–Extra High ladder also increases effort after failures where missing context or broad exploration is the better explanation. Splitting instructions inside a single shared file retains the planner material in Cursor's context. Supplying complete patches reduces the independent implementation the workflow is intended to delegate.

Recheck instruction discovery and exact model labels when either CLI changes. Revisit defaults using several accepted features, including effort, attempts, review work, fallback frequency and available Codex tokens per accepted feature. Low remains untested. Stall thresholds can be tuned from observed productive runs and review false positives.
