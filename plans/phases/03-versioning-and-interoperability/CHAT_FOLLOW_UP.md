# AI Chat follow-up

Status: Planned · 30 November 2026  
Requirements: AI-01, AI-02, WS-03, CHG-01, NFR-04, NFR-05  
[Phase 3](PLAN.md) · [Phase 2 acceptance](../02-ai-document-editor/PLAN.md)

## Scheduling

Keep the completed Phase 2 release evidence and P3-02 acceptance. Schedule
this as Phase 3 work on Omarchy. Start with P3-12, then prioritize
P3-13–P3-15 before P3-07 introduces another AI review surface. P3-04–P3-06
converter and extraction work can proceed independently. Schedule chat tabs
after the context and composer contracts settle.

| Work package | Timing | Acceptance |
| --- | --- | --- |
| P3-12 · File footer and chat status | Next, as one small desktop change | P3-T10 |
| P3-13 · Workspace Ask and explicit context | Before the attachment UI and AI-assisted PDF correction | P3-T11 |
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

## P3-13 · Workspace Ask and explicit context

Enable Ask from an open workspace with no file open. The active file, open
tabs and current selection confer no automatic context. Tag a file to ask
about it explicitly. For broader workspace questions, let Offish find relevant
files through bounded, host-mediated search. Propose only relevant excerpts
and show the exact material and destination before approval. An open file may
be proposed when relevant, under the same rules as any other result. Keep
existing ignore, private-path, path-confinement and cancellation controls.
Resolve whether to start with local search from the question or use mediated
search requests that require approval before material is sent. Keep explicit
Edit targeting and proposal review. A selection narrows what is sent only
when the user attaches it.

**P3-T11.** Ask with no document open, with unrelated tabs open, with an
explicitly tagged tab and with an unattached editor selection. The approval
preview and actual outbound snapshot must agree. Check out-of-scope
canaries, denial and cancellation, and existing Edit and creation flows.

## P3-14 · Inline file and selection attachments

- Typing `@` in the composer opens a floating picker with open files. Typing
  after it filters workspace files by name using existing workspace search.
  Remove the separate mention button. Preserve existing explicit folder
  references within the same disclosure policy.
- In the picker, Up and Down move, Tab, Enter or Space select the highlighted
  result, and Escape closes the picker. In normal text entry, Space remains
  available for typing, including filenames with spaces. Selecting a file
  inserts an inline `@file` pill and places the caret after it for continued
  typing.
- Click or use the arrow keys to focus a file pill. Show its full path on
  focus. Remove it with its × control or Backspace. Enter converts it back
  to editable `@filename` text with the caret at the end. Typing filters again.
  Escape during this edit restores the original file pill and its focus.
- Selecting text in the center editor offers a floating **Add to chat**
  action, including a keyboard route. It adds a selection pill with the
  first and last few characters separated by an ellipsis. Click or move
  onto the pill with arrows to focus it and reveal the full selected text.
  Its × button or Backspace removes it. Enter focuses the source document
  and selects the attached range. Define and test behavior when the source
  changed, disappeared, or the selection includes unsaved text. Keep the
  captured excerpt and source location distinct. Show exactly what will be
  disclosed and handle oversized selections explicitly.

**P3-T12.** Verify typing before and after each pill, every requested
keyboard action, Escape restoration, accessible focus and tooltips, names
with spaces or Unicode, IME composition, duplicate filenames, and stale
source selection. Confirm an unattached selection sends no text.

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

## P3-16 · Chat tabs, history and follow-up context

Give each chat its own transcript, composer state, attachments and follow-up
context. Add keyboard-operable tabs that can be focused and closed. Put a
history button to their right. Its popup lists saved chats and lets the user
reopen a closed tab or explicitly confirm permanent deletion. Close keeps the
chat for reopening. Migrate the current workspace transcript into one chat
and guard against late messages recreating a deleted chat.

Decide whether to continue a contained provider thread or send bounded,
approved conversation history from Offish. The current Codex integration
launches a new ephemeral thread per turn through a one-request relay. Review
the effect of continuation on that isolation and on retention, cancellation
and deletion before changing it. Clearly identify any conversation history
included in approval. Preserve fresh approval for references and selections,
and keep raw captures out of durable history under the existing retention
policy. Define what deletion removes locally and verify any provider-side
deletion before promising it. Measure cache reuse only where the pinned
runtime exposes relevant usage counters. Continuity and cache reuse have
separate acceptance criteria.

**P3-T14.** Verify two chats with distinct facts, follow-ups within each chat,
isolation across tabs and workspaces, switching while a turn completes,
close/reopen, restart and migration, deletion and late output. Confirm that
old file and selection grants cannot silently authorize a new disclosure.

## Decision updates

[ADR-0005](../../decisions/ADR-0005-mediated-agent-integration.md) remains
the containment and approval baseline. Before implementation, record
superseding decisions for the affected context rules in
[ADR-0009](../../decisions/ADR-0009-conversation-modes-and-settings.md) and
the retention and session model in
[ADR-0007](../../decisions/ADR-0007-pilot-conversation-retention.md).
Revisit [ADR-0011](../../decisions/ADR-0011-linux-codex-network.md) only if
the chosen continuation changes the one-request transport.
