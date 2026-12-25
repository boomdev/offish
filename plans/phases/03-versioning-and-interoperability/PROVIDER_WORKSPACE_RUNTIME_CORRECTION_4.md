# Cursor correction 4 · Complete the connector dispatch boundary

Continue the original [DC-33K/DC-33L handoff](PROVIDER_WORKSPACE_RUNTIME_HANDOFF.md) under [ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md). Preserve the revised account pinning, unsigned Codex fixture approval, shared native workspace lifecycle and single worker drain. Metrics task `1973326a-2369-4431-b1f0-621db76d2619`, package `provider-workspace-runtime`. Review baseline is `9ffa720` plus the current working tree.

## Remaining acceptance blocker

**Protocol state still passes field by field through the host adapter contract.** [The dispatch hooks](../../../apps/desktop/src/agent/connector.rs#L134) now perform connector-specific resume validation and session setup. Their [return type](../../../apps/desktop/src/agent/connector.rs#L161) still exposes Cursor approval, Cursor place, Codex session and state directory, and separate Codex and Cursor attachment vectors. [Conversation](../../../apps/desktop/src/agent.rs#L1969) unpacks them into [the shared provider context](../../../apps/desktop/src/agent.rs#L538). It also chooses the inline byte budget with [a provider switch](../../../apps/desktop/src/agent.rs#L1797). A real connector with its own session payload or attachment limit would still require host changes. This is the remaining part of [correction 3, item 3](PROVIDER_WORKSPACE_RUNTIME_CORRECTION_3.md#blocking-findings).

Complete this boundary in a focused change. Use one common host request with eligible context, the effective route, the grant and generic attachment data. Let the registered connector choose its attachment budget and attach protocol-specific session state internally. For example, return a prepared dispatch object that closes over connector-specific data and starts from the common host request. Keep after-turn session bookkeeping behind a connector-owned hook or handle where needed. Keep the existing persisted driver enum, history key bytes and stable public request and event fields. The host still owns authorization, leases, review and publication. Preserve placement of resume checks under the lease and preserve existing cancellation retirement ordering.

Extend the registered fixture so it supplies its own private per-turn state and attachment budget through the same production connector contract. Assert that preparation, start and cleanup see that state through the connector. The fixture should require no new provider-specific fields in Conversation or the shared turn input.

## Tighten the account regression while exercising the boundary

[The OpenCode same-account case](../../../apps/desktop/src/agent/connector.rs#L1251) omits its required model and checks only that approval returned a message. The [adapter](../../../apps/desktop/src/agent/acp.rs#L588) immediately returns a failure event for that model selection. Use a valid synthetic model and inject the account source and transport beneath the real adapter so no real credential lookup or network request is needed. Observe a successful same-account synthetic turn, then verify the changed-account case starts no transport and leaves the old context undisclosed. Retain the unsigned fixture approval test.

## Verification

Run the original handoff checks and the fixture with connector-owned state. Preserve both native Linux providers and current mediated and dedicated behavior. Windows native qualification remains DC-33M.

Independent Linux review of this revision passed 306 Rust unit tests, 11 Markdown tests, 25 workspace tests and all 17 frontend test files. The focused suites passed two native Cursor and three native Codex tests. The desktop check, desktop build and frontend bundle passed. The unsigned Codex fixture approval and changed-account rejection passed. Acceptance remains pending on the dispatch boundary and the stronger same-account assertion above.
