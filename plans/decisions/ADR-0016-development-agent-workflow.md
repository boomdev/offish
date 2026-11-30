# ADR-0016 — Use Codex for development reasoning and Cursor for implementation

Status: Superseded by [ADR-0017](ADR-0017-adaptive-executor-workflow.md).\
Date: 2026-11-29\
Requirements: [DEV-01 through DEV-04](../phases/development-workflow/PLAN.md)

## Context

The maintainer asked to concentrate Codex usage on design and review and delegate implementation and validation to a pinned Cursor model. [ADR-0005](ADR-0005-mediated-agent-integration.md) continues to govern the separate in-app agent integration.

## Decision

Use root `AGENTS.md` as the workflow entry point, project TOML for Codex routing and one wrapper for Cursor evidence capture. Codex owns work packages, acceptance, and the three-attempt correction loop. Cursor runs within the applicable sandbox with project permission denies for direct workflow edits and further delegation. The wrapper detects workflow file changes after execution. Shell-level write protection depends on the enclosing sandbox or an isolated checkout.

A prompt-only handoff would leave the exact model, process status and test evidence to manual tracking. An orchestration service would duplicate native Codex routing and CLI execution for a sequential loop. A separate read-only Codex CLI session is available as a reasoning fallback when native routing is unavailable.

## Consequences and reconsideration

The workflow adds Bash and jq tooling for maintainers and depends on supported model routes, repository trust and authenticated CLI access. Live results and tooling gaps are recorded in the [rollout plan](../phases/development-workflow/PLAN.md). Recheck model selection, project discovery and permission behavior after significant CLI changes. Revisit the split if required models become unavailable or measured rework offsets the reasoning savings.
