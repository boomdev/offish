# ADR-0038 — Shared provider workspace runtime

[ADR-0039](ADR-0039-universal-providers.md) extends the shared runtime to mediated providers. Native filesystem access still requires independent OS isolation and qualification.

Phase 3 · DC-33K through DC-33M · AI-01/02, WS-02, CHG-01/02, NFR-03/04.

## Decision

Extend [ADR-0030](ADR-0030-provider-contract.md) with one Offish-owned workspace turn lifecycle and a connector for each provider. Offish determines what can run for the current operation, platform and grant. It owns workspace projection, process lifetime and cancellation, source verification, and review and publication. A platform runner enforces the filesystem and process boundary. A connector supplies account binding, model discovery, protocol and launch requirements, provider-specific prompt encoding, and normalized events and results. The runner must enforce the effective policy independently of prompt instructions and provider events.

Select a workspace route before sending content. Resolve it from the operation, instance capabilities, runner qualification and current grant. Bind it to the prepared turn and revalidate it at dispatch. Track workspace access and provider session continuity independently. A change to the account, grant or route can invalidate continuity. Advertise the effective capabilities used for the turn. Provider registration supplies driver declarations and construction through one composition point.

Preserve the deployed Linux native routes, legacy bindings and history keys. Keep the existing mediated Windows routes until each native connector and runner pairing qualifies. Failure after route selection stops the turn. Existing dedicated Review, finding discussions, transfers and PDF correction retain their current contracts.

T3 Code's [adapter interface](https://github.com/pingdotgg/t3code/blob/main/packages/provider-core/src/server/ProviderAdapter.ts) is a reference for common session and event contracts. Offish retains ownership of filesystem authorization and pre-publication review. ACP can supply a connector where it meets the same requirements.

## Consequences

The [refactoring plan](../phases/03-versioning-and-interoperability/NATIVE_HARNESSES.md#shared-provider-workspace-runtime) moves common workspace code out of the Codex module and makes route resolution capability-based. Qualify Windows through the same runtime contract. Evaluate the existing AppContainer launcher first and compare an isolated Linux worker if the Windows CLI or its helpers cannot run within the required boundary. Enable a native route by default after it passes the relevant checks. Each provider and platform pairing needs its own evidence.
