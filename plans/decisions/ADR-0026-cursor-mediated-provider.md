# ADR-0026 — Add Cursor as a second mediated provider

Status: Linux desktop native restart and edit review passed. The maintainer verified signed-in chat and edit review on Windows. Windows native resume after restart and OS-enforced CLI filesystem isolation remain open. See the [provider session plan](../phases/03-versioning-and-interoperability/AI_PROVIDER_SESSIONS.md#cursor-session-diagnostics).\
Date: 2026-12-09\
Requirements and phase: AI-01, AI-02, NFR-01, NFR-04, NFR-06 · Phase 2 provider parity\
Related decisions: [ADR-0005](ADR-0005-mediated-agent-integration.md), [ADR-0008](ADR-0008-linux-codex-pilot.md), [ADR-0011](ADR-0011-linux-codex-network.md), [ADR-0020](ADR-0020-bounded-codex-research-relay.md), [ADR-0022](ADR-0022-native-provider-sessions.md), [ADR-0025](ADR-0025-windows-port.md)

The [workspace AI access plan](../phases/03-versioning-and-interoperability/WORKSPACE_AI_ACCESS.md) supersedes per-turn text approval and enables host-mediated workspace research by default. Offish mediates workspace reads and applies proposed edits through review. The CLI has OS-enforced filesystem isolation on Linux. On Windows it runs with the user’s filesystem permissions.

[ADR-0033](ADR-0033-workspace-research.md) supersedes cumulative research quotas and file mention limits in workspace Ask and Edit.

[ADR-0037](ADR-0037-cursor-native-workspace.md) governs ordinary Linux Cursor Ask and Edit. This record governs the mediated routes.

## Context

Offish mediates Codex: the user approves a prepared excerpt, the adapter returns a structured reply, and research reads go through a host grant. Cursor's CLI does not speak the Codex app-server protocol. Its headless mode can write the working directory it is given, and its login is the installed CLI's browser flow rather than a partner OAuth client.

The maintainer asked for Cursor beside Codex, with Offish-owned browser sign-in, the same mediated authority, Linux and Windows containment, the signed-in account's model list, and a persistent session per chat.

## Decision

Add `Provider::Cursor`. A turn still prepares approved text in Offish and accepts only the Codex reply shapes: a summary, an optional replacement or new file, and an optional research capture. Offish sends selected text to the CLI and withholds workspace mounts and direct tools. On Windows the job does not enforce that boundary at the filesystem level.

### Sign-in

Offish starts the same browser login the Cursor CLI uses. It generates a PKCE verifier, opens `https://cursor.com/loginDeepControl` with that challenge, and polls `https://api2.cursor.sh/auth/poll` until the account returns an access token and a refresh token. The credential is stored separately from ChatGPT: Linux secret-service entry `cursor-account` for `org.offish.desktop`, or the Windows secret store, with the account record under the application data directory `cursor/`.

A turn writes those tokens into an `auth.json` only for the life of that turn, then deletes that file. On Linux the file is in the private home. On Windows it is created only in the private directory for that turn; the host home never receives it, and copy-back skips it. Replacing `auth.json` or the CLI permission file removes an existing symlink or directory instead of following it. A partial write or a launch failure removes the file as well. If the CLI rotates the refresh token, Offish stores the replacement only when it still matches the token that started the turn. Offish refreshes ordinary refresh tokens through `https://api2.cursor.sh/oauth/token`. It does not implement DPoP. A `session_rt_` token without a stored DPoP key asks the user to reconnect. Reconnecting as a different verified subject is refused until the current account is disconnected. A token with no subject, and the placeholder subject `cursor`, are not verified identities.

### Isolation

On Linux the CLI runs under bubblewrap with a new user, mount, PID, and IPC namespace. The child gets a shared network namespace because the CLI calls Cursor's API itself. Codex does not: its child has no network and a host relay is the only egress. The Cursor mount is read-only except for one per-chat home at `/tmp/offish`. The workspace, the user profile, and the rest of `/home` are not mounted. `/etc` is not mounted as a tree; only the resolver, host, name-service, account, timezone, and CA files the process needs are bound. Tool permissions in the private home deny Shell, Read, Write, WebFetch, and MCP. A `tool_call` event fails the turn.

The oldest accepted CLI build is `2026.12.04-3564be9`, invoked as `/usr/bin/cursor-agent` unless `OFFISH_CURSOR_BINARY` selects another executable. A turn checks `--version` and accepts builds dated on or after December 4, 2026. It recognizes both date-only and timestamped build labels. An older CLI is refused. A newer build that breaks stdin, the reply stream, model listing, or resume is fixed in Offish when that happens.

Offish parses Cursor's newline-delimited JSON while the process runs. It discards thinking and assistant deltas after inspecting the event metadata. A final `result` supplies the reply and any usage metadata. Offish rejects multiple JSON values in a reply. Each stdout line may contain up to 1 MiB and each invocation may emit up to 64 MiB total. The limits report separate errors. A complete `tool_call` frame within the line limit triggers the tool refusal even if an answer is present.

On Windows the published CLI is Node. Node checks that the drive root exists before loading, and an AppContainer cannot pass that check: Windows rejects the volume-root capability for this package, and a normal user cannot grant that read on `C:\`. The process runs as the user in a kill-on-close job. `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `TEMP`, and `TMP` point at a private directory that is deleted with the job. The environment does not include the real profile or the user `PATH`. Copy-back skips `auth.json`, reparse points, and multiply linked files. The launcher uses a selected executable directly or resolves the installed `cursor-agent.cmd` to its packaged Node entry point. Cursor does not run through a command interpreter. Codex on Windows stays in its AppContainer. This is weaker than the Linux mount namespace: the process can still open files the user can read.

### Sessions, models, and research

Each chat has its own Cursor binding under the private chat directory `cursor-bindings/<workspace>/<chat>/<generation>/<account>/`. The CLI home and the session record live in that directory. The account key is the hash of a verified account subject, so a different account gets a different home. An account without one, including a stored `cursor` placeholder, does not resume a session; that turn uses a fresh home and saves nothing. Temporary homes are created with a non-recursive exclusive create, and a request removes only a directory it created. Each generation has one worker at a time, including turns using a temporary home. The lock lives beside the generation directory so cleanup can hold it while deleting that directory. Once the tombstone is visible, the owning worker stops and a worker that has not launched exits instead of starting. Clear and Delete write the tombstone first, block competing requests in that chat, drain the generation, and then remove its files. The wait runs on the runtime's blocking pool. The close reservation ends on success, error, or unwind. Offish checks the workspace before updating the catalog and compares the expected chat generation under the same catalog lock as the update. If deletion fails, the tombstone still blocks the old generation and a later Clear or Delete can remove it. Close, reopen, and restart keep an unretired binding. A drained worker cannot recreate an eligible binding or write into the next generation. A provider-neutral ledger beside the chat catalog records the same chat, generation, and account binding, plus the local turn id before dispatch. A retired generation cannot resume. An ambiguous turn is not sent again automatically. Offish does not read or migrate an older shared `cursor-home` directory or `cursor-session.json` in the chat directory. Those files are ambiguous. Remove them locally and leave `cursor-bindings` in place:

```sh
# Linux, when XDG_DATA_HOME is unset
rm -rf ~/.local/share/org.offish.desktop/chat/cursor-home \
  ~/.local/share/org.offish.desktop/chat/cursor-session.json
```

The approval records the account, chat generation, and expected session handle in the host. A resume shows the fresh disclosures and explains that Cursor can use retained context. A fresh session lists the bounded follow-up it will receive. Offish checks the approved route again before dispatch while holding the generation lock. When an approved resume fails, Offish clears its local handle and offers a new preview. Sending that preview requires another approval. The native session fixture remains Codex-only. Cursor account commands refuse while that fixture is enabled.

The approved prompt is written to the CLI's stdin and then the pipe is closed. The qualified `2026.12.04-3564be9` CLI uses stdin only when the positional prompt is empty and stdin is not a terminal. Newer builds are expected to keep that behavior. Version and model commands do not send a prompt. Document text, chat history, and research excerpts are not process arguments. The stdin write is capped at 4 MiB, which covers the approved document, eight 48 KiB references, the message, follow-up, and research notes after JSON encoding. Credentials are written without following a link and removed after launch failure, cancellation, timeout, and success. Temporary homes used for version checks and model listing are removed as well.

`--list-models` supplies every model the signed-in account can use. The account default stays first. The text catalog does not list effort or fast settings, so those controls stay hidden. DC-25 and [ADR-0030](ADR-0030-provider-contract.md) supersede the earlier exception for stored bracket overrides. Offish drops unsupported saved options with a notice and rejects explicit requests for them. Explicit models must still appear in the signed-in account’s list before dispatch.

Research uses the existing host grant: `search` and `read`, at most six rounds, with the same final JSON as Codex. The approval copy says the turn goes to Cursor using the Cursor account.

## Alternatives and consequences

A partner OAuth client would need a client secret Offish does not have. Pasting an API key was rejected. Reusing a CLI that is already signed in on the machine would put the account outside Offish's credential store and would not match the ChatGPT connect flow.

Giving the CLI the workspace, or allowing its tools, would break the mediated boundary in ADR-0005. Sharing the network namespace is the cost of not proxying the CLI's private API. The filesystem boundary, the tool deny list, and the failure on `tool_call` are what keep that egress from becoming workspace access.

A newer CLI is used as-is. Offish ships a change only when that CLI breaks the integration. An older CLI is refused. A failed resume retires that generation before the next approved send, so the new session id is not compared with the old handle. Cancelling a Cursor turn keeps the writer lease until that CLI worker exits. It seals the resume handle and marks the generation uncertain before joining the worker, then deletes that generation’s session file. A failed marker write or a process exit before the marker is synced still does not resume the cancelled prompt. If the ledger write fails, the next prepare still does not resume it. Workspace rollback does not bump chat generations until the binding directory is removed. Rollback keeps every started drain and its lease if a later tombstone fails, and the exclusion is a record lock shared with chat creation and dispatch through the catalog commit. Effort and fast values are not discovered per model. The login matching code is not shown in the connect command.
