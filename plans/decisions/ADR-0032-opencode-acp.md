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
