# AI Chat follow-up

Status: Planned · 30 November 2026  
Requirements: AI-01, AI-02, WS-03, CHG-01, NFR-04, NFR-05  
[Phase 3](PLAN.md) · [Phase 2 acceptance](../02-ai-document-editor/PLAN.md)

The [workspace AI access plan](WORKSPACE_AI_ACCESS.md) supersedes the earlier per-turn context prompts and the proposed Phase 6 scheduling of multi-file Edit. The transaction and recovery gate still applies.

## Scheduling

Keep the completed Phase 2 release evidence and P3-02 acceptance. Schedule
this as Phase 3 work on Omarchy. Start with P3-12, then prioritize
P3-13–P3-15 before P3-07 introduces another AI review surface. P3-04–P3-06
converter and extraction work can proceed independently. Schedule chat tabs
after the context and composer contracts settle.
The [native provider sessions plan](AI_PROVIDER_SESSIONS.md) builds
on the local chat catalog delivered by P3-16. Its prototype and rollout
gates are separate from the completed P3-T14 checks.

| Work package | Timing | Acceptance |
| --- | --- | --- |
| P3-12 · File footer and chat status | Next, as one small desktop change | P3-T10 |
| P3-13 · Workspace Ask and Edit | Explicit context first, then agent-directed research. Settle the context contract before inline attachments. | P3-T11a/b |
| P3-14 · Inline file and selection attachments | After P3-13 defines the context contract | P3-T12 |
| P3-15 · Stream Codex answers | Independent of the composer UI. Land before chat tabs and P3-07. | P3-T13 |
| P3-16 · Chat tabs, history and follow-up context | After P3-13–P3-15. Plan persistence and provider continuation together. | P3-T14 |

## P3-12 · File footer and chat status

Move the bottom document controls from the right pane to the bottom of the
center pane. Show them only when a file is open. Align checkpoint management
left and the file path and copy controls right. Omit the dividing top border.
Preserve the existing checkpoint actions, path behavior and keyboard access.

Remove routine “Complete” and “0 approved references” lines from successful
messages. Keep cancellation, interruption, failure and unavailable proposal
states visible. Keep disclosure details in the approval view and make useful
reference information available without adding a status line to every reply.

**P3-T10.** On Omarchy, open and close a file and verify footer placement,
visibility and keyboard access. Use checkpoints and copy the path. Exercise a
normal Ask and each exceptional status.

Passed on 30 November 2026 in an isolated Omarchy session. The footer was
hidden before opening a file and after closing the last tab. Both path
buttons copied their expected values. Narrowing the editor left the
long-path controls within the pane. Keyboard checkpoint open, dismiss,
restore and delete-confirmation checks passed with the offline provider.
Successful Ask omitted routine status text. The 56 Node tests covered
streaming and exceptional outcomes. The editor bundle, native build and
diff check passed. The native run used a disposable adaptation of the
Phase 2 runner with the current explorer label and center-footer assertions.

## P3-13 · Workspace Ask and Edit

[ADR-0019](../../decisions/ADR-0019-workspace-agent-research.md) records the
context and research decision. Both modes start from an open workspace
without needing an open file. Open tabs and highlighted text confer no
automatic context. Explicit attachments retain exact-text approval.
Use two slices so UI intent and disclosure can be verified before enabling
remote tool calls.

### P3-13a · Explicit context and no-file entry

Ask with just the question or use the existing picker to attach references.
Edit can request one new Markdown file in an existing folder or explicitly
target one saved Markdown file for an existing-file edit. Selecting text
alone sends none of the selection. The inline attachment UI follows in
P3-14. Keep the existing proposal, checkpoint and creation safeguards.

**P3-T11a.** Ask with no file, open tabs, a highlighted passage, an unsaved
draft and an explicit file reference. Verify approval and the actual
outbound snapshot. Exercise no-file creation and a single explicit
existing-file edit. Verify that cancelling or rejecting either writes
nothing and that opening, sending and cleanup work by keyboard.

Passed on 30 November 2026 on Omarchy with the offline provider. Approval
and adapter tests confirmed explicit references and mutually exclusive
existing-file and creation scopes. Native fixtures verified no-file
creation, editing a closed file, and acceptance on the approved route
with overlapping roots. An unsaved alias draft created after the proposal
opened blocked acceptance and left disk bytes unchanged. Codex added that
final write-time guard after three Cursor attempts. The 58 Node tests,
93 headless Rust tests, editor bundle and native build passed. Four
existing Rust tests were ignored. Provider tool access remains P3-13b.

### P3-13b · Agent-directed workspace research

Offer an explicit per-turn folder or workspace read grant. Codex chooses
what to search and which excerpts to read, including follow-up searches
based on earlier findings. Offish executes typed, bounded tools and
reports the source paths. An open file may be found under the same rules as
any other file. Ask synthesizes a sourced answer. Edit may use the same
research to propose one new file or one change against a captured saved
revision without requiring the user to open that file first. The review
shows the affected path and exact proposed change before any write.

**P3-13b1 · Pinned transport proof.** Codex 0.172.0 generates the
experimental `dynamicTools` and `item/tool/call` schema. That establishes
protocol availability. Both Offish's in-sandbox launcher and host relay
accept one connection, so a tool result that requires another Responses
request reaches a boundary in the current transport. Use a disposable
synthetic Responses fixture through the pinned runtime to verify the
search, follow-up read and final reply sequence. Record the request count,
required protocol fields, and evidence for the narrowest relay change.
Verify cancellation and denial of unapproved RPCs. Keep production
transport and account behavior as specified in ADR-0011 during the proof.

Passed on 1 December 2026 using Codex 0.172.0 and a local synthetic
Responses endpoint. The production launcher stopped after one request.
With a sequential launcher and a one-request host cap, the host rejected
the second request. With both fixture layers accepting sequential
connections, three requests carried two tool results and ended in one
structured answer citing both synthetic sources. The sentinel probe
verified host-environment, filesystem and network isolation. Cancellation
at the first matching call reaped the wrapper, launcher and app-server,
and the fixture rejected a late request. Request limits and RPC
correlation checks passed.

Run the proof and focused adapter tests from the repository root.

```sh
python3 -B plans/phases/03-versioning-and-interoperability/check-codex-research-transport.py
cargo test --locked --offline --no-default-features agent::codex
```

**P3-13b2a · Bounded production relay.**
[ADR-0020](../../decisions/ADR-0020-bounded-codex-research-relay.md) defines
the request count, cumulative byte budget and shared deadline. Verify
sequential continuation and clean shutdown through the production launcher
and host logic with a synthetic upstream. Preserve the one-request policy
for all application turns in this package.

Passed on 1 December 2026. A native Bubblewrap test used the built
production launcher and host relay with a synthetic C peer and upstream.
It read through EOF on three sequential requests and checked upstream
failure and rejection of a truncated request. Codex restored half-close
propagation after the final Cursor pass. The 106 offline Rust tests,
three opt-in native tests, pinned-runtime proof with its separate fixture
host, formatting and locked type checks passed. Five tests were ignored
by the default suite. No live provider calls were made.

**P3-13b2b · Scoped research in Ask and Edit.** Wire typed search and
excerpt reads to the per-turn grant and report actual sources. Select
the bounded research relay only for that grant. Keep the sandbox, timeout,
and existing single-file proposal validation. Scope approval describes
which content may be selected during the turn. Explicit attachments still
show exact excerpts in advance. Edit can use research as context for a
creation or an explicitly chosen file, or the user can ask it to find one
existing edit target. In that case the host binds the proposal to one
eligible saved Markdown body captured inside the approved scope.

**P3-T11b.** A synthetic question requires a second search based on a lead
from the first file. Verify that a sourced answer combines facts across
files. Exercise folder and root scopes, ignored and private canaries,
symlink and path confinement, limits, denial, cancellation, stale results,
and scoped no-file Edit review. Confirm the provider can only see the
approved attachments and permitted tool responses and cannot write.

Passed on 2 December 2026 on Omarchy. A native test used the real pinned
app-server, production launcher and relay, and real Offish search and
excerpt handlers with a synthetic upstream. The second call depended on
the first result. The test verified three outbound requests and two
source locations. The host fixture separately verified the discovered
Edit capture and explicit acceptance. The desktop conversation runner
passed with the offline provider. Codex tightened private-root exclusion
and reply accounting after the third Cursor attempt and added the native
pinned transport test. All 60 Node tests, 112 default Rust tests, builds,
and locked type and formatting checks passed. Six Rust tests were ignored
by default, including the native pinned research test, which passed when
selected explicitly. No live provider calls were made.

### Multi-file Edit

Gate multi-file Edit on CHG-02 using this research and
targeting foundation. The user can start a changeset with no file open,
review each creation or edit, and accept a coherent group. Define and test
dependent changes, partial acceptance, concurrent edits, cancellation,
undo and interrupted publication before enabling writes across files.

## P3-14 · Inline file and selection attachments

- Typing `@` in the composer opens a floating picker above the caret with open files. Typing
  after it filters workspace files by name using existing workspace search.
  Remove the separate mention button. Preserve existing explicit folder
  references within the same disclosure policy.
- In the picker, Up and Down move, Tab, Enter or Space select the highlighted
  result, and Escape closes the picker. The list scrolls to the highlight
  and shows workspace-relative paths. In normal text entry, Space remains
  available for typing, including filenames with spaces. Selecting a file
  inserts an inline `@file` pill and places the caret after it for continued
  typing.
- Click or use the arrow keys to focus a file pill. Show its full path on
  focus. Remove it with its × control or Backspace. Enter or double-click
  opens the file. F2 converts the pill to editable `@filename` text.
  Escape during this edit restores the original file pill and its focus.
- Selecting text in the center editor offers a floating **Add to chat**
  action above the selection with a **Ctrl+L** shortcut hint. It adds a selection pill with the
  first and last few characters separated by an ellipsis and focuses the
  composer immediately after the pill. Click or move
  onto the pill with arrows to focus it and reveal the full selected text.
  Its × button or Backspace removes it. Enter or double-click focuses the source document
  and selects the attached range. Define and test behavior when the source
  changed, disappeared, or the selection includes unsaved text. Keep the
  captured excerpt and source location distinct. Show exactly what will be
  disclosed and handle oversized selections explicitly.

Allow up to eight saved, revision-bound passages alongside file and folder
references. Ask the user to save a dirty source before attaching. If the
saved revision changes or the source disappears, require reattachment or
removal. Prepare and approve the expanded message with each full passage
quoted inline and cited by workspace path and starting line. File pills
expand to bracketed workspace paths. Include each passage's full source
once, within the same reference limits as `@`. Multiple passages in Edit
require an explicit file target or Find one saved file. A single passage can
still be the Edit target.

**P3-T12.** Verify typing before and after each pill, every requested
keyboard action, Escape restoration, accessible focus and tooltips, names
with spaces or Unicode, IME composition, duplicate filenames, and stale
source selection. Confirm an unattached selection sends no text.

The synthetic Omarchy conversation probe verified file and folder approval,
exclusion of a highlight that was never attached, approval of a saved excerpt
from a BOM/CRLF document with preceding emoji, reopening a closed source tab,
and rejection after the source changed. Composer regressions covered spaced
queries, keyboard editing and Escape with multiple pills, literal pasted
markers, and undo isolation after clearing the draft.

The host regression verifies that the approved provider message preserves
inline order and UTF-8 positions, cites saved passages by line, and sends
each source once. The native picker probe verified scrolling to the
keyboard highlight and opening its file from the pill.

## P3-15 · Stream Codex answers

Replace the placeholder assistant message with real answer text as it
arrives. Show waiting, streaming and cancellation in the chat UI. Codex
app-server already emits message deltas. The current adapter uses the
first delta to emit a placeholder and publishes the answer after validating
the final structured reply. Stream only the user-visible answer field or
use a suitable answer-only protocol. Keep structured edit candidates behind
final Rust validation and review. Cover chunk boundaries, escaping,
cancellation, credential redaction and late output. Recheck the pinned
app-server on Omarchy. [Codex App Server](https://learn.chatgpt.com/docs/app-server)

**P3-T13.** A synthetic stream and a pinned-runtime check show answer text
before the final event, a single correct final message, no structured
proposal data in the stream, and no new output or write after cancellation.

Codex 0.172.0 streamed “Visible prepared answer” through the production
launcher and relay while the synthetic upstream withheld its final event.
The final summary matched. The native conversation probe verified the
transcript, cancellation and Edit review with the offline provider.
Streams with uncertain answer identity use the validated final reply.

## P3-16 · Chat tabs, history and follow-up context

**Tab overflow follow-up.** Reserve an 8 px gutter below each overflowing
document or chat strip. Keep the tab row and its controls at their normal
height. Support dragging, wheel scrolling and revealing the active tab
without moving the content of the other pane.

On 27 December 2026 the desktop build and all 137 frontend tests passed.
A temporary fixture using both Offish tab bars in Chromium and WebKitGTK
measured a 37 px tab row before and after overflow. Only the overflowing
pane gained 8 px. Both engines verified title and close-button hit areas,
wheel input, active tab visibility, scroll retention on redraw and gutter
removal after resizing or closing tabs. Chromium also verified dragging
both thumbs to the end. Native Windows WebView2 remains unverified.

Give each chat its own transcript, composer state, attachments and follow-up
context. Use the file-tab style for keyboard-operable chat tabs and place a
`+` tab after the open chats. Anchor the history icon at the far right of
the full-width tab row. With no open tabs, center **New chat** in the pane, show the
history icon beside it when saved chats exist, and hide the composer and its
options. The history popup lists saved chats and lets the user
reopen a closed tab or explicitly confirm permanent deletion. Close keeps the
chat for reopening. Migrate the current workspace transcript into one chat
and guard against late messages recreating a deleted chat.

Offish keeps the current ephemeral provider threads and includes a bounded
transcript from the selected chat at approval. [ADR-0021](../../decisions/ADR-0021-private-chat-tabs-and-follow-up.md)
records local retention, migration, deletion and fresh context approval.
Continuity and provider cache reuse are independent.

**P3-T14.** Verify two chats with distinct facts, follow-ups within each chat,
isolation across tabs and workspaces, switching while a turn completes,
close/reopen, restart and migration, deletion and late output. Confirm that
old file and selection grants cannot silently authorize a new disclosure.

The native Omarchy chat-tabs probe verified isolated follow-ups, keyboard
navigation, completion in a closed tab, restart, reopening and permanent
local deletion. It also checked the history icon, tab-strip layout, and
centered **New chat** action with the composer hidden. Host tests verified
cross-workspace isolation, legacy migration, late-write rejection and the
absence of reused attachment snapshots. The pinned app-server regression
suite ran offline.

## Decision updates

[ADR-0005](../../decisions/ADR-0005-mediated-agent-integration.md) remains
the containment and approval baseline. [ADR-0019](../../decisions/ADR-0019-workspace-agent-research.md) records
the P3-13 context change. [ADR-0021](../../decisions/ADR-0021-private-chat-tabs-and-follow-up.md)
supersedes [ADR-0007](../../decisions/ADR-0007-pilot-conversation-retention.md)
for local chat retention. The transport follows
[ADR-0011](../../decisions/ADR-0011-linux-codex-network.md) and
[ADR-0020](../../decisions/ADR-0020-bounded-codex-research-relay.md).

## Live answers and pane controls (AI-01, ED-01, WS-01)

- Share bounded, provisional answer previews across Codex, Cursor and OpenCode.
  Keep provider framing in the connectors. Only validated results may replace
  the preview, enter saved history as an answer or start edit review.
- Keep an unset provider blank, block sending until selected, restore explicit
  chat preferences and retain the transfer warning on provider switches.
- Reorder editor and chat tabs within each pane by dragging. Keep active
  identities and keyboard order, including overflow. Save both tab orders.
- Use one aligned caret or file icon per explorer row. Open the selected
  entry's parent directory in the system file manager via a workspace path.
- Check connector fragments, proposal isolation, settings, order and path
  validation, then run frontend and Rust checks and the desktop build.

On 27 December 2026 the shared decoder began previewing up to 32 KiB of
the top-level summary. The chat polls every 80 ms. A provider can still
deliver its answer all at once. Unrecognized or unsafe fragments stay
hidden until the connector validates the final reply. An incomplete
preview never becomes the saved answer after cancellation.

Linux validation passed for the desktop build, formatting, 139 frontend
tests and 360 Rust tests with 32 ignored by default. Offline checks also
passed for the pinned Codex stream, the Cursor native chat fixture, and
two OpenCode ACP peer cases. Chromium exercised both drag targets in the
bundled UI with a simulated workspace, including persistence requests,
active selection, blank provider, aligned explorer icons and containing
folder actions. Chromium and WebKitGTK checked the overflow gutter.
No signed-in provider requests, Windows runs or interactive file manager
launches were part of these checks.

Cargo check passed. The system Clippy executable completed the
no-default-features, all-targets check with warnings.

## Answer actions, citations and titles (AI-01, AI-02)

- Copy each answer's Markdown through the desktop clipboard command. Keep
  rendered controls and status text out of the copy.
- Link inline citation markers to verified saved passages. Show the file
  and line range, keep Escape navigation and retain unmatched references
  separately without assigning them to unrelated claims.
- Ask for a short title in the first turn's structured reply. Store it
  with the chat across restarts and history trimming. Preserve the prompt
  fallback if the provider omits it. Clearing a chat resets its title.
- Verify provider schemas, source matching, clipboard contents, background
  completion and history retention alongside the normal desktop checks.

The first successful response to the first prompt can supply a title
without another provider request. Verified references appear next to
the claims that cite them. Older answers and passages without an inline
marker keep their file locations in a collapsed list.

Linux validation passed for the desktop build, formatting, Cargo check,
140 frontend tests and 363 Rust tests with 32 ignored by default. After
intermittent failures in the table, history and Git tests, the full suites
passed with one frontend worker and two Rust test threads. The system
Clippy check finished with warnings. Both offline Codex and Cursor native
workspace fixtures passed.

Chromium and WebKitGTK checked the bundled UI with simulated desktop
commands, including the exact Markdown sent for copying. A narrow pane
check caught full-width citation buttons. After the CSS fix both browsers
showed compact inline links. WebKitGTK also verified passage selection,
Escape focus return and Preview. These checks did not use the system
clipboard, signed-in providers or Windows.
