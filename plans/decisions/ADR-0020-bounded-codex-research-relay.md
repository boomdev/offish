# ADR-0020 — Bound sequential Responses requests to one research turn

[ADR-0039](ADR-0039-universal-providers.md) keeps this relay and changes how mediated Windows Codex reaches it. The user Job provides process cleanup. It cannot enforce exclusive network access.

Status: Relay implementation verified for P3-13b2a. Research grant integration remains P3-13b2b.  
Date: 2026-12-01  
Requirements: AI-01, AI-02, NFR-04, NFR-06 · P3-T11b

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

## Context

The [pinned transport proof](../phases/03-versioning-and-interoperability/CHAT_FOLLOW_UP.md#p3-13b--agent-directed-workspace-research)
ran Codex 0.172.0 with synthetic Responses. It needed three requests to
complete two host tool calls. Either one-connection limit stopped
continuation. Workspace research requires a bounded continuation of the
same approved turn.

## Decision

Extend the existing launcher and host relay to accept sequential
connections. Keep one connection for ordinary turns. A research turn may
use up to six requests, including the initial request, and five tool
replies. Each request remains limited to 1 MiB with at most 16 KiB of
headers. Limit combined request bodies to 3 MiB. Both layers share the
same host-selected request count. One monotonic deadline bounds the
approved turn and its uploads. Denied, malformed, or exhausted requests
end the relay. Offish does not retry them.

Retain the fixed HTTPS Responses endpoint, host-owned authentication and
headers, TLS checks, disabled redirects and retries, private socket,
hard filesystem and network isolation, and cancellation cleanup.
Accept only one bounded POST per connection. Keep bodies in memory and
exclude raw data and credentials from diagnostics. Cancel or expire the
active request and reap its processes before teardown.

The transport and scope are separate controls. P3-13b2a builds and tests
the relay while all application turns stay on the one-request policy.
P3-13b2b may select the research policy only after the user approves a
turn-scoped read grant. The relay adds no workspace access. Keep the
existing server RPC restrictions until that grant's tool handler is ready.

## Alternatives and consequences

Replaying context from a new ephemeral thread after each tool request
would preserve the one-request transport but replace the continuation
proven on the pinned runtime. A general proxy would enlarge the allowed
network surface. The bounded extension retains the single endpoint and
shares the existing isolation and cleanup paths.

This supersedes only the one-connection constraint of
[ADR-0011](ADR-0011-linux-codex-network.md) for approved research turns.
[ADR-0019](ADR-0019-workspace-agent-research.md) governs information
disclosure. Verify the production path with the pinned runtime and
synthetic data before enabling research. Revisit the limits with measured
multi-source tasks or if the provider transport changes.

[ADR-0022](ADR-0022-native-provider-sessions.md) calls for host-selected
budgets by operation type. The current caps remain in force until a
measured and approved change qualifies.
