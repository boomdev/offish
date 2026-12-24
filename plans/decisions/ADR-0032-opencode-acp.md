# ADR-0032 · OpenCode over ACP

Accepted for an experimental read-only adapter, 18 December 2026. AI-01, AI-02, NFR-04. Extends ADR-0005 and ADR-0030.

The user reported a successful provider switch. Evaluate OpenCode first. Defer Claude, local inference and cloud API integrations and comparisons by request.

| Capability | Installed OpenCode 2.5.1 | Offish decision |
| --- | --- | --- |
| ACP transport | Version 1 JSON-RPC over stdio | Accept strict bounded frames and matching responses only |
| Models | Session configuration offers model and mode | Discover IDs only. Availability and account ownership remain unknown |
| Sessions | Advertises load, resume, fork and additional directories | New process and session per question. No native handle reuse |
| Context | Advertises embedded context and image prompts | Supply only approved text with an explicit size limit |
| Tools | Agent may have its own tools even with no client capabilities | Empty read-only working directory, private network, no MCP servers, reject requests and tool events |
| Accounts | CLI login advertised | No credentials, account config, host home or external connections |
| Cancellation | ACP session cancellation | Signal cancellation and enforce termination at the namespace boundary |
| Portability | Tested Arch Linux package via bubblewrap | Linux experiment only. Windows requires its own isolation assessment |
| Licensing and upkeep | Installed Arch package declares MIT | User-installed binary, no redistribution or new library. Repeat probes on upgrades and check model terms separately |

The built-in model catalog is visible without login. It does not prove that a model can answer. ACP is a messaging interface and cannot enforce file permissions. Keep the Cargo feature off by default. Allow an isolated loopback model fixture for synthetic testing. Require separate qualification of account identity, mediated retrieval, network policy, cancellation, review and recovery before adding a desktop provider.

References include the [OpenCode ACP interface](https://opencode.ai/docs/cli/acp/) and [ACP protocol](https://agentclientprotocol.com/protocol/overview).

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

## Prototype boundary

Enable `acp-prototype` only for local testing. The Linux adapter uses Offish’s existing Adapter interface. It accepts a fresh Ask up to 2 KiB and at most one approved snippet up to 48 KiB. It omits snippet labels and paths, buffers at most 4 KiB of answer text and publishes an answer only after a successful end of turn. The host rejects unsupported context and edits. It limits each exchange to 30 seconds, 2 MiB of inbound data and 256 KiB per frame. Cancellation requests a stop and terminates the sandbox even if the agent remains alive.

Run from the repository root with installed OpenCode, Python and bubblewrap on Arch Linux.

```sh
cargo test --locked --offline --no-default-features --features acp-prototype --lib -- --include-ignored --skip isolated_secret_service_roundtrip --skip live_console_pending_without_browser agent::acp installed_opencode acp_refuses
```

The test-only Python endpoint runs on loopback inside the isolated network. OpenCode 2.5.1 sent the initial prompt for both title generation and answering. Before enabling network access, verify every destination including auxiliary models, control title generation and disclose any additional recipients. The prototype offers no live model, desktop selector, document search, resumption, or switching. Its test endpoint supplies deterministic text and gives no evidence about answer quality.

## Desktop integration · DC-33A through DC-33C

The requested Linux desktop integration supersedes the prototype-only restriction above. The feature flag retains isolated developer tests. The default build can launch the system OpenCode v2 CLI for an explicitly selected OpenCode Zen model. No other OpenCode integrations, plugins, CLI home, credentials database or session files are imported. The process receives only the optional OPENCODE_API_KEY from Offish's launch environment. Its hash scopes saved context. Public access has its own identity. An API key enables potentially billable models and must be rotated by restarting Offish.

Only live turns share the network, as with the Cursor CLI. This trusts the installed CLI and its routing to Zen, including any title request. It does not enforce an endpoint allowlist. Deny OpenCode tools via V2 permissions, reject tool events, mount system runtimes and TLS roots read-only and use a disposable home and empty read-only working directory. Discovery stays offline. A selected model must match the new session's effective model before sending. No silent fallback at dispatch. Never put credentials in the WebView, logs, command arguments or chat. Windows remains unqualified.

## Review, amendments and provider switching

Desktop Ask and Edit use the same bounded JSON requests, validation and proposal
conversion as the Cursor adapter. OpenCode has no native workspace grant. Each
turn starts a new ACP session, with at most four prior shareable turns and 8 KiB
of local follow-up for the same identity. Research continues inside that session.
Review batches each start fresh with the model named in the disclosure.
The host validates the result against the saved source and applies changes only
after approval. The adapter buffers the final answer and does not display internal
thoughts or native tool output.

Transfer follows ADR-0031 using the latest message provider, falling back to
the saved review provider in a review-only chat. The approved record never
contains native session handles or account identifiers. The destination model
and provider identities remain bound to the preview.

Run the DC-33 test command above with the additional filters
`opencode_document opencode_amendment provider_transfer` to cover the desktop
integration. The installed CLI test uses a local model fixture. Desktop network
availability and model quality depend on the chosen Zen service.

## Console sign-in · DC-33D

Supersedes ambient API-key and anonymous startup from DC-33A. Use the same
[device flow as OpenCode 2.5.1](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/core/src/plugin/provider/opencode.ts)
and its fixed [Console base URL](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/core/src/console-access.ts).
The Rust host initiates browser authorization and polls at the server interval.
Only a short user code and local attempt number cross IPC. Verify the account
and organization against Console, reject ambiguous organizations and require
disconnect before replacing an identity. A dedicated Linux Secret Service
entry stores account material. Serialize renewal and replacement with the
private directory lock. The user must deliberately opt in to anonymous
models on each application launch.

## Console sessions · DC-33E

The OpenCode 2.5.1 [credential format](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/schema/src/credential.ts)
and [CLI import](https://github.com/anomalyco/opencode/blob/v2.5.1/packages/cli/src/commands/handlers/auth/import.ts)
allow a disposable ACP process to use one Console access token. Import one
active device credential over a private pipe inside the sandbox. Never pass
tokens in arguments or environment variables. The placeholder refresh field
cannot renew the session. Offish retains renewal authority in the OS secret
store and renews early enough to cover the bounded turn. Stop on failure.

Authenticated discovery can contact Console to resolve account settings
and model policy. Anonymous discovery stays offline. A local digest of the
Console user ID and organization ID binds review, history and transfer.
Recheck the identity at worker startup and before each prompt. Rotation
keeps the identity stable. Switching organization or disconnecting prevents
subsequent prompts under the former binding. An already sent request cannot
be recalled by deleting the local credential.

The live pending test requests a short-lived device challenge and checks the
initial pending state without launching the browser. Run the separate secret
storage test only in a disposable keyring with OFFISH_TEST_KEYRING=isolated.
