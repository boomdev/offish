# ADR-0026 — Add Cursor as a second mediated provider

Status: Implemented on Linux. The Windows AppContainer path is written and not yet compiled or run on Windows.\
Date: 2026-12-09\
Requirements and phase: AI-01, AI-02, NFR-01, NFR-04, NFR-06 · Phase 2 provider parity\
Related decisions: [ADR-0005](ADR-0005-mediated-agent-integration.md), [ADR-0008](ADR-0008-linux-codex-pilot.md), [ADR-0011](ADR-0011-linux-codex-network.md), [ADR-0020](ADR-0020-bounded-codex-research-relay.md), [ADR-0022](ADR-0022-native-provider-sessions.md), [ADR-0025](ADR-0025-windows-port.md)

## Context

Offish mediates Codex: the user approves a prepared excerpt, the adapter returns a structured reply, and research reads go through a host grant. Cursor's CLI does not speak the Codex app-server protocol. Its headless mode can write the working directory it is given, and its login is the installed CLI's browser flow rather than a partner OAuth client.

The maintainer asked for Cursor beside Codex, with Offish-owned browser sign-in, the same mediated authority, Linux and Windows containment, the signed-in account's model list, and a persistent session per chat.

## Decision

Add `Provider::Cursor`. A turn still prepares approved text in Offish and accepts only the Codex reply shapes: a summary, an optional replacement or new file, and an optional research capture. Cursor does not receive the workspace and does not run its own tools against it.

### Sign-in

Offish starts the same browser login the Cursor CLI uses. It generates a PKCE verifier, opens `https://cursor.com/loginDeepControl` with that challenge, and polls `https://api2.cursor.sh/auth/poll` until the account returns an access token and a refresh token. The credential is stored separately from ChatGPT: Linux secret-service entry `cursor-account` for `org.offish.desktop`, or the Windows secret store, with the account record under the application data directory `cursor/`.

Each turn writes those tokens into an `auth.json` that exists only inside the private CLI home, then deletes that file. If the CLI rotates the refresh token, Offish stores the replacement only when it still matches the token that started the turn. Offish refreshes ordinary refresh tokens through `https://api2.cursor.sh/oauth/token`. It does not implement DPoP. A `session_rt_` token without a stored DPoP key asks the user to reconnect. Reconnecting as a different subject is refused until the current account is disconnected.

### Isolation

On Linux the CLI runs under bubblewrap with a new user, mount, PID, and IPC namespace. The child gets a shared network namespace because the CLI calls Cursor's API itself. Codex does not: its child has no network and a host relay is the only egress. The Cursor mount is read-only except for one per-chat home at `/tmp/offish`. The workspace, the user profile, and the rest of `/home` are not mounted. `/etc` is not mounted as a tree; only the resolver, host, name-service, account, timezone, and CA files the process needs are bound. Tool permissions in the private home deny Shell, Read, Write, WebFetch, and MCP. A `tool_call` event fails the turn.

The accepted CLI build is `2026.12.04-3564be9`, invoked as `/usr/bin/cursor-agent` unless `OFFISH_CURSOR_BINARY` selects another executable. A turn checks that `--version` reports that build.

On Windows the same private home runs in an AppContainer with the `offishCursorCli` capability and the internet-client SID, so the container can reach the API. The CLI install is granted read-and-execute for that capability when the package identity cannot already read it. The container folder is copied back without `auth.json`. This path is not compiled or tested on the Linux development machine.

### Sessions, models, and research

Each chat stores a Cursor session id beside its private home. The next turn resumes that id and does not also replay Offish's bounded follow-up. The current document is still sent. The first turn, and one retry after a failed resume, includes the bounded follow-up so the CLI session is seeded. The native session fixture remains Codex-only. Cursor account commands refuse while that fixture is enabled.

`--list-models` supplies every model the signed-in account can use. The account default stays first. The text catalog does not list effort or fast settings, so those controls stay hidden. A choice the user has already stored is still sent as a bracket override.

Research uses the existing host grant: `search` and `read`, at most six rounds, with the same final JSON as Codex. The approval copy says the turn goes to Cursor using the Cursor account.

## Alternatives and consequences

A partner OAuth client would need a client secret Offish does not have. Pasting an API key was rejected. Reusing a CLI that is already signed in on the machine would put the account outside Offish's credential store and would not match the ChatGPT connect flow.

Giving the CLI the workspace, or allowing its tools, would break the mediated boundary in ADR-0005. Sharing the network namespace is the cost of not proxying the CLI's private API. The filesystem boundary, the tool deny list, and the failure on `tool_call` are what keep that egress from becoming workspace access.

The version pin will reject a newer CLI until Offish is updated. Windows containment still needs a Windows run before it can be claimed. Effort and fast values are not discovered per model. The login matching code is not shown in the connect command.
