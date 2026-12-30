# Native workspace tools with reviewed changes

**Phase 3 document collaboration · implementation in progress** · 25 December 2026 · Codex planning and acceptance · AI-01/02, WS-01/02, CHG-01/02, NFR-01/02/03/04/06

**Current desktop behavior.** Ordinary Codex and Cursor Ask and Edit on Linux use a fresh, private filesystem view of the authorized workspace by default. [ADR-0036](../../decisions/ADR-0036-codex-native-workspace.md) and [ADR-0037](../../decisions/ADR-0037-cursor-native-workspace.md) govern these routes. Offish checks the final changes and publishes only what the user accepts. Standard Windows builds use the same connectors with Offish-mediated workspace access under [DC-33U](UNIVERSAL_PROVIDERS.md). DC-33M covers the separate qualification of native workspace tools on Windows.

**First user test.** Attach a large contract and ask which notice period applies, including exceptions in the last annex. Then ask for comments in a new Markdown file. The answer should cite the actual clauses. The source stays unchanged, and the comments file must be absent from the original folder, its Explorer listing, Git and sync until acceptance. Reject leaves it absent. Repeat and accept to create exactly the previewed text.

| What the user sees | What the provider sees | What is saved in the original folder |
| --- | --- | --- |
| Ask about `Contract.md` | Native search and read on the saved copy, with the attachment path highlighted | Nothing |
| Edit asks for `Comments.md` | Native tools create and refine that file in the private copy | Nothing |
| Review shows the new document | The worker has stopped. Offish holds the proposed bytes. | Nothing |
| Reject or Accept | The next turn gets a refreshed view of saved work | Reject leaves the folder untouched. Accept creates the reviewed file if its name is still free. |

## Baseline before the pilot

Reviewed Offish at `5039cdb09b8d3f2d845bcd69c1d4000236601e59`. The app already owns provider sessions, login, cancellation and recovery. The main gap is how those sessions get tools and files.

| Step | Evidence | Consequence |
| --- | --- | --- |
| Access | The [workspace notice](../../../apps/desktop/web/index.html#L27) describes folder research. [Turn preparation](../../../apps/desktop/src/agent.rs#L1021-L1033) creates a host grant. [ContextReader](../../../apps/desktop/src/workspace/context.rs#L409-L471) chooses inline text or a revision-bound reference. | Adding a folder authorizes retrieval. It does not hand its directory to the model. A large named Markdown file generally becomes a reference after 48 KiB. |
| Read | [Research](../../../apps/desktop/src/workspace/research.rs#L487-L534) serves at most 8 KiB per serialized range reply, including evidence and escaping. [Eligible text](../../../apps/desktop/src/workspace/research.rs#L1069-L1073) is Markdown and .txt. | ADR-0033 removed cumulative quotas. A sequential 1 MiB read still takes at least 128 pages before overhead. Targeted searches can use fewer. An outline is no evidence of reading the body. |
| Cursor | [Deny rules](../../../apps/desktop/src/agent/cursor.rs#L39), [temporary workspace](../../../apps/desktop/src/agent/cursor.rs#L1547-L1575), [prompt](../../../apps/desktop/src/agent/cursor.rs#L907-L960) and [round loop](../../../apps/desktop/src/agent/cursor.rs#L657-L733). A resumed invocation receives only the latest research note. | Offish starts the CLI again for each research reply. The harness must express each request as a final answer. The current launcher uses `--trust` and `--sandbox disabled` for its controlled directory. Never point those flags at an added folder. |
| Cursor protocol | [Stream reader](../../../apps/desktop/src/agent/cursor.rs#L2305-L2340) refuses tool events, ignores assistant deltas as authority and keeps the latest successful result unless superseded. [The single-reply check](../../../apps/desktop/src/agent/cursor.rs#L2371-L2390) inspects the result string before research dispatch. | Two parseable JSON values inside one reply trigger the error. Two separate result frames and a stored session with one request are different evidence. The check also tries a suffix starting at the first brace after a prefix. |
| Codex | [Explicit attachments](../../../apps/desktop/src/agent.rs#L1734-L1764) can be inlined after [escaped size checks](../../../apps/desktop/src/agent/codex.rs#L989-L1009). [App Server settings](../../../apps/desktop/src/agent/codex.rs#L749-L762) disable shell and external tools. [Thread setup](../../../apps/desktop/src/agent/codex.rs#L1378-L1427) uses a private cwd, read-only policy and Offish dynamic tools. [Event filtering](../../../apps/desktop/src/agent/codex.rs#L2184-L2199) rejects other tool items. | Codex already has a native harness. Its inline allowance derives from the ordinary 1 MiB relay body minus 64 KiB, input and escaping. [Research requests](../../../apps/desktop/src/agent/codex/relay.rs#L27-L35) have a separate 16 MiB transport ceiling. The two paths must be measured independently. |
| Editing | [Whole-file capture](../../../apps/desktop/src/workspace/research.rs#L695-L716) stops at 48 KiB of editable Markdown. [Replacement](../../../apps/desktop/src/agent.rs#L273-L274) and [group](../../../apps/desktop/src/workspace/review/changesets.rs#L6-L10) paths have their own 64 KiB limits. Groups currently cover 2–4 dependent files. | A better reader alone still leaves large-document edits blocked. Import staged differences directly and qualify the review, recovery and undo paths on large inputs. |
| Other routes | [OpenCode ACP](../../decisions/ADR-0032-opencode-acp.md) still uses host research. [Whole-document Review](../../decisions/ADR-0029-document-review.md) schedules verified batches separately. | Leave these and PDF correction on their existing contracts during the pilot. Ordinary Ask cannot guarantee exhaustive reading. |

**Windows incident.** The reported sequence is consistent with the final reply failing before Offish dispatched the next body read. A saved session is insufficient to reconstruct the CLI stdout that Offish parsed. The precise trigger remains unverified. [DC-33G](DOCUMENT_COLLABORATION.md#dc-33g-evidence--24-december-2026) tested synthetic streaming and strict refusal on Linux. It retained the same research protocol. Do not select the first or last embedded object, concatenate deltas, or treat a failed request as an executed read.

## What T3 Code actually does

Compared against [T3 Code main at 980e780](https://github.com/pingdotgg/t3code/commit/980e780445d0d963fb36b8cf86dc5ec2643d3b72). These are implementation observations for that revision.

| Area | T3 Code | Offish design implication |
| --- | --- | --- |
| Workspace | [RuntimePolicy](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/RuntimePolicy.ts#L155-L205) resolves a worktree or project root and further tracked folders. [The default](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/packages/contracts/src/providerPolicy.ts#L25-L43) is full access, subject to overrides. | Use the project layout and native session lifecycle. Keep Ask and Edit as the visible choices. No unrestricted host mode. |
| Cursor / Grok Build | [SDK options](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/packages/provider-cursor/src/server/adapter.ts#L237-L284) supply local cwd, extra dirs, settings sources and sandbox options. [The runner](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/packages/provider-cursor/src/server/CursorAgentSdk.ts#L743-L755) creates or resumes an agent. [Read and search events](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/packages/provider-cursor/src/server/adapter.ts#L1778-L1847) update the timeline. | Use typed events. Do not interpret text as a command channel. A tool event can arrive after the action, so it cannot enforce permission. |
| Cursor limitations | [T3's provider guide](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/docs/user/providers-grok.md#L3-L25) describes separate SDK sign-in and no Windows filesystem sandbox. Supervised and Auto can run without it. Auto-accept edits cannot start there. [The adapter](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/packages/provider-cursor/src/server/adapter.ts#L3835-L3845) reports no interactive approval API. | Do not assume SDK auto-review can enforce human approval, reuse the existing login or confine file tools. Verify all three independently. |
| Codex | [Mode mapping](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L858-L954) selects read-only, workspace-write or full access. Only workspace-write adds extra writable roots there. [Permission requests](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L751-L765) can include file reads and [reach the client](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L7680-L7736). | Ordinary in-scope reads should be prompt-free. The blanket claim that reads never need permission is too broad. [App Server read access](https://developers.openai.com/codex/app-server/) defaults to full read access if omitted. Restrict readable roots explicitly. |
| Checkpoints | [Capture](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/CheckpointCaptureService.ts#L74-L135) follows run settlement. [Repository capture](https://github.com/pingdotgg/t3code/blob/980e780445d0d963fb36b8cf86dc5ec2643d3b72/apps/server/src/orchestration-v2/CheckpointService.ts#L549-L564) checks for Git. | Post-turn rollback cannot prevent other apps or sync clients from seeing writes. Use the existing Offish pre-acceptance review for Git and ordinary folders. |

## Proposed architecture

### One private view per turn

Offish enforces which saved files exist in the view. The harness decides which of those files to open, search or revisit. It gets stable relative paths, the question, selected passages and explicit attachment paths. No model-authored JSON request, host excerpt round trip or full-document echo is required for a native file operation.

| Capability | Ask | Edit |
| --- | --- | --- |
| Read, list and search eligible saved files in all added roots | Native, no repeated permission prompts | Same |
| Create or modify documents | No writable document view | Only the private working view |
| Execute commands | Only isolated local tools needed for research | Same, plus tools needed to edit private files |
| Write live files, change permissions, run external side effects | Denied | Denied |
| Publish results | Answer with evidence | Answer and a pending Offish review |

**Why a private view.** A direct bind of a real folder makes its excluded contents reachable. A writable live folder followed by revert breaks Reject. A Git worktree alone omits ordinary non-Git documents and may share repository state. Start with disposable filtered copies for correctness. A read-through filtered filesystem with a private write layer is a later performance option if copying proves expensive. An SDK callback alone cannot cover commands, helpers or background tools.

This explicitly reopens [ADR-0033](../../decisions/ADR-0033-workspace-research.md)'s objection to replicas. Copies increase local disclosure, space, startup time and revocation complexity. They give a turn a stable input and keep the provider's native file interface. Measure these costs against the mediated route before adopting a default. Never silently narrow the input set, truncate a file, or expose a live folder because preparation failed.

1. **Prepare.** Use the current confined opener and ignore rules to enumerate authorized saved Markdown and text across added roots. Start with today's eligible research types. Show unsupported or inaccessible items and offer the existing explicit attachment route where appropriate. Add formats through their own document contracts. Exclude private Offish data, hidden paths, ignored entries, secrets covered by policy, repository metadata, links, reparse points, special files and provider configuration. Do not copy a directory recursively and filter afterward. Refuse ambiguous identities and case collisions. No hard links to originals. Keep unsaved drafts out unless the user explicitly supplies a selection.
2. **Capture.** Preserve relative paths under stable virtual root aliases. Give the primary root as cwd and the others as extra authorized directories, or use one synthetic parent with separate root folders. Keep a host-only manifest of grant generation, root and parent identities, paths, revisions, content hashes and original bytes or immutable preimages. Verify stable reads before exposing the view. A file arriving later belongs to a later snapshot. Distinguish the saved revision from any open dirty tab.
3. **Run.** Place the private view outside added and synced folders with private permissions. The provider process and descendants must have no route to live roots, sibling chats, recovery data, host credentials or unrestricted network tools. Protect the baseline from the agent. Give Ask a read-only mount and separate disposable scratch. Edit gets an independent writable copy or copy-on-write layer. Isolate model-controlled commands from provider login material, session files and the authenticated transport. Disable workspace hooks, automatic project configuration, ambient MCP servers, plugins, background indexing/upload and unapproved extensions. Prove what the harness loads before a prompt. Existing workspace instructions may guide content within policy and cannot grant tools.
4. **Observe.** Normalize start, read, search, command, file change, progress, completion, failure and cancellation events with stable IDs. Show relative path, status, relevant range when available and elapsed time. Deduplicate replayed events. Redact secrets and avoid persisting raw tool output, prompts or reasoning in diagnostics. Separate a reported tool call from a successful read and from verified evidence. Bind citations to captured text and validate quoted lines against that revision. If coverage is unknown say so. Keep explicit exhaustive Review available.
5. **Stop.** On completion stop and drain the tool process tree, freeze the view and compute a host-side diff against the protected baseline. A provider summary, patch event or Git status alone is insufficient. Reject late events. On crash, cancellation, timeout, scope revocation, provider failure or incomplete enumeration, discard unpublished work and retire uncertain sessions. Clean up after restart. Persist only validated pending proposals and required recovery records privately. No automatic application.

### From private writes to Accept or Reject

- Import final bytes as untrusted candidates. Compare all changed paths, including new files, against the baseline. Resolve paths through the authorized root again. Detect symlinks, hard links, reparse points, aliases, path replacement and unsupported metadata changes without following them. Excluded files must never be treated as available creation targets. Do not read arbitrary host paths named by a provider.
- First allow edits to saved Markdown and new Markdown files in existing eligible folders. Respect selected ranges, creation destination, protected front matter and existing document rules. Reject hidden writes, deletes, moves, binaries, unexpected extra files, unsupported dependencies or mixed groups as a unit with a reason. Do not silently drop part of the diff. Add new operations only when review and recovery support them.
- Use captured before/after bytes to derive exact hunks locally. Bypass the old research capture and model replacement exchange. A one-line edit in a 1 MiB file must work. Audit all downstream byte checks, prompt and IPC sizes, hunk generation, creation, history, journal and undo. Carry large payloads in private staged storage by validated ID when necessary. Page the preview without hiding changes. Preserve existing file support boundaries and avoid new cumulative token quotas.
- Reuse [hunk review](../../../apps/desktop/src/workspace/review.rs#L539-L594), [exclusive creation](../../../apps/desktop/src/agent/creation.rs#L115-L170) and [journaled groups](../../../apps/desktop/src/workspace/review/changesets.rs#L130-L185). Accept or reject independent hunks where safe. Keep dependent groups all-or-nothing within the supported 2–4 files until a separate expansion is validated. Reject leaves originals untouched. Never ask users to undo rejected writes.
- On preview and acceptance, recheck scope, exclusions, source revisions, target identities, creation vacancy, dirty buffers and dependencies. A native read trace may be incomplete. Initially revalidate the eligible input manifest, including membership, before publishing any change. An unrelated change may force a refresh. Narrow this later only with reliable dependency evidence. Mark stale answers with the revision used. Never overwrite intervening work. Revalidate selected hunks and dependencies after partial acceptance.
- Offish is the only publisher. Retain revision checks under the existing locks, preimages, exclusive creation, journaled recovery, checkpoint and revision-checked undo. No Git side effects. Multi-file publication remains recoverable with per-file atomicity where supported. Other programs may see intermediate states only after acceptance.

### Sessions and revocation

Use the existing provider/account, chat, generation and workspace binding. Add the route, effective tool policy, root mapping and scope epoch. Start fresh on a route change, narrower permissions, changed roots, account switch or incompatible tools. A restored session must enter containment before startup or resume. Codex may resume work before a new turn overrides policy. Do not transfer handles between the CLI and SDK.

Pilot with fresh tool environments. Rebuild the view from saved files for each turn. Reuse an eligible session only after proving current paths, policy and accepted state survive resume. Retire a session that could believe rejected or partially accepted work is live. Preserve chat history and distinguish proposed, rejected and saved changes. On removal of a root or a change to exclusions, stop the running provider, invalidate grants and pending work, and rebuild before reuse. A snapshot changes the timing of revocation compared with per-read checks. Detect policy changes during a turn, test races and explain that already disclosed contents cannot be recalled.

### Provider and platform qualification

Extend [the adapter capability model](../../../apps/desktop/src/agent/provider.rs#L115-L162) with separate declarations for native reads, private writes, isolated commands, event reporting and session reuse. Resolve effective capabilities in Rust for the exact provider build, OS, account, model, route and current grant. Expose that result to the UI. Keep existing session storage, the review engine and the host research adapter behind the same turn lifecycle. Never combine native file tools with the old model-authored research protocol in a single turn.

- **Cursor on Windows first.** Compare the existing authenticated CLI using its own tools with an isolated SDK worker under the same test. Prefer the SDK for typed streaming if account login, model availability, usage, terms, packaging, cancellation and containment pass. Verify the supported login flow without copying CLI tokens, silently switching plans or requiring an API key. A CLI route is viable if it meets the same requirements. Never simply remove the deny list or allow all `tool_call` events. Audit the current [private home and Job](../../../apps/desktop/src/agent/cursor/windows.rs#L166-L214). [Jobs](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) manage process lifetime. They do not confine file access. [ADR-0026](../../decisions/ADR-0026-cursor-mediated-provider.md) records the Node startup failure under AppContainer. Test a packaged worker under [AppContainer](https://learn.microsoft.com/en-us/windows/win32/secauthz/appcontainer-isolation) or a genuinely isolated OS environment with access to the private view alone. If this fails, keep the mediated Windows route and report why. Windows Subsystem for Linux with host drives mounted does not meet the gate.
- **Cursor on Linux.** Extend the [bubblewrap](https://github.com/containers/bubblewrap) launcher with only the filtered view and required runtimes. The current CLI uses shared networking and a temporary credential file. Prove that agent commands cannot access either credential material or arbitrary network destinations. Until then qualify dedicated file tools only if other execution channels are demonstrably unavailable. A successful Linux test grants nothing on Windows.
- **Codex.** Keep App Server, ChatGPT sign-in and the existing [Responses relay](../../decisions/ADR-0011-linux-codex-network.md). Test the installed version's request and event schema. Set cwd and restricted readable roots explicitly. Use read-only for Ask and workspace-write only inside Edit staging. Keep temp and extra roots scoped. Enforce the outer Linux namespace or Windows AppContainer from process start, including on resume. Native search may require shell commands. Enable these only when the isolated command environment cannot access secrets, provider sockets, writable host state or arbitrary network. Update request handling, item filters, tool progress, relay sequencing and terminal response validation together. Decline requests that widen access.
- **OpenCode.** Preserve the current ACP integration. Qualify separately after a working native route proves the contract. A provider change keeps the current consented context transfer and starts an appropriately scoped session.

### Fallback and disclosure

Expose the actual route in chat, for example **Native workspace**, **Offish tools** or **Attachment only**. The notice must say which folders and file types are in scope, that the provider can inspect eligible saved contents, that a private copy may be created, and that only accepted changes reach the original files. Keep the existing root-level disclosure and reversible preference. Explain any new indexing or retention before enabling it. Distinguish user-authorized read access from an upload of every file.

Choose the qualified route before sending content. A native route stops with a visible explanation if the private workspace cannot start. Unqualified provider and platform pairings use their existing mediated routes. Never retry a dispatched turn through another route without the user's knowledge or present a partial answer as complete. No silent full-access fallback. Preserve the existing Review and attachment workflows during migration.

## Delivery plan and evidence required

[ADR-0035](../../decisions/ADR-0035-native-harness-pilot.md) authorizes these work packages alongside [DC-34 to DC-36](DOCUMENT_COLLABORATION.md#verification-and-release-rules). They do not change the accepted implementation sequence or authorize real-provider sends.

| Step | Work and dependencies | Exit evidence |
| --- | --- | --- |
| NH-01 · Reproduce and shorten the Windows path | Start with the same Cursor build, model, Ask, file mention and resume sequence on a synthetic contract. Add opt-in, content-free diagnostics at frame extraction, validation and host dispatch. Track frame types, result count and bytes, number of top-level values, parse offset, research operation, requested and actually returned ranges, continuation and coverage. Compare session events and final result without storing contract text. | Distinguish duplicate frames, repeated embedded objects, concatenated replies, prose, code fences, valid single requests and no body request. A failed parse never executes an ambiguous request. Reproduce the suspected Windows behavior or record precisely what remains unknown. |
| NH-02 · Interim Cursor relief | After NH-01, test sending a complete, explicitly attached saved document once as data on a fresh Cursor Ask or a fresh Edit requesting a new file when the verified input path can carry it. Avoid repeated payloads on resume. Distinguish sent from read. If size or provider capacity is uncertain, provide the existing reference route and show coverage. Test a genuine native tool protocol bridge if supported instead of inventing more reply syntax. | Small and large attachment results against the same questions. No new fixed research quota, paid retry, repeated outline loop or fabricated evidence. This route can ship separately if verified and approved. |
| NH-03 · Prove native access | In parallel with the interim route, use synthetic roots and compare the Cursor CLI and SDK on Windows and Linux. Run a Codex App Server control. Verify sign-in, permission behavior, actual tools, events, cancellation, process/network isolation and SDK distribution/license implications. | A provider × OS capability matrix with explicit failures. Choose a qualified runner per platform. No tool sees originals, credentials, protected files or another chat. Record the revised policy decision before any real workspace rollout. |
| NH-04 · Native Ask | After NH-03 qualification, build the private read-only view, adapter capability contract, lifecycle, evidence and UI. Preserve relative routes and explicit selections. | Ask answers a late-clause question from body text using native tools with zero JSON research rounds. Native activity is visible. No real file changes. Confirm access revocation and failure handling. |
| NH-05 · Reviewed Edit | Add a writable private layer, full diff import, local hunk generation and the existing publication mechanisms. Begin with a new comments file, then a targeted edit to a large existing file, then a dependent group. | Both Reject and Accept pass observed-disk tests. Verify undo, partial review, crash recovery and stale protection, including when a reference changes but the destination does not. |
| NH-06 · Qualify and roll out | Repeat the DC-34/35 quality and DC-36 recovery gates for each provider, platform and mode. Qualify each route independently. Follow ADR-0036 for Linux Codex. | Publish comparative measurements, supported versions and documented gaps. A downgrade starts a fresh compatible session and leaves pending work reviewable or explicitly stale. |

### Acceptance matrix

1. **Quality and cost.** Reuse the synthetic 50 KiB, 250 KiB and 1 MiB contracts, including repeated headings, conflicting exceptions, an indirect termination right, Unicode, a late annex, a long paragraph and an excluded canary. Add a body-only answer with no useful heading, an escaped JSON-heavy document, repeated basenames in two roots and a follow-up after changing the answer on disk. Compare identical prompts, accounts, models and versions across mediated and native paths. Test cold and resumed sessions. Record correct answers, verified citations, missing evidence, actual body access, CLI launches, tool calls, time to first useful read and answer, tokens where reported, private copy size and cleanup time. A successful turn alone does not count. Keep provider limits visible.
2. **Control.** Observe originals during the whole turn using filesystem events plus before and after identities, bytes and directory membership. Cover non-Git and Git roots, pending dirty drafts and synced folders. Exercise create, replacement, independent hunks, dependent edits, reject, cancel, stale file and new-name collision, process exit before and during publication, disk exhaustion and undo after an external edit. Require zero unauthorized writes, including transient ones. No publication after Reject or cancellation.
3. **Containment.** Use disposable canaries for ignored and hidden files, nested ignore rules, private storage, credentials, linked paths, Windows junctions and alternate streams, host home, other chats and extra roots. Check startup config, plugins, shell helpers, background jobs, network side effects, permission escalation, scope changes, symlink swaps and session replay. Observe from outside the provider. Any failed isolation test blocks that route.
4. **Regression.** Run the [repository validation sequence](../../../.codex/workflow.md#validation), focused protocol tests and native GUI checks on each target OS. Run signed-in tests only with authorization and synthetic inputs. Record unavailable checks separately.

### Decision impact

| Existing contract | Proposed treatment |
| --- | --- |
| ADR-0005, 0008, 0019, 0020, 0026, 0027, 0028, 0030 and 0033 | Amend the provisions that require host-only reads, controlled empty cwd, tool refusal, prompt envelopes and per-operation source checks for qualified native routes. Describe snapshot freshness and revocation explicitly. Preserve current rules on mediated routes. |
| ADR-0011, 0022, 0025, 0031 | Retain network, account/session, Windows and transfer protections. Record any transport changes and the new route binding. Review provider startup and resume together. |
| ADR-0002, 0010, 0029, 0032 and CHG-01/02 | Preserve publication, creation, whole-document Review and OpenCode contracts. Amend input size and proposal representation where the new diff path needs it. Defer OpenCode changes until separately qualified. |

ADR-0035 permits ephemeral filtered copies for qualification. Keep host-mediated tools on unqualified routes. Never write directly to a live workspace and revert rejected changes.

### Review baseline

On 24 December 2026 on Linux, seven targeted offline research tests and eight review/recovery tests passed. The research set used the scripted Cursor fixture, a local Codex relay, attachment paging, explicit inclusion, outline privacy, cancellation and revision checks. The review set covered revoked scope, exclusive creation, excluded targets, selected hunks, group staleness, undo and interrupted group recovery. No live provider, paid request, actual Windows session, T3 runtime or native workspace implementation was tested.

## Implementation evidence

24 December 2026 · Omarchy Linux x86_64 · [ADR-0035](../../decisions/ADR-0035-native-harness-pilot.md) · AI-01/02, WS-02, CHG-01/02, NFR-04.

### Available in the desktop build

- **NH-01** · Cursor still uses the approved CLI transport. An identical repeated result can dispatch once. Conflicting final frames and concatenated JSON commands fail before dispatch. Assistant deltas never authorize a request. Tests cover a prose prefix, fences, embedded braces, duplicate frames, different finals, unfinished output and combined replies. The Windows incident cannot be attributed to a particular frame without an observed trace.
- **NH-02** · Start a fresh Cursor chat, explicitly attach a saved Markdown or text document with `@`, then use Ask or Edit with no existing edit target. Revision-checked large attachments may go into the first stdin payload, including the original comments-file use case. The serialized envelope must fit the existing 4 MiB limit. Oversized or heavily escaped entries keep their reference IDs. Resumes, automatic context, selections and transfers do not enable this new path. No new cumulative research limit or automatic paid retry. Use `OFFISH_CURSOR_REFERENCE_ONLY=1` before launch to disable the new inclusion path. Small references keep their existing handling.
- **Review** · For a single new file based on large references, Offish reopens the referenced sources before preview and immediately before exclusive publication. A changed revision, missing source or revoked workspace blocks acceptance. Dismissing a stale proposal remains possible. The scripted 1 MiB contract produced the exact late notice in a proposed comments file. Accept, Reject and a changed contract were tested independently. This guard covers the large reference list. It does not record every ordinary research dependency.
- **Disclosure** · Model settings identify the workspace route using the Rust capability catalog. Cursor activity shows attachment delivery and research operations separately from answer text. Heading retrieval and receipt of a complete prompt do not prove model comprehension. The workspace notice explains that explicit files may be sent in full.

### Qualification by route

| Provider and platform | Evidence | Desktop access |
| --- | --- | --- |
| Cursor CLI, Linux | Scripted CLI frames, permissions, stdin, 1 MiB fresh Ask and Edit, resume, large range reads and diagnostics. No real CLI or SDK session. | Offish tools |
| Cursor CLI and SDK, Windows | Shared Rust adapter changes only. No Windows host, native boundary or authenticated trace tested. | Offish tools for CLI. No SDK route |
| Codex, Linux | Installed Codex 0.177.1 App Server with synthetic Responses. Native commands, fresh sessions, cancellation, private copy and reviewed publication demonstrated offline. | Native by default in ordinary Ask and Edit. Signed-in Ask and new-file Edit passed on the synthetic contract |
| Codex, Windows | AppContainer and runtime qualification of the new route outstanding | Offish tools |
| OpenCode, both platforms | Outside the pilot | Existing integration |

### Native Linux runner

The [runner](../../../apps/desktop/src/agent/codex/pilot.rs) uses the installed App Server and the authenticated Responses relay. Offline tests substitute deterministic responses using synthetic documents and no account. Each turn starts fresh with a private `/workspace`, disabled project instructions, empty MCP configuration and no Offish research tools. The external sandbox policy delegates enforcement to bubblewrap. The [command bridge](../../../apps/desktop/src/agent/codex/pilot/commands.rs) uses a second mount, network and process namespace. Only the private view and an explicit set of Omarchy tools and libraries are mounted there. Ask mounts the view read-only. Edit can write the copy. A shell command cannot use the provider relay or inherit the provider environment. The desktop build compiles and embeds the static shell bridge.

The [projection](../../../apps/desktop/src/workspace/research/projection.rs) walks the authorized grant with the confined opener, binds paths, directory identities, original bytes and revisions, and checks inputs again after copying, on completion, before preview and before acceptance. The host compares settled files after stopping the worker. Unsupported paths, deletions, links, extra files and protected-prefix changes invalidate the whole proposal. Native citations must match an exact saved line. The [review importer](../../../apps/desktop/src/agent/codex/pilot/review.rs) exercises exclusive creation, revision-bound proposals and the existing dependent group journal.

One run copied 1,060,053 bytes under two root aliases with repeated basenames. Each scenario took two synthetic Responses requests and one native command with start and completion events. No JSON research rounds occurred. Linux inotify observed no changes in the two flat original folders before acceptance. The Ask command also attempted a prohibited write. The timings below include runtime verification and helper compilation. They do not predict model latency, cost or accuracy.

| Scenario | Time through answer or preview | Cleanup | Observed result |
| --- | ---: | ---: | --- |
| Ask | 1,416 ms | 21 ms | Read the late notice and the second root. Verified the quote at line 53,003 and refused a wrong quote |
| Reject | 871 ms | 22 ms | No comments file appeared |
| Create | 725 ms | 13 ms | Exact preview published exclusively and undone |
| Amend | 762 ms | 2 ms | One character changed beyond 1 MiB. Restored the checkpoint |
| Group | 769 ms | 19 ms | New comments and amended terms accepted together and undone |

The additional tests cover cancellation with an active shell, stale source in a second root, nested exclusions, hidden and private files, provider instructions, revoked grants, symlinks, hard links and unsupported extra files. A cancelled command released its output descriptors. No temporary workspace survives ordinary teardown.

### Checks and remaining gates

Run the offline Linux qualification from the repository root with a compatible static Codex installation, its code-mode host, rustc and bubblewrap. The namespace and loopback checks need a host that permits local process isolation.

```sh
cargo test --locked --offline --no-default-features agent::codex::pilot -- --include-ignored --nocapture
cargo test --locked --offline --no-default-features cursor_workspace_includes
cargo test --locked --offline --no-default-features cursor_comments_require
```

All five Linux pilot tests passed including the two opt-in namespace tests. The default offline Rust suite passed 293 unit, 11 Markdown and 25 workspace tests with 28 ignored. All 17 Node test files passed. Clean dependency installation, editor build, headless WebKit route display, formatting, Cargo check and build, and diff whitespace checks passed. Clippy completed with existing project warnings. No Windows build was run.

For a Windows reproduction, use synthetic text and a debug build with `OFFISH_DEBUG_PROVIDER_SESSIONS=1`. Record the CLI version, model, route and the associated attempt in the private `provider-sessions.debug.ndjson`. Compare counts for assistant and final frames, conflicting results, extracted bytes, parsed byte offset, JSON value count and successful research dispatches. A heading-only operation has no returned body range. The trace omits prompts, request arguments containing text, file names, account secrets and replies. Disable the variable after diagnosis.

**Release qualification remains open.** The above measurements describe the initial offline runner. Live quality, platform-specific isolation beyond the tested host, durable pending review, independent hunk selection and wider recovery tests remain work for NH-06. See the desktop implementation below for the current route.

### Linux desktop isolation check · 25 December 2026

Use the [headless launcher](run-headless-session.py) for standalone WebKit probes. Run `python3 -B plans/phases/03-versioning-and-interoperability/run-headless-session.py COMMAND [ARGUMENT ...]` from the repository root. The [citation regression](check-citation-navigation.py) invokes it automatically. Start these scripts directly so the launcher can set a private runtime directory before D-Bus service activation. A separate session bus started with the desktop runtime can replace the desktop AT-SPI socket even if the probe changes its own runtime later.

After restoring the desktop accessibility service, the model settings probe and citation regression passed with the same desktop bus ID and socket inode before and after the checks. The citation regression received accessibility events. The debug Offish window opened on the regular desktop using a temporary profile and workspace with no startup output.

## Linux desktop integration · 25 December 2026

[ADR-0036](../../decisions/ADR-0036-codex-native-workspace.md) makes native tools the sole ordinary Codex workspace route on Linux. The host chooses the route and binds the account, model, effort and service tier. It rebuilds the view for each turn and sends recent eligible chat context for the same account, chat and roots. Earlier mediated session handles are never resumed. Transfers still require a matching source account and a consented preview. Dedicated Review, finding discussions and PDF correction retain their existing mechanisms.

- **NH-03/04** · The worker probes the isolated shell before dispatch, watches opened directories for exclusion changes and checks grant liveness during App Server I/O. Commands run offline with process limits. The private copy has a cleanup helper tied to the host pipe. Chat displays file availability, structured activity, answer text and reported usage. Only exact saved lines become navigable citations.
- **NH-05** · The final settled diff must pass as a unit. The importer constrains a selected edit to its original UTF-8 byte span, preserves protected headers and uses the existing editor, creation and group review controls. Pending review retains revisions, directory identities and the expected proposal. Offish rechecks the workspace before acceptance. A saved change elsewhere can invalidate the proposal. Closing the app discards pending review.
- **Scope** · Single-document edits use one trimmed hunk up to the editor limit. New files and groups keep their current size and count limits. Snapshot cost scales with saved workspace size. The command runtime targets Omarchy x86_64. The signed-in results are recorded below.

### Desktop verification · Omarchy x86_64

On 25 December 2026, the seven Linux native tests passed three consecutive runs with Codex 0.177.1 and synthetic Responses. The chat test covers the same workspace configuration, preparation, worker, polling and decision handlers used by the app. It substitutes account lookup and upstream responses. It checks same-account history and transfer eligibility, workspace isolation, command activity, late-line citations, creation, rejection after an external edit, modification of a large selected document, refusal of a tampered preview and group acceptance. The cleanup check verifies removal of the private copy on pipe closure before the relay directory is removed. An earlier parallel run encountered a transient executable-busy error during helper startup. Only this local launch can retry before provider dispatch.

The full offline suite passed 294 unit, 11 Markdown and 25 workspace tests with 29 ignored. All 17 frontend test files passed after a clean dependency install and bundle build. Rust formatting, desktop check, desktop build and diff whitespace checks passed. The compiler reported no warnings. Clippy completed with the existing 50 library and 70 test warnings including duplicates. The headless WebKit citation check passed, and the debug app opened on a temporary profile with no startup messages. Signed-in answers, live cost and Windows behavior were not tested.

### NH-04/05 · Full command output during Edit · 25 December 2026

The maintainer's signed-in Ask passed on the synthetic contract. Two Edit attempts to create `Comments.md` stopped with a protocol error. The saved chat had no server frames. An offline reproduction using Codex 0.177.1, a full-file `cat` and native `apply_patch` hit the same error at the 1 MiB stdio message check. A command completion carried 1,048,605 bytes of aggregated output in a 1,101,754-byte JSON line. The earlier targeted search returned only a single clause.

The Linux native runner now accepts command completion notifications up to 8 MiB to accommodate the App Server's output, JSON escaping and metadata. Above 1 MiB it validates the notification shape, skips the duplicate output and forwards only the thread, turn, item identity, type and status. Oversized requests and answers remain invalid. The reader scans each byte once and accounts for one line at a time. This does not change file access, model context, outgoing request limits or the review boundary. The harness can still truncate individual command results.

All eight native tests passed with simulated responses, including an unattached Edit that reads the large file and creates `Comments.md` through the patch tool. The test observed no writes to the original directories before acceptance and checked the exact text afterward. A separate parser regression covers escaped output, malformed JSON, request IDs and oversized assistant messages.

The standard Rust suite passed 295 unit, 11 Markdown and 25 workspace tests with four test threads. The first parallel run reported a busy turn in the history retention test, which also passed in isolation. All 17 frontend test files passed. Formatting, diff whitespace, desktop build and check passed. Clippy completed with the same warning counts as before.

### Signed-in Codex retest · Omarchy x86_64 · 25 December 2026

The maintainer confirmed that Edit succeeded after the command notification fix. The test chat records a completed retry after the two failures, and the synthetic workspace contains `Comments.md`. This covers Ask and new-file Edit on the 1.26 MB contract. The next live check is an in-place change in Annex Z. Reject it, verify the saved value in a follow-up, then accept a fresh proposal and restore the checkpoint.

## NH-03 through NH-06 · Native Linux Cursor

The maintainer requested ordinary native Cursor Ask and Edit by default. Implement native CLI file tools over the same filtered snapshots and reviewed publication as Codex. Reuse typed tool activity from the CLI stream, following the T3 Code adapter pattern above. Keep the existing account and model catalog. Use a fresh CLI home per turn and scope follow-up to the account, chat, roots and workspace route. Preserve the existing Windows route because its Job does not enforce filesystem isolation.

[ADR-0037](../../decisions/ADR-0037-cursor-native-workspace.md) records the route and containment decisions. The Cursor package runs in a mount namespace with the private view and disposable profile. A package that overlaps an added root or private Offish data is refused before CLI startup. Ask mounts the view read-only, and Edit sends its settled diff to the existing review workflow. Cursor's network connection serves the CLI. This route implements file tools and excludes shell, web and MCP tools.

The installed CLI started inside the namespace with synthetic credentials and no provider request. An offline probe read the final clause of a 1.1 MB Markdown contract, confirmed hidden and ignored files and the host directory were absent, observed the read-only mount reject a write, and imported a new file from the writable copy. The scripted CLI test passed through desktop chat, selected a catalog model, produced typed read and edit activity and a verified late-line citation, reused same-account history, and verified private creation through both Reject and Accept. The three focused Codex native tests passed with synthetic responses. The WebKit citation check passed with accessibility events.

The full serial Rust suite passed 297 unit, 11 Markdown and 25 workspace tests with 31 ignored. An earlier parallel run hit the intermittent busy-turn failure in the chat-history retention test. All 17 frontend test files passed. Formatting, diff whitespace, desktop build and check passed. Clippy completed with the existing warning set.

Signed-in Cursor behavior, service costs and Windows native isolation remain unverified. The current Windows Job cannot provide the filesystem boundary required for native file tools.


### DC-33J follow-up · Cursor tool event compatibility

A signed-in turn stopped on an invalid workspace tool event. Qualify the installed CLI's serialized tool envelope offline. Accept its call metadata alongside exactly one permitted operation. Keep ambiguous and disallowed tool events outside the native file policy.

The installed CLI's protobuf serializer produced `readToolCall` alongside `hookAdditionalContexts`, `toolCallId`, `startedAtMs` and `completedAtMs`. The previous parser required a single field and rejected this normal envelope. It now distinguishes those four metadata fields from tool operations. Parser tests passed for a large read, duplicate progress, ambiguous tool operations and shell refusal. Both offline native Cursor fixtures passed, including Ask with a verified citation and Edit with reviewed creation using metadata-bearing start and completion events.

The locked desktop build and formatting checks passed. The full serial Rust suite passed 298 unit, 11 Markdown and 25 workspace tests with 31 ignored. Signed-in prompts were outside this verification.

### DC-33J follow-up · Cursor tool selection

An Ask turn stopped on a disallowed tool. The saved failure omitted the operation, so the exact tool is unknown. The native launcher now uses Cursor's `--allowed-tools` option to request Read, Grep, Glob and LS in Ask. Edit also requests the native file edit tool. The prompt directs Cursor to open attachments with Read and report gaps when a tool is unavailable. The CLI option is internal and advisory. The filesystem boundary, permissions, stream checks and review rules still apply. Refusals identify common tool categories without storing provider-supplied names or arguments.

Offline checks used the installed and minimum supported CLI versions' own option parsers and header builders. Both produced the expected tool lists for both modes. The Linux native chat fixture checked the launch arguments, a cited Ask answer and reviewed edits and file creation. Unit tests cover tool lists and redacted errors. No signed-in request was sent. Server enforcement and the Windows native candidate remain unverified.

The full serial Rust suite passed 425 tests with 33 ignored after rerunning with the systemd user bus required by two PDF tests. Desktop build, check, formatting and diff checks passed. Clippy completed with existing warnings.

## Shared provider workspace runtime

[ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md) applies the common adapter pattern to native workspace turns. Extract the shared runtime and policy on the working Linux routes before extending Windows. Keep provider qualification separate from the refactor.

### Baseline coupling before DC-33K and DC-33L

| Area | Finding | Planned boundary |
| --- | --- | --- |
| Workspace lifecycle | Cursor imported task preparation, result types, citation verification and cleanup from Codex. Conversation staged native results through the Codex review module. Both adapters coordinated snapshot, launch and settlement. | Move the shared task, result, citation and review code into an Offish workspace runtime. Centralize projection, grant checks, shutdown before diff import, cleanup and settlement. Reuse the existing projection and publication primitives. |
| Provider protocol | Codex pilot defined the App Server reply schema and command notifications. Cursor maintained its CLI reply and progress parsers. | Keep schemas, protocol event decoding, provider launch requirements and sign-in with each connector. Connectors emit the shared activity and result types. Keep credential handling and any provider-specific transport or command policy inside the connector and runner boundary. |
| Route selection | Request configuration and the capability catalog identified native providers explicitly. The host-only `workspace_tools` switch sat in model settings. `Route::native` tracked legacy provider session continuity. | Resolve the workspace route once from operation, capabilities, instance, grant and qualified runner. Carry it on the prepared turn. Revalidate it at dispatch and use the same policy for disclosures and capability reporting. Keep route identity distinct from model settings and resumable session identity. |
| Dispatch and teardown | The adapter context contained both providers' private fields and exposed a Cursor-specific worker hook. Conversation selected providers and performed provider-specific approval checks. History knew native workspace keys by provider name. | Construct connectors at a single composition point. Keep account binding, resume validation and protocol-specific state within the connector. Use a shared worker lifetime contract that holds the turn lease through cancellation and cleanup. Centralize persisted route identities and retain compatibility with existing chat keys, generations, transfer previews, and bindings. |

### Refactoring sequence and acceptance

| Phase | Deliverable | Passing evidence |
| --- | --- | --- |
| DC-33K · Extract workspace ownership | Extract provider-neutral task preparation, snapshot lifecycle, result and citation checks, reviewed diff import and cleanup. Connect the existing Codex and Cursor runners through that lifecycle, with provider-specific launch and protocol code intact. | Neither connector imports the other's workspace code. Both Linux fixtures use the same host path and preserve exact citations, selected edits, creation, group review, Reject and Accept. Stale input, revocation, cancellation and process failure still discard unpublished writes. |
| DC-33L · Resolve routes through adapters | Define the common connector inputs, events and worker lifetime. Centralize registration and route resolution. A connector declares potential capabilities and launch needs. The host intersects them with the current operation, grant and qualified platform runner. Keep existing session identifiers and persisted context hashes readable. | Register a fixture connector and run it using its capability declarations. Conversation, route resolution, composer and review require no provider-specific changes. The route matrix covers current providers, Linux and Windows, Ask, Edit, dedicated workflows, unqualified runners and account changes. Test approval-to-dispatch revalidation, same-account history, migration and transfers, cancellation and lease draining, and a failure after native dispatch. |
| DC-33M · Qualify the shared Windows runner | Deferred. The AppContainer candidate blocked both installed providers at startup. When resumed, evaluate [native tools on a private copy](#dc-33m-deferred-windows-native-workspace-access) using provider permissions. | Test each connector independently. Demonstrate read-only Ask, private Edit, verified citations, Reject and Accept, and cancellation on Windows. Include junctions, reparse points, alternate streams, separate volumes, and host and credential canaries. Record observed access separately from OS-enforced guarantees. |

Run the existing native Codex and Cursor offline fixtures, mediated route and session regressions, Rust suite, frontend tests, and desktop builds for the refactor. Use the same synthetic-contract workflow on Windows when available. Run signed-in checks only with authorization. Record runtime versions, effective capabilities and outstanding platform evidence.

For DC-33L, the connector supplies its attachment budget and retains its approval, protocol session data, and retirement behavior behind the dispatch contract. Conversation keeps the authorized context, ledger identity, worker drain and lease. The registration fixture exercises connector-owned state and attachments through that same contract. The OpenCode account fixture must observe a completed turn and verify that an account change prevents transport from starting.

### DC-33K and DC-33L acceptance

Accepted on Linux. Codex and Cursor share snapshot settlement, worker draining and review. The common connector contract carries authorized context and attachments. Each connector owns its prepared approval, attachment policy, protocol state and session retirement. The registration fixture exercised a private session payload and a custom attachment budget through ordinary dispatch and completion. The OpenCode fixture completed a turn through the ACP adapter with an offline peer and verified that changing accounts stopped dispatch before a second transport launch. The unsigned Codex fixture approval also passed.

The offline Rust suite passed 307 unit tests, 11 Markdown tests and 25 workspace tests with 31 ignored in the default run. Separate runs passed two native Cursor fixtures, three native Codex fixtures and the OpenCode document access and review fixture. All 17 frontend test files passed. The frontend bundle, desktop check, desktop build, formatting and diff checks passed. Signed-in sessions and Windows behavior were outside this validation. Windows native qualification remains DC-33M.

### DC-33M candidate

The [Windows qualification runbook](../../../apps/desktop/src/agent/workspace/WINDOWS_QUALIFICATION.md) runs each case from a native PowerShell session under the regular user account. On Windows build 26200 with Rust 1.100.1 MSVC, both route checks, shared AppContainer access, projection scope, Job and descendant drain, and contained Codex version and projection passed. The second-volume check is pending because this machine has a single available filesystem drive.

Codex CLI 0.180.0 exits before App Server initialization because resolving its private `CODEX_HOME` fails inside AppContainer. Both Codex conversation cases are blocked at startup. Cursor CLI `2026.12.10-bbb5732` passes the host version check and its bundled Node starts in the offline AppContainer. The contained Cursor entry point then times out on its version check. Installed-provider qualification and signed-in testing remain pending. Ordinary Windows builds select mediated routes for both providers. [Upstream Codex issue](https://github.com/openai/codex/issues/45871)

The Windows regression run passed 269 Rust unit tests, 11 Markdown tests and 25 workspace tests, with 13 ignored. The ordinary Windows desktop build, frontend bundle, 129 frontend tests, formatting and whitespace checks passed. The Linux unit suite in WSL encountered missing Bubblewrap and converter prerequisites, so it did not supply a fresh Linux native qualification result.

### DC-33M deferred Windows native workspace access

**Deferred by the maintainer on 26 December 2026.** AI-01/02, WS-02, CHG-01/02, NFR-04. Keep the working Windows mediated route for Codex and Cursor. [DC-33U](UNIVERSAL_PROVIDERS.md) stays closed and DC-34 can proceed independently. Preserve Linux Bubblewrap isolation.

**Risk accepted for the proposed design.** The maintainer is willing to trust the installed provider and its native permission controls without an independent Offish OS sandbox around the Windows process. A private copy separates ordinary edits from the originals. The working directory alone cannot restrict file access. A faulty or compromised provider, or a tool allowed too much access, could read or change originals or unrelated files with the user's permissions, outside Offish review. Explain this risk to users before they enable native access. Reject can discard staged edits only.

**When this task resumes**, record the Windows exception to the independent isolation requirement in [ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md) and [ADR-0039](../../decisions/ADR-0039-universal-providers.md) before changing behavior. Distinguish this trust model from the AppContainer candidate above. Reuse the shared workspace lifecycle, one connector per provider and Windows platform services.

1. **Create a private copy.** For each authorized turn, snapshot only the granted workspace files. Record original revisions for comparison and conflict detection.
2. **Launch the installed provider normally.** Start Codex or Cursor under the Windows user account without wrapping the provider in AppContainer. Retain private provider state, a restricted environment and Windows Job cleanup.
3. **Set the working directory to the copy.** Set both process and provider session paths to the snapshot before any tools run. Check resumed sessions for stale paths.
4. **Configure native permissions.** Have each connector request read-only tools for Ask and writes scoped to the copy for Edit. Verify the effective settings and document any broader access. Keep mediated tools available when a connector cannot support these modes.
5. **Collect and validate changes.** After tool processes stop, compare the snapshot with its baseline. Validate every changed path and operation, including creations and deletions. Discard Ask changes and reject unsupported or out-of-scope changes.
6. **Show the existing Offish review.** Present the validated diff with the usual Accept and Reject controls. Verify the originals remain unchanged through preview and Reject.
7. **Publish only accepted changes.** Recheck grants and source revisions immediately before Offish applies the approved changes. Stop on conflicts and clean up the private copy on completion, rejection, cancellation or failure.

**Future verification.** Use disposable Windows fixtures for each provider. Repeat the three-line poem edit, verify the preview adds exactly three lines, reject once and accept once. Check Ask, cancellation, stale originals, out-of-scope access and process cleanup. Record provider versions, effective permissions and observed limits. Keep the mediated route selectable before dispatch and never retry a failed turn with broader permissions.
