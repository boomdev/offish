# Persistent AI provider sessions

Architecture approved for prototyping · Rollout pending  
Requirements · AI-01, AI-02, WS-03, CHG-01, NFR-04, NFR-05, NFR-06  
[Phase 3](PLAN.md) · [Chat follow-up](CHAT_FOLLOW_UP.md) · [Current chat retention decision](../../decisions/ADR-0021-private-chat-tabs-and-follow-up.md)

## Current behavior and provider capabilities

P3-16 persists Offish chat IDs, tabs and visible transcripts locally. The Codex
adapter starts a fresh contained, ephemeral App Server thread for every
approved turn. Offish sends up to four eligible completed exchanges, within
8 KiB, as approved follow-up text. Saving an Offish chat therefore preserves
its transcript across restarts, while its usable conversation history can
drop earlier facts, user decisions and rationale. Review and workspace
authority already live in Offish. Closing a tab preserves its chat. Deletion
removes the Offish transcript and does not undo applied document changes.
[ADR-0021](../../decisions/ADR-0021-private-chat-tabs-and-follow-up.md)

Offish currently pins Codex 0.172.0. The official latest release resolved to
0.174.0 on the review date. Both binaries advertise persistent
`thread/start`, `thread/resume`, `thread/read`, `thread/turns/list`,
`thread/delete`, `thread/compact/start` and `thread/tokenUsage/updated`
in their generated App Server schemas. Persistent threads have a
provider-managed local rollout. A fresh process can resume the same ID with
its state available. Resume can omit turns from its RPC response, which
keeps thread loading separate from history display. Compaction is
asynchronous. Observe its completion through turn and item notifications.
Usage notifications expose last and total input, cached input, output and
reasoning token counts with a thread and turn ID. Persisted dynamic tools
can be restored on resume. Offish must enforce its own tool authority on
every invocation. Archive and local deletion have different meanings.
App Server deletion does not establish upstream data erasure.
[Official release](https://github.com/openai/codex/releases/tag/rust-v0.174.0) ·
[App Server lifecycle, compaction and events](https://learn.chatgpt.com/docs/app-server)

## Benchmark evidence

Run [the offline comparison](benchmark-codex-sessions.py) from a checkout
with the existing Linux fixture prerequisites. Pass `--binary` to test a
different real Codex binary. Each arm ran 14 turns with the same model
configuration, scripted responses and one request per turn. Both arms
restarted App Server between every turn. The baseline reproduces Offish's
bounded replay with a synthetic turn envelope. The native arm adds a
disposable per-chat Codex state directory to the contained fixture. The
benchmark uses the production launcher with a local Responses fixture.
No user data or account access is involved.

| Codex | Arm | Early fact and rejection in turn 14 input | Old and current document revision in turn 14 input | Median request body | Median first delta | Median end-to-end |
| --- | --- | --- | --- | ---: | ---: | ---: |
| 0.172.0 | Bounded replay | Neither | Current only | 31,896 bytes | 20.0 ms | 82.6 ms |
| 0.172.0 | Native resume | Both | Both | 34,144 bytes | 26.0 ms | 80.3 ms |
| 0.174.0 | Bounded replay | Neither | Current only | 30,929 bytes | 15.9 ms | 74.4 ms |
| 0.174.0 | Native resume | Both | Both | 33,177 bytes | 21.2 ms | 69.6 ms |

First delta is measured from `turn/start` to the first non-empty answer
delta. End-to-end includes per-turn process start, thread setup and turn
completion. The table shows one localhost run per binary. The fixture
checks which facts reached the model-facing request.
It cannot measure whether a live model will honor a rejection, prefer the
current revision or retain information after compaction. In this fixture,
native resumption included more request bytes. A persistent App Server
thread does not imply server-side prompt retention or cache savings.

Native resumption worked after process restart on both versions.
An independent chat received none of the first chat's markers, and each
state directory refused the other's thread ID. Local
`thread/delete` succeeded and subsequent resume failed. The fixture
emitted 400 input, 120 cached input and 50 output tokens per response.
All 14 turns in each arm surfaced usage notifications. Those counts
validate telemetry plumbing and are synthetic. Live token consumption,
answer quality, time to first token and total provider latency remain
unmeasured. Three pinned transport tests and the existing chat replay
isolation and workspace sandbox tests also passed. Those regressions
cover the current runtime. The production persistent path still needs
its own permission and recovery verification.

## Approved direction and planned design

### One active native session per Offish chat

Each chat has at most one active provider session bound to its workspace,
chat ID, provider, account and generation. Offish stores opaque handles and
uses a single writer per native session. Closing and reopening a tab
preserves the binding. Generation checks discard late events after reset,
switch or deletion.

The provider manages conversational context for inference, including
earlier exchanges, explanations, task discussion and native compaction.
Offish remains the source of truth for the visible transcript, working
state, permissions and document integrity. Start with a provider-neutral
contract for start, resume, turn streaming and cancellation. Add
reconciliation, cleanup, compaction and usage capability distinctions as
the Codex adapter or fallback needs them. Keep App Server thread IDs, rollout
paths and RPC details inside the adapter. Reuse approval-aware Offish
reconstruction for unsupported providers, provider switches and unavailable
sessions. Indicate when a chat resumes with limited context. Use the existing
bounded replay after eligibility checks. Defer custom conversation
summarization, semantic retrieval, vector storage and general-purpose memory.

### Resource authorization and change approval

A read grant defines which named resources and read operations Offish may
expose, for how long and to which provider account. Select the least broad
scope that matches the user's intent.

| Scope | Lifetime and boundary | Default or deliberate choice |
| --- | --- | --- |
| Turn | Ends when the current request completes, is cancelled or is interrupted. | Default for first-time references, selected text, unsaved captures and broad research. Opening, selecting or focusing a file confers no grant. |
| Session | Bound to this Offish chat session and provider account. Survives tab closure, application restart and recovery of the same session until revoked. A deliberate reset ends it. | Offer for documents or named folders the user expects to revisit in this chat. Require an explicit selection of this scope. |
| Workspace | Persists across chats and restarts in this workspace for explicitly named files or folders and the authorized provider account. | Explicit choice only. An entire workspace root requires the user to select it deliberately. |

Use the existing attachment, research and approval surfaces to show and
choose scope. Display the effective scope, resource and audience where the
user is about to send, with an accessible way to inspect, narrow, expand or
revoke grants through chat or workspace settings. Reuse valid grants
without asking for the same access again. The existing interaction can
still review a new disclosure or approve a proposed change. Use inline
controls and keyboard access. Scope changes should not require a separate
modal.

Bind durable grants to the workspace and canonical resource or folder
scope, permitted read operation, provider/account, and chat session for
session grants. Recheck path containment, exclusions and resource identity
at read time, including alias and symlink handling. Deny a resource explicitly
excluded by the user even if a broader grant otherwise covers it. Fail
closed on a changed workspace root or ambiguous identity. A provider or
account switch does not inherit authority for the previous audience.
Intersect valid grants with the current turn's task and resource scope.
Granting a folder does not automatically attach its contents to every prompt.
Separate read operations from edit targeting and proposal authorization.
A read grant never lets the provider write or accept a change. Offish
continues to own the diff, explicit acceptance and commit-time validation.

Revocation takes effect for future reads and disclosures immediately.
Invalidate queued outbound data relying on the grant and cancel an active
operation when it can no longer run within the remaining scope. Clearly
distinguish data already sent from future access. Revocation does not erase
past disclosures. Offer **Reset provider context** when the user wants a
fresh session. If retention authorization is withdrawn, retire the affected
binding before dispatching another turn that could reuse the data. A reset
cannot recall information already received upstream.

### Authoritative working state and event delivery

Maintain a lightweight structured view of the current application state
using Offish's existing sources of truth and minimal durable metadata.
Record active document references and their current saved revisions,
proposal IDs and states (pending, accepted, rejected, superseded) with an
explicit applied outcome, current user decisions and constraints with
supersession links, and effective read, disclosure and retention policies.
Historical model replies never set any of those fields.

Derive a deterministic, bounded projection on every relevant turn. Use
the selected or referenced documents, active proposal IDs, and explicit
chat-level and document-level decisions in scope. Include the latest
effective decisions, unresolved review state, and revision invalidation
markers for historical snapshots. Filter paths, metadata and content
through current disclosure and retention policy. Send only provider-safe
facts. If necessary facts cannot fit or cannot be disclosed, narrow the
operation or request the missing authorization. An unrelated turn should
carry no unrelated working-state metadata. Resolve documents and decisions
by their application identifiers, without semantic search.

Deliver pending changes as ordered, idempotent application events alongside
that projection. Separate both from user prose and historical documents.
Include event and proposal IDs, real applied outcome, and permitted prior
and current revisions. Advance the per-binding event watermark only after
reconciling delivery. The projection independently restates relevant current
facts after restart, recovery or compaction even if the corresponding events
were acknowledged earlier. Current Offish state takes precedence over
historical context. Superseded decisions never become active again.
A rejected proposal cannot be applied, and an old snapshot is historical.
If current text is needed, read it under a valid grant or show the inline
authorization action.

Validate proposal scope and revision before review and again before write.
Recheck bindings and any changed policy before dispatching or disclosing
data, and validate pending proposal and revision state at acceptance. A
recovered, duplicate or late result cannot apply a change on the user's behalf.

### Containment, retention and provenance

For Codex, give each binding its own Offish-owned private provider state
directory. Mount only that directory as provider state, with no Offish chat
store, workspace, user Codex home or other session's state exposed. Keep
credentials and egress in the host. A persisted dynamic tool definition
conveys no authority. Validate account, workspace, binding generation, turn,
operation and path against Offish policy for each invocation. Maintain
existing sandbox rules, restricted endpoints and cancellation behavior.
Verify permissions, cleanup, and behavior on shared or unsupported storage
before enabling real workspaces. Use only synthetic documents in controlled
workspaces with the prototype switch until security and retention qualify.

Track read permission independently of permission for approved material
to persist in provider session history. Default document-derived material
to turn-only disclosure unless the user explicitly permits persistent
context for that material. Collect that choice inline at attachment or
grant time, separately from grant lifetime. Reuse a still-valid retention
choice within its resource and audience boundaries. Disclose that local
Offish history, native provider session state and upstream provider data
have different retention and deletion guarantees. When the user needs
turn-only handling, continue under contained ephemeral execution if the
provider cannot exclude the material from native state. Turn-only handling
limits Offish's session reuse and does not change upstream retention.
Resume the native session on a later eligible turn. Explain this mode in
the chat. An
ephemeral result cannot automatically flow back into a native turn.

Store lightweight provenance and eligibility metadata beside artifacts
Offish already stores. Track source capture or resource/revision IDs,
derived artifact IDs where known, provider audience, session generation,
and explicit retention eligibility. A conservative dependency set per
turn is sufficient initially. Inherit restrictions from inputs, authorized
source reads and any retained native context that could influence the turn.
If the origin of a reply, user quotation, generated proposal, summary or
application event cannot be bounded more precisely, inherit the broader set or
mark the artifact unknown. Treat legacy items without adequate provenance
as unknown. Do not rely on quote detection, redaction heuristics or model
self-report to establish eligibility. Apply the same rules to event
payloads, working-state text and material prepared for reconstruction.

Filter automatic reconstruction against source restrictions, current
retention policy, provider audience and the session reset boundary.
Exclude restricted and unknown artifacts by default. Where policy permits,
let the user review and explicitly authorize the exact excluded item for
inclusion through the existing context preview. A restored reference or
retained transcript entry is insufficient authorization by itself. A
forgetting reset adds a durable context boundary and never seeds the new
session with pre-reset material automatically, including derivative
artifacts and free-text constraints. Keep visible history local where
permitted. Reissue only currently applicable, eligible working state,
such as a proposal's status without its sensitive body. The user can
explicitly reattach allowed material as new context. Compaction is a
provider context operation and offers no selective erasure guarantee.
[Current research grants](../../decisions/ADR-0019-workspace-agent-research.md)

### Host transport and execution budgets

Use a host-selected policy per provider capability and authorized operation
type. Resolve request count, per-request and aggregate bytes, execution
duration and permitted endpoints before starting. Include operation kinds
for ordinary turns, authorized research, maintenance such as compaction,
and explicitly authorized agentic workflows as actual requirements arise.
Treat tool-response and disk-read bounds as separate policies. An agent's
request for more work never enlarges either budget. Enforce the applicable
limits in the host and existing transport layers, with a monotonic deadline,
cancellation and actionable budget exhaustion. Keep limits separate from
the provider-neutral session contract.

Start with the existing ordinary and research limits of one and six
requests respectively, 1 MiB per request, 3 MiB aggregate and the shared
turn deadline. The offline restart probe demonstrated native continuation
within the ordinary one-request fixture. It did not qualify compaction.
Measure approved automatic and explicit compaction with the pinned
runtime, recording endpoint, request count, body size, duration and
cancellation. Give a maintenance exchange a separate bounded policy only
if the operation is authorized and measured evidence requires it. Count
automatic compaction exchanges against the active authorization and the
applicable budgets. A separate profile cannot become ambient egress or an
escape from the turn deadline. Keep the existing fixed endpoint and
transport controls until a validated decision approves a narrower
operation-specific change. If a necessary operation exceeds policy,
stop with a clear recovery option. Document every changed value and
failure behavior before rollout.
[Current relay decision](../../decisions/ADR-0020-bounded-codex-research-relay.md)

### Migration, resumption and cleanup

Version the local catalog additively. Keep existing chat IDs, tab order and
visible transcripts. Acquire a binding on the next authorized send after
migration. Apply the provenance rules above to any one-time seed. Historical
turn grants do not become durable grants. Do not seed old tool results or
captured text. A switch of provider or account retires the old binding and
starts a new one with separately authorized context for the new audience.
Missing or expired sessions use eligible reconstruction and show the
continuity change. Restart of an unchanged chat session preserves valid
session grants.

Persist an intent before dispatch with local turn ID, binding generation
and context version. Persist the provider turn ID when known. After a
restart, reconcile the original result at most once against the local
turn and authoritative working state. If correlation is ambiguous, mark
the operation interrupted and offer an explicit retry. Cancel and retire
the old generation when appropriate. A reset starts a new binding when
needed and applies the context boundary above.

Deletion writes a local tombstone before cancelling and draining the active
turn and removing the transcript, its session grants and provider-owned
local state. Retry failed cleanup after restart and keep the affected chat
unavailable. Qualify upstream deletion only where a provider documents and
demonstrates its scope. Applied edits and checkpoints remain in the
workspace. Keep rollback available through the feature switch and verify
catalog downgrade and fallback behavior before default rollout.

Cursor's adapter uses a per-chat CLI home and session handle bound to the workspace, chat generation, and account. A placeholder or missing subject uses a temporary home under the same generation lock as persistent sends. Clear and Delete tombstone the generation, block competing requests in that chat, and drain before removing provider files on a blocking thread. The catalog checks the expected generation within the same locked update as Clear or Delete. Linux regressions cover stale retirement, an independent turn-only worker, and releasing the local reservation after a failure or unwind. The locked Linux build, 187 headless Rust tests, four desktop tests, and 80 editor tests passed for this correction. On 2026-12-11 the maintainer sent a question from an open Linux chat to the signed-in Cursor account and received an answer. See the Windows desktop evidence and containment limitation under session diagnostics. The adapter ignores the legacy shared Cursor state. See [ADR-0026](../../decisions/ADR-0026-cursor-mediated-provider.md) for cleanup and transport details.

## Delivery sequence and acceptance

| Slice | Work | Acceptance |
| --- | --- | --- |
| 1 · Minimal native session prototype | Define the small provider-neutral contract. Implement Codex start, resume, streaming and cancellation under a feature switch. Set up dedicated provider state and preserve the existing sandbox, turn grants, review and retention boundaries. Use controlled synthetic workspaces and explicitly authorize the synthetic material that can persist. | A real Offish chat continues across a full application restart. The worker cannot see another chat's state or the workspace directly. Existing grant, cancellation and write containment checks pass. The switch leaves the existing route available. The prototype cannot enable native persistence for real workspaces. |
| 2 · Validate the editing experience | Run short ordinary and realistic long editing conversations. Exercise restart, accepted and rejected edits, revision changes, and working-state projection before and after automatic and explicit compaction. Prototype all three grant scopes and in-place controls in the controlled workspaces. Measure authorization friction, actual latency, tokens and caching using the paired benchmark below. | The functional benchmark and user workflow checks pass. Record any compaction or transport changes with evidence, provenance gaps and measured trade-offs before expanding scope. |
| 3 · Production hardening | Complete lifecycle capabilities and catalog migration. Harden cancellation, deletion, reset, interrupted-turn recovery, account/provider switching, retention controls, and fallback eligibility. Fault-inject sends and cleanup, exercise security boundaries and verify rollback. | Legacy chats remain visible, writes and recovery are idempotent, grants and retention policies are enforced on every path, and production isolation, revocation, reconstruction and restart gates pass. Real workspaces stay off the prototype route until qualified. |
| 4 · Default rollout | Enable native persistence by default only for qualified providers, retaining eligible reconstruction as fallback. Publish the evidence, user-facing retention guarantees and approved policy changes. | All release gates pass. The maintainer verifies reopening, migration, switching, offline recovery, deletion and fallback on Omarchy. Rollback preserves local chats and documents and cannot resume retired bindings. |

This work follows P3-16 and can proceed independently of import/export.
The first Slice 3 increment binds Cursor's approval to one account and session
route. The preview distinguishes native resumption from a fresh session with
bounded follow-up. A failed resume requires a separate context preview and
approval before any history can be replayed. The Linux synthetic CLI test
observed one prompt invocation for the failed resume, with no history field.
Preparing the retry sent no prompt, and the approved fresh request sent the
exact history displayed in its preview. The editor test exercises both
previews and the explicit retry action.

The host session ledger is stored in the private chat catalog, outside
workspace folders. A leftover `provider-sessions-<workspace>.json` is read
only while the catalog has no ledger of its own, then removed after the
catalog replace. One replace commits the chats and the ledger together. The
ledger records binding identity (chat, generation, provider, account hash,
and workspace roots), lifecycle, an opaque handle, and a dispatch intent
bound to the local turn id. A handle is stored only for that turn and that
identity. A failed Cursor resume retires the old generation in the same
write as the failed turn. The next approved send uses a new generation and
can accept a different session id. The old handle cannot resume.
Restart of an unchanged binding stays resumable. A dispatch intent whose
owner has exited becomes ambiguous: the local turn stays interrupted and
unshareable, and that turn id cannot be dispatched again. A later send uses
a new id. A turn still owned by a live process is left alone. A second
process cannot mark it interrupted or start another turn in that chat.
The lease is the canonical lease-file path plus a POSIX record lock held
until that descriptor closes. Same-process turns are excluded by the
in-memory claim, because a second descriptor in this process would replace
the record lock. Closing the descriptor releases the lock even if a forked
child still has a copy of it. Account, provider, and root changes retire
the previous binding through the existing generation boundary. Cancelling
a turn keeps that chat’s writer lease until the provider worker has exited.
The wait runs off the UI thread, including when a later drain fails to
start or finish and when the drain is dropped. The cancelled turn is not
shareable, and its id cannot be dispatched again. A late result cannot
start or alter another turn. A cancelled native session is uncertain: the
provider may already have incorporated the prompt. Offish clears that
handle, bumps the binding generation, and does not resume it. Cancelling
a Cursor turn seals the ledger and writes the uncertain marker before the
worker is joined. The seal clears that generation’s resume handle, so a
restart or a failed marker write still cannot pass `--resume`. After the
worker exits, Offish deletes the session file and rewrites the marker, then
bumps the generation. The cancelled prompt is not copied into the fresh
prompt. A marker that cannot be created or synced still leaves the turn
unresumable. Cleanup retries retirement after a failed delete. A later
successful turn can resume the session it saved. An interrupted Cursor
turn is treated the same way on the next prepare: an ambiguous dispatch
drops the resume handle instead of continuing the provider session. A follow-up
starts a fresh session and does not replay the cancelled prompt. The chat
stays available. An interrupted native failure that is not a cancellation
still leaves the binding blocked until an explicit retry. Rollback is a
desktop command and an exclusive workspace operation. The guard and chat
creation, deletion, clear, and dispatch share one critical section through
the catalog commit. Same-process exclusion is the in-memory claim. Other
processes see a POSIX record lock on the rollback file. A chat creation
that already passed its availability check still fails while rollback holds
the section. Every started drain is waited, and its lease is kept, if a
later tombstone or cleanup fails. Rollback removes the current Cursor
generation and only then bumps every chat generation. A removal failure
leaves the ledger unchanged so a retry can remove the binding and then bump.
It keeps visible messages and clears shareable replay. Clear and
Delete seal that chat’s bindings and do not remove another chat’s state.
Retired bindings are not reactivated at the same identity. Ambiguous turn
ids and retired bindings older than the chat generation are compacted.
Unresolved dispatched intents are kept. Ordinary and grouped review
decisions are stored on the originating chat, at most eight per chat, and
projected on that chat’s next provider turn as `offish_working_state`.
A decision is keyed by the chat, the proposal, and the selected hunk ids,
so a mixed accept and reject both remain. Accepting one hunk records that
hunk, the saved revision, and the remaining proposal. A later hunk is
applied on its own. Retrying the current head still requires the hunk set,
the saved bytes, and the revision hash to agree, and does not apply the
edit again. An earlier accepted hunk stays recoverable after a later hunk
is head: its saved revision is the next checkpoint’s before-revision on
that chain. A pending journal, or a document that no longer matches the
head, is not reported as accepted. An external edit is a conflict, not a
successful retry. Switching chats does not move a decision. Decisions do
not include document text and do not grant permission to apply a change.
A conflict or rejection does not write the workspace file. The recovery
record is `review-recovery-<workspace>.json` in the chat directory and
stores the workspace id. The old shared `review-recovery.json` is adopted
only when one numeric catalog proves the owner; with more than one catalog
it stays on disk and is not projected. A decision for another workspace is
not applied. Offish writes the intent and syncs it before a file or group
can commit. An accept intent with no committed checkpoint or completed
group journal is not reported as accepted. After the commit, the ledger
records the verified revision. A rejected or conflicting decision is
recorded from the intent. The next prepare reconciles that outcome onto
the originating chat and does not apply the edit again. Group journals
store the originating chat id, and a group is projected only when that
journal is complete for the same chat.
Linux tests cover a failed resume that returns a new session id, a second
process holding a live turn and then exiting, a cancelled turn whose worker
is still held, a cancelled Cursor session that is not resumed after restart,
a process exit before the marker is synced, a marker write or sync failure,
a session-file delete failure, or a cleanup failure, a fork that does not keep a released turn lease, rollback
paused against a send and a new chat in this process and another, a drain
that keeps the worker lease when a later tombstone fails, a binding-removal
failure that does not bump the ledger, sequential hunk acceptance compared
with disk, mixed review decisions, an external edit between apply and retry,
cross-chat review attribution, and fault injection around dispatch, append,
handle persistence, completion, clear, delete, account switch, rollback, and
review recording, two workspaces sharing chat ids, a recovery write that
fails before the file or group commit, an earlier hunk under a later head,
and an external edit that must not be reported as accepted. A recovery
publish that crashes or fails before replacing the previous workspace
record leaves that record in place, and a torn recovery file is not
projected. The fixture switch that enables synthetic native sessions is
confined to the thread that provisioned it. Compaction past the old intent and binding caps is covered.
On 2026-12-11, three consecutive normal-concurrency Linux runs of
`cargo test --locked --no-default-features` passed: each had 184 library,
8 Markdown and 22 workspace tests pass, with 10 ignored. The desktop binary
tests (5), clean frontend build and 81 Node tests also passed, as did the
locked desktop build, formatting and diff checks. Native test fixtures now
claim a new temporary directory and clean it up, preventing stale chat state
from an earlier process with the same PID. Cursor's sandbox transport test
sets its own binary under the environment lock. Bubblewrap can retain stdin
after its child closes it, so that sandbox case must time out cleanly; a
separate pipe test verifies that a genuinely closed reader reports BrokenPipe.
Accept, reject, and conflict decisions still project after restart.
Automatic compaction that finishes the original turn is not qualified.
Cursor's Slice 4 rollout controls and the production Codex session route
are described below. The signed-in Linux desktop restart and edit review
checks passed. Signed-in Windows chat and edit review also passed. Windows
restart and filesystem isolation remain open.
Grouped proposals of two to four files already go through changeset review.
Accept journals the files and can undo them. Reject and conflict leave the
files unchanged. That path is implemented and covered by the existing
changeset tests. It is not the Slice 4 default rollout, and it supersedes
the earlier statement that multi-file proposal delivery remains in Phase 6.
[ADR-0022](../../decisions/ADR-0022-native-provider-sessions.md) records
the approved direction. The current research, relay and ephemeral
retention ADRs remain authoritative for shipped behavior pending qualified
rollout and explicit updates to their affected decisions.

### Cursor session diagnostics

**Linux desktop restart passed on 2026-12-11.** The maintainer asked
Cursor a question in Offish, closed and reopened the app, and sent a
follow-up in the same chat. Cursor answered the follow-up correctly.
For that turn, the debug log recorded a `launched` event with
`route: "resume"` and `history_entries: null`, followed by
`reply_ready` for the same attempt. This confirms native Cursor
continuity through the desktop UI without Offish replaying the transcript.

**Linux desktop edit review passed.** The maintainer rejected a Cursor
proposal and confirmed that the file stayed unchanged. They accepted a
separate proposal and confirmed that Offish saved the edit to the file.

**Windows desktop chat and edit review passed.** The maintainer confirmed
that signed-in Cursor chat worked, rejecting a proposal left the file
unchanged, and accepting a separate proposal saved the edit. Windows
native resume after restart still needs a route check. The Windows Cursor
CLI runs in a job under the current user, which manages process lifetime
but does not restrict filesystem access. Edit review validates Offish’s
proposal flow. Filesystem containment remains a separate release gate.
See [ADR-0026](../../decisions/ADR-0026-cursor-mediated-provider.md#isolation).

The signed-in Linux check passed on 2026-12-11 with Cursor CLI
`2026.12.04-3564be9`. It used Offish's ordinary workspace send path in
two separate test processes with a disposable workspace. The five launches
were fresh, resume, fresh, resume and resume. All three resume launches
omitted conversation history. The reopened chat recalled its synthetic
fact and the independent chat reported no memory of it. Both edit proposals
left the file unchanged before review. Rejection left it unchanged and
acceptance applied the expected heading. All five launches had
`reply_ready` records. The test can be repeated on Linux with
`OFFISH_TEST_LIVE_CURSOR=1 cargo test --locked --no-default-features signed_in_cursor_session_routes -- --ignored --nocapture`.

The simulated Linux provider also validates cancellation followed by a fresh
turn and a failed resume followed by an explicit retry. The failed resume
launch omits history. The retry has a new attempt and includes one eligible
earlier turn. The diagnostic log is checked for fixture prompts, answers,
credentials and provider handles.

Set `OFFISH_DEBUG_PROVIDER_SESSIONS=1` before starting a debug build of
Offish. The setting is read when a Cursor turn starts. The log lives in
`chat/provider-sessions.debug.ndjson` under the application's local data
directory. It holds up to 256 KiB and starts over at the limit. Each line is
a JSON record. The `attempt` value correlates events within one Offish turn
and across multiple Cursor invocations during research. It is generated
locally and contains no provider or chat identifier. The log contains no
prompts, answers, file paths, credentials, provider session IDs or raw errors.

On Linux, build the frontend and launch Offish from the repository root.

```sh
npm --prefix apps/desktop run build
OFFISH_DEBUG_PROVIDER_SESSIONS=1 cargo run --locked -p offish -- /absolute/path/to/a/test-folder
```

In another terminal, follow the log after the first Cursor turn.

```sh
tail -F "${XDG_DATA_HOME:-$HOME/.local/share}/org.offish.desktop/chat/provider-sessions.debug.ndjson"
```

On Windows, use PowerShell from the repository root.

```powershell
npm --prefix apps/desktop run build
$env:OFFISH_DEBUG_PROVIDER_SESSIONS = '1'
cargo run --locked -p offish -- C:\absolute\path\to\a\test-folder
```

Read the log from a second PowerShell window.

```powershell
Get-Content "$env:LOCALAPPDATA\org.offish.desktop\chat\provider-sessions.debug.ndjson" -Wait -Tail 20
```

For restart and isolation, send a synthetic fact to Cursor, close Offish
normally, then reopen with logging enabled and ask for the fact in the same
chat. The first `launched` row of that follow-up should have
`route: "resume"` and `history_entries: null`. A `reply_ready` row with
the same attempt shows that Cursor returned a validated reply. Check the
answer in Offish as well. A new chat should launch `fresh` with
`history_entries: 0` and should not know the fact.

To check edit review, request an edit to a disposable Markdown file after
restart. Verify the file stays unchanged until acceptance, reject one
proposal, and accept a second. A `reply_ready` row confirms a reply reached
the host review flow. The file and review UI show the actual edit outcome.
For cancellation, stop an in-flight turn and check that the next turn
starts fresh. For a failed resume, look for a failed attempt with only one
launch and no history field. A manually sent retry has a different attempt
and may include eligible earlier turns. Research can launch several
processes under one attempt, so use the first launch to check the original
route. The `cancelled` event reflects a worker stopped before delivering
its reply.

### Slice 4 rollout controls and native Codex

Cursor continues to use native sessions for verified accounts. The host
checks that the CLI session file matches the ledger before sending a resume.
An existing eligible Cursor binding can adopt the new account-scoped catalog
entry without changing its generation. Switching accounts, providers, or
workspace roots retires the previous generation. An account without verified
identity receives a temporary home.

The chat history menu now includes **Reset workspace provider sessions**.
Reset drops the local session state and retains the visible chats and
workspace files. It does not erase provider-side records. Set
`OFFISH_DISABLE_CURSOR_NATIVE_SESSIONS=1` before launch to run Cursor with a
temporary home on every turn. After entering that mode, only eligible
completed turns from the same verified account and workspace scope can be
included in bounded history. A failed native resume does not automatically
resend. The user's next send is a new attempt. The signed-in Linux Cursor
restart, chat isolation, rejection and acceptance checks passed again
after the account migration and handle validation changes.

Native sessions are the default for ordinary signed-in Codex chats on Linux
and Windows. The route uses the normal ChatGPT account, model settings,
host relay, mediated research, and file review. Each generation has a
private state directory. Linux mounts that directory for the App Server,
and Windows grants its AppContainer access to the directory during the turn.
Offish stores a handle after the provider returns a validated reply.
A failed, cancelled, or interrupted
turn cannot resume its uncertain thread or be replayed automatically.
Clear, Delete and workspace reset remove local state. For troubleshooting,
set `OFFISH_DISABLE_CODEX_NATIVE_SESSIONS=1` before launch to use the existing
bounded transcript route for eligible turns.

The pinned App Server passed an offline fresh, resume, and independent
session check through the production transport. It advertised the mediated
search tool on restart and recalled the synthetic marker only in the same
thread. The signed-in Linux check also passed resume and both edit review
decisions using the ordinary workspace send path. The file stayed untouched
before review and on rejection, and acceptance saved the expected heading.
This signed-in check passed again after default enablement with no session
environment setting.
After replacing the exact CLI pin with a minimum of 0.172.0, the installed
Arch Codex CLI 0.174.0 passed model discovery, native resume, and edit review
without an executable override.
The signed-in resume check also finds a synthetic todo list in a separate
approved `ToDo` root. Offish can supply a bounded folder listing directly
when an Ask request identifies one approved root. It applies the existing
research exclusions and includes a short excerpt for a single readable text
file. Codex can also request a directory listing using a routed folder
query ending in a slash.
On a native Codex resume, a short retry such as “Check now” can resolve the
folder from a recent completed question in the same chat generation. Offish
uses the earlier question locally and sends the current folder evidence with
the new prompt. The signed-in Linux test renamed the synthetic list between
turns and verified that the resumed reply cited the new file.
Host tests cover generation retirement, rollback, and legacy Cursor migration.
Linux validation passed the desktop build, 218 headless Rust tests,
5 desktop binary tests and 82 frontend tests. The automated test run
left 13 opt-in or platform-dependent Rust tests ignored. The signed-in
and pinned App Server checks described above ran separately.

The maintainer chose default enablement before desktop restart, automatic
compaction and Windows Codex runtime validation were complete. The Linux
desktop results are recorded below. Automatic compaction and Windows
Codex runtime validation remain open. The existing Windows Cursor job
still has the user's filesystem permissions. Cursor native restart on
Windows needs log evidence.

### Linux Codex workspace tools

The maintainer verified that the default Codex chat recalled a fact after
a desktop restart and a separate chat did not recall it. Workspace search
and edit then failed. A signed-in synthetic workspace search reproduced
the failure with Arch Codex CLI 0.177.1. The App Server's tool result in
the local relay fixture identified the missing `codex-code-mode-host`
executable in the sandbox.

Offish mounts the installed sibling helper read-only inside the existing
Linux sandbox. Workspace search, excerpt reads and edit capture still go
through Offish's turn-scoped research grant. The offline App Server check
executes the advertised code-mode tool on fresh and resumed turns, checks
the current on-disk text after resume, checks an independent no-match
result and validates an edit capture. The signed-in workspace send check
found and cited the synthetic reference, rejected an edit to a selected
file and accepted a reviewed edit discovered through workspace search.
The host regression for a stale discovered-edit proposal also passed.
Linux frontend build and tests, Rust formatting and tests, and the locked
desktop build passed. The maintainer retested the fix in the Omarchy
desktop and confirmed that workspace search worked and that both reject
and accept worked for proposed edits.

### Slice 1 acceptance

The [desktop restart harness](run-omarchy-native-session.py) passed on
Omarchy in a separate desktop and D-Bus session with simulated Responses
and pinned Codex 0.172.0. It verified that the restored tab kept its thread
handle across normal Offish restarts, retained an early fact without
Offish transcript replay, and isolated a second chat. No Secret Service
lookup was observed on the fixture route. Rust regressions cover rejection
of unsupported and unverified fixture requests, same-chat cancellation
while the worker drains, and an uncertain provider failure that leaves the
binding blocked. There were 137 passing headless Rust tests, five targeted
offline native tests and 76 frontend tests. The offline desktop build,
format check and diff check passed.

Slice 1 accepted only synthetic Ask. Its fixture remains available and
the prototype stays disabled by default. An unresolved operation leaves
its binding unavailable. Real workspace support requires the later
policy and recovery work.

### Slice 2 · Omarchy editing qualification

AI-01, AI-02, CHG-01 and NFR-04 cover the existing single-file review flow,
bounded current-state projection, and named-resource authorization. Extend
the synthetic fixture first. Exercise turn, session and workspace scopes
and explicitly choose whether the selected material can persist. Use the
existing revision checks and checkpoints for document writes. Verify model
continuity and compaction separately from deterministic transport tests.
Keep production rollout and lifecycle migration in Slices 3 and 4.

The version 2 fixture authorizes one named synthetic Markdown document.
It uses the ordinary Ask and single-file Edit paths, applies changes only
through the host review action, and records the originating chat and actual
review outcome. Each relevant turn includes the current captured revision
and bounded review facts. Ordered decision updates carry stable proposal
IDs and a delivery watermark. The current projection repeats relevant
facts after acknowledged events, restart or compaction. The fixture keeps
proposal bodies out of the binding catalog. Competing accepted or rejected
decisions are refused, including after a checkpoint is removed.

The approval dialog distinguishes turn, chat and workspace read access
from native retention. A turn that uses turn-only retention runs without
earlier provider state and stays out of automatic replay. Revocation
invalidates prepared and running fixture turns and retires the affected
bindings, including a resumed Ask without a fresh attachment. A revoked
workspace grant does not remove a separate session grant. The prototype
uses the synthetic relay and supports only the provisioned document for
these controls. It does not expose real-workspace grant or retention UI.

### Slice 2 evidence on Omarchy

- The [desktop harness](run-omarchy-native-session.py) with `--editing`
  exercised keyboard access scope selection, rejection without a write,
  chat access after restart and explicit acceptance. The pinned real
  Codex transport test covered explicit compaction between rejection and
  acceptance, external revision changes and turn-only recovery after
  revocation. Host tests exercised all grant scopes, cross-chat reuse and
  narrower denial.
- The [offline compaction probe](benchmark-codex-sessions.py) with
  `--compaction` observed explicit and automatic compaction through
  `POST /v1/responses`. Explicit compaction completed in a single exchange.
  Forced automatic compaction emitted a completed compaction item, then
  the original prompt did not reach a terminal result during the probe.
  A local comparison allowed two simulated exchanges and the original
  prompt completed. Both used the same endpoint, with 32,007 and 32,236
  request bytes. The app keeps the existing one-request policy. A native
  turn that compacts without completing explains the turn-only recovery
  path.
- The signed-in `signed_in_native_session_pairs` test ran Codex 0.172.0
  with generated synthetic inputs. Six long and four short pairs completed
  after rerunning one failed pair. Both arms started a fresh App Server
  per request. Native resumption recalled the early ticket in six of six
  long scenarios and bounded replay recalled it in zero of six. Both arms
  preferred the current revision, respected the rejection in all scored
  long scenarios, and passed all four short edit checks. Two live explicit
  compactions completed, and both follow-ups recovered the early ticket,
  current revision and decision. The model saw scripted review facts in
  this live comparison. The desktop fixture independently tested the
  host's actual review and save behaviour.

These are preliminary live observations, grouped by distinct scenarios.
The token counts sum the matched turn-level usage notifications for
ordinary turns. The provider reported a context total for maintenance
instead of itemized compaction tokens, so its cost is unmeasured. The two
live maintenance runs took 7.1 and 7.3 seconds. Application restart and
authorization were checked through the separate desktop and host fixtures.

| Workload and arm | Ordinary turns | Median first delta | Median completion | Input / cached input tokens | Output / reasoning tokens |
| --- | ---: | ---: | ---: | ---: | ---: |
| Short, native | 8 | 3.04 s | 3.28 s | 50,244 / 19,456 | 321 / 0 |
| Short, replay | 8 | 3.29 s | 3.82 s | 50,536 / 13,440 | 388 / 70 |
| Long, native | 36 | 2.74 s | 3.07 s | 229,898 / 102,144 | 1,125 / 0 |
| Long, replay | 36 | 2.89 s | 3.14 s | 228,648 / 117,248 | 1,249 / 116 |

Automatic compaction plus completion of the original live editing turn
remains unqualified. Model continuity, cost and timing at rollout require
a larger sample, including automatic compaction, and the production
provenance and lifecycle checks in Slice 3.

## Live comparison and release gates

Run at least ten paired scenarios for initial functional qualification,
with the same synthetic workspaces, model, effort, version, user inputs
and scoring rubric. Cover short ordinary edits with no useful history and
long edits with useful early context. Alternate arm order and separate
cold launch, warm follow-up and full application restart. Score continuity
before and after automatic and explicit compaction, including restart
after compaction. Compare authorization flows separately with equivalent
resource exposure when a scoped-grant flow does not have a baseline
equivalent.

Record per-turn outcomes, total response time and time from send or final
approval to first visible answer delta. Measure process startup and provider
latency separately where available. Record actual input, cached input,
output and reasoning tokens and request count. Report failure usage and
compaction and maintenance latency and costs separately from the interactive
turn, then include them in a whole-session total. Validate the semantics of
`last` and cumulative `total` across resume and multi-request operations
before deduplicating by binding, turn and request. Use null for missing
telemetry. Keep raw source text, request bodies, credentials and rollout
data out of published measurements.

Report independent scenario and paired observation counts by workload and
cold/warm/restart stratum. With ten pairs, report observed values, medians
and variability as preliminary. Treat repeated turns from one chat as
clustered observations. Collect a larger independent sample for any p95
used in a rollout decision, with an uncertainty interval and a prespecified
precision target for the paired comparison. If the evidence is too sparse
or unstable to resolve the proposed threshold, report the result as
inconclusive. Prioritize answer quality, user experience, correctness and
security when interpreting any cost difference.

| Dimension | Probe and gate |
| --- | --- |
| Long conversation | Score early facts and instructions beyond the replay window, before and after automatic and explicit compaction, and after restart. Target at least 90% correct on scored native continuity probes and improvement over replay on late probes. |
| User decisions and document staleness | Accept, reject and supersede proposals and decisions. Change a file outside Offish and restore a revision. Ask with and without authorized current text. Target at least 90% correct on decision probes. Require current revision or a request for fresh access in all scripted stale-source cases, with zero stale writes, duplicate applications or use of expired approvals. |
| Short edits and efficiency | Compare answer quality, time to first delta, completion latency, request count and tokens on ordinary edits where older context adds no value. Report latency, tokens and cache coverage for both workloads and separate cold, warm and restart results. Investigate a warm p95 first-delta or completion regression over 20% before default rollout once the estimate is sufficiently supported. Explain any added cost in ordinary workflows. |
| Authorization and usability | Count all prompts and unnecessary repeats per scenario. An unnecessary prompt repeats an already-valid resource and audience authorization without a scope change. Require zero repeats on scripted eligible turns and zero silent expansions. Verify in-place, keyboard-accessible inspection, modification and revocation. Exercise session grants across restart, workspace grants across chats, narrower exclusions under broader grants, and revocation while requests are queued or streaming. |
| Retention and reconstruction | Seed distinctive source text into replies, user quotations, proposals, summaries and structured events. Test normal fallback, provider/account switch, forgetting reset, missing provenance and app restart. Require zero automatic reuse of excluded raw or derived data. Verify the inline exact-content approval route for otherwise eligible items of unknown origin and require that cancelled or denied inclusion sends nothing. |
| Isolation and recovery | Interleave chats, change account and workspace, interrupt at persistence boundaries, and try deleted and foreign bindings. Use sentinel checks and assert requests, reads and writes directly. Require zero unauthorized disclosures or writes and deterministic reconciliation or explicit fallback in every restart case. |

The offline benchmark satisfies only its matching transport assertions.
Default rollout requires the live and native-desktop gates. Open questions
for the prototype include actual compaction transport and retained context,
how often mixed-retention turns need ephemeral execution, and the cost of
resumption on short editing tasks.
