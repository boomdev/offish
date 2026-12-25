# Cursor handoff · Shared provider workspace runtime

The maintainer assigns Cursor implementation and validation of DC-33K and DC-33L in that order. This assignment applies to this work package. Codex retains independent review and acceptance. Read the root [AGENTS.md](../../../AGENTS.md), the [Cursor executor rule](../../../.cursor/rules/executor.mdc), [ADR-0030](../../decisions/ADR-0030-provider-contract.md), [ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md), and the [refactoring plan](NATIVE_HARNESSES.md#shared-provider-workspace-runtime). Requirements AI-01/02, WS-02, CHG-01/02, NFR-03/04.

Metrics task `1973326a-2369-4431-b1f0-621db76d2619`, package `provider-workspace-runtime`. Baseline HEAD is `4a80855543968d9d1d2aa3e2e25c55e5724009e0`. At handoff the index is clean. The worktree has planning edits in `plans/MASTER_PLAN.md`, `plans/README.md`, ADR-0030, and the Phase 3 collaboration and native harness plans. ADR-0038 is untracked. This handoff is an additional untracked file. Keep those changes and any later maintainer edits. Leave the implementation as a working-tree diff for review.

## Objective

Give Offish one host-owned workspace turn lifecycle and one connector contract. An additional provider should enter through connector registration and declared capabilities. Its protocol, authentication, and model catalog belong to the connector. Offish continues to own workspace scope, isolated execution, exact evidence, and reviewed publication.

The observable baseline is native Codex and Cursor Ask and Edit on Linux, and the existing mediated Windows routes. DC-33M covers Windows native qualification in a separate package. Existing OpenCode, dedicated Review, finding discussions, transfers, PDF correction, Offline and fixture paths retain their existing behavior.

## DC-33K · Extract workspace ownership

- Move the shared task input, native result, quote verification, settled diff handling, and workspace review out of `agent/codex/pilot.rs` and `agent/codex/pilot/review.rs`. Put host-owned behavior under a provider-neutral agent module. Redirect the conversation and both providers to that module. Reuse `workspace/research/projection.rs` and the existing review and publication primitives.
- Share the turn sequence for opening the filtered snapshot, supervising grant liveness and exclusion changes, stopping and draining workers, checking final bytes against the saved baseline, and cleaning up. Keep cleanup tied to the host lifetime. Keep snapshot and review state private. A provider answer or tool event is insufficient to prove what changed. Compute the diff after every writer has stopped.
- Keep Codex's App Server schema, relay, command isolation and event decoder with Codex. Keep Cursor's CLI arguments, memory-only credential setup, tool policy and stream parsing with Cursor. Preserve the metadata-bearing Cursor tool envelope fixed in DC-33J. Keep Linux enforcement in place, including the read-only Ask view, the private Edit view, and the provider-specific credential and network boundaries.
- Complete and validate this extraction before changing route selection. At the checkpoint, shared code and Cursor have no dependency on Codex's workspace implementation. A Codex-specific transport dependency remains within the Codex connector.

## DC-33L · Centralize routing and dispatch

- Select the workspace route in one host policy using the operation, registered connector capabilities, account, grant and qualified runner. Replace the model-settings `workspace_tools` switch and duplicated platform/provider tests used for the same decision. Carry the resolved route on the prepared turn, revalidate it before dispatch, and use the same policy for the disclosed route and advertised workspace capabilities. Keep potential capabilities distinct from those effective for the request.
- Centralize connector registration and construction. Keep connector-specific approval, account binding, resume validation, replies and worker control behind the common contract. Replace the Cursor-specific worker hook at the host boundary with common turn control. Preserve the lease until shutdown and cleanup finish. The connector handles provider-specific session retirement and credential rotation under the existing ordering rules.
- Keep the workspace route distinct from provider session continuity. The existing `Route::native` flag represents continuity, including the mediated Cursor resume path. Preserve deployed route keys and history eligibility, opaque handles and legacy migrations, account/root/chat-generation isolation, consented transfer behavior and the turn-only treatment of unverified Cursor identities. Preserve existing wire fields and stored chat data. Keep any necessary compatibility mapping close to the route or binding code.
- A native setup or dispatch failure ends that send with an explicit error. The resolver can select an existing mediated route where policy qualifies it before preparation. Cancellation, changed scope and account changes invalidate affected work. Each send remains single-dispatch, and edits reach saved files only through the existing review actions.
- Exercise a test connector registered with only its declarations and implementation. It must traverse preparation, dispatch, normalized events and review without any provider-specific edits to conversation, route policy, composer or review. Keep the existing provider discriminators for persisted and IPC compatibility where needed.

## Assigned paths

| Responsibility | Paths |
| --- | --- |
| Common turn types, policy and registration | `apps/desktop/src/agent.rs`, `apps/desktop/src/agent/provider.rs` and new provider-neutral modules under `apps/desktop/src/agent/` |
| Connector integration and affected fixtures | `apps/desktop/src/agent/codex.rs`, `apps/desktop/src/agent/codex/pilot*`, `apps/desktop/src/agent/cursor.rs`, `apps/desktop/src/agent/cursor/workspace*` and affected agent tests. Touch `acp.rs` or `main.rs` only where needed to fit the common contract. |
| Workspace and persisted compatibility | `apps/desktop/src/workspace/research/projection.rs` and `apps/desktop/src/workspace/context/history.rs` where needed. Keep storage format and review semantics compatible. |

Preserve product behavior and visible controls. Use the existing runtimes and dependencies. Windows sandbox design and rollout, provider expansion, ACP redesign, and signed-in testing are outside this assignment. Keep durable plan edits with Codex acceptance. Report a blocker if the refactor requires a policy or persisted-format change.

## Acceptance and validation

- Run Ask and Edit through the existing offline native fixtures for both providers. Check a late-clause citation, read-only Ask, selected-range and front-matter protection, creation, and grouped review. Observe the saved workspace before and after Accept or Reject. Exercise a stale source or destination, revoked scope, disallowed tools, cancellation while a worker is alive, and invalid or failed results. Keep permission checks independent of progress parsing.
- Test the route matrix across current providers, Linux and Windows policy, available and unqualified runners, Ask and Edit, and dedicated workflows. Verify same-account follow-up and disallow cross-account or cross-route reuse, including legacy history and consented transfers. Test invalidation between preparation and send, lease retention, and failure after native dispatch. Include the registration-only fixture connector.
- Run the commands below from the repository root. Native fixtures require bubblewrap and the local provider runtimes. If the nested sandbox or a runtime is unavailable, record the exact blocker and run the remaining checks. Use synthetic data for all validation.

```sh
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
node --test apps/desktop/tests/*.test.mjs
cargo fmt --all --check
cargo test --locked --no-default-features -- --test-threads=1
cargo test --locked --no-default-features native_cursor_ -- --ignored
cargo test --locked --no-default-features agent::codex::pilot::tests:: -- --ignored
cargo check --locked
cargo build --locked
git diff --check
```

If refactoring moves the Codex tests, use their new exact module filter and confirm the same tests ran. Report the two checkpoints, changed paths, actual checks and results, any relocated tests, and remaining gaps. Keep user documents, credentials and raw provider frames out of the report.
