# DC-33U · Universal AI provider runtime

**Highest priority, 26 December 2026.** The maintainer directed Codex to do all planning, implementation, correction, tests and acceptance. No Cursor handoff. Pause every other workstream, including DC-34, unrelated DC-33M experiments and feature work, until this is accepted. Resume here after any interruption. Continue through the next incomplete step without waiting for a new handoff. Keep the priority visible while platform evidence is outstanding.

[Decision 0039](../../decisions/ADR-0039-universal-providers.md) · [Phase 3](DOCUMENT_COLLABORATION.md) · AI-01/02, WS-02, CHG-01/02, NFR-03/04/06. Starting point `de27b74` on main, clean checkout. The maintainer reproduced Codex 0.180.0 failing to canonicalize CODEX_HOME before sign-in in AppContainer. The latest preflight diagnoses this but cannot restore chat. Choosing a default model cannot help a dead runtime.

## Intent to preserve

Build one integration architecture across providers and operating systems. A new provider supplies one connector or uses a compatible shared protocol. Adding a platform supplies services once. Neither addition should require a fork of conversation, review, permission or presentation logic. Restore Windows Codex as part of this design. Preserve Linux functionality, saved histories and existing document review. Scope includes all existing drivers, including experimental and offline ones at their actual capabilities. Do not invent support for another vendor or claim a macOS application port before the host exists.

Follow T3 Code's [provider rules](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/docs/internals/03_providers.md), [adapter contract](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/packages/provider-core/src/server/ProviderAdapter.ts) and [Codex adapter](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts). Adopt instance-scoped credentials and state, passive discovery, explicit capabilities, normalized events, shared contract tests, honest permission modes and ordinary child launch where appropriate. Translate those patterns into existing Rust/Tauri interfaces. No second Node server or new dependency. Reuse common ACP protocol handling for conforming agents. Keep OpenCode-specific setup separate. T3's coding permissions do not determine Offish document publication.

## Work and acceptance order

Use the [DC model table](DOCUMENT_COLLABORATION.md#model-assignments) and direct workflow. A/I/T = analysis, implementation, verification. Use one active model at a time. Record available substitutions in the checkpoint.

| ID | A/I/T | Work and exit test |
|---|---|---|
| U1 | H/M/H | Record the trust change, product priority and recovery plan. Audit ordinary, dedicated and native calls including preflight, catalog, sign-in, session resume, review, PDF and tests. Preserve converter isolation. |
| U2 | H/M/H | Consolidate connector registration, feature declarations, platform qualification, account eligibility, session rules and workspace routing. Use the same declarations for UI capabilities and dispatch. Select by operation, capabilities and grant. Prove with a synthetic connector and per-driver contract matrix including unsupported features. Keep existing keys and revalidate at send. |
| U3 | H/M/H | Share platform services for private environment, cwd, process supervision and shutdown. Use a cleared environment, private transient profile and explicit credential material. Use a Windows user Job for ordinary Codex and Cursor, keep OS-isolated native workspaces. Check no inherited credentials or real workspace cwd, handle paths with spaces, launch failure and descendants. Keep Linux privacy controls. |
| U4 | H/H/H | Exercise all Windows mediated Codex entry points through the same launch policy. Use a per-turn secret to authenticate local Responses traffic before upstream use. Keep the real token host-side, fixed upstream, cancellation and size limits. Use real Windows paths in thread start and resume. Test invalid, absent and duplicate authorization, cleanup, and a synthetic offline chat through the installed server. Keep native candidate isolated with no fallback. |
| U5 | M/M/H | Normalize availability and diagnostics at the connector boundary. Fail closed on a dead runtime and retain usable provider defaults on catalog-only failure. Exercise refresh, recovery, stale result, account changes, cancellation and review across connectors. Keep prompts, credentials and machine paths out of errors. |
| U6 | H/M/H | Review the entire diff against the trust decision and repeat focused negative tests. Run build, host, UI, platform and offline provider gates below. Fix failures, document limits, and keep incomplete rows open. Only lift the priority after recorded sign-off. |

## Validation and release

- Run repository workflow checks from root. Use npm clean install, build, Node tests, Cargo fmt, locked host tests with no default features, check, clippy, desktop build and git diff checks. Exercise ACP with its feature switch. Cross-compile ordinary and candidate Windows test targets when possible.
- On actual Windows, build the ordinary app and run the offline tests before testing a signed-in account. Include an installed 0.180.0 or later App Server, private home, version, initialize, model list, a synthetic turn with no live credentials, resumed chat and cleanup. Confirm real sign-in, model list and default, Ask, cited authorized reads, Edit preview with unchanged originals, Reject, Accept, cancel, restart and disconnect. Repeat applicable cases for Cursor. Use synthetic documents. Test unsupported operations before sending content.
- On Linux preserve qualified native Codex and Cursor Ask/Edit, mediated and dedicated routes, and ACP opt-in. Repeat identical acceptance scenarios on each supported pairing. Future systems implement platform services and pass the same contract before advertising support. No silent downgrade to unprotected native access.
- If an integrated path fails, disable that capability and diagnose it. Preserve user data and bindings. Revert only scoped implementation changes if rollback is required. Do not loosen permissions to make a test pass.

## Resume checkpoint

Read this section, ADR-0039 and the current diff first. Compare `git status --short`, `git diff`, `git diff --cached` and commits since `de27b74`. Preserve any concurrent changes. Update this section at each milestone with paths, tests and outstanding dependencies. A written plan, cross-build or passing synthetic provider alone does not establish live Windows acceptance.

**U6 in progress. Resume on a native Windows host.** The implementation is in the working tree. Windows runtime acceptance and signed-in testing are open. Keep the priority in place until the acceptance matrix is complete. Codex owns corrections directly. No change of model was available inside this session.

### Implementation map

| Step | Recorded outcome |
|---|---|
| U1 | Decision and priority recorded in the root instructions, plan index, master plan and phase documents. The user-facing trust boundary is in the Windows section of the root README. |
| U2 | `apps/desktop/src/agent/connector.rs` owns registration, capability routing and common lifecycle contracts. `agent/connector/*_driver.rs` owns Codex, Cursor, OpenCode and offline specifics. `agent/provider.rs` keeps stable account and history keys. Nine connector tests passed including synthetic declarations that override built-in identity, routing, cancellation, review and account changes. |
| U3 | `platform/linux.rs` shares namespace setup for mediated providers and a separate policy for private workspace commands. `platform/windows/{sandbox,provider}.rs` shares profile, environment, suspended launch and Job control. Codex and Cursor use that launcher in ordinary Windows builds. The isolated Windows candidate and converters continue using AppContainer. |
| U4 | `agent/codex/windows.rs` resolves new and legacy npm layouts. `agent/codex.rs` uses private cwd and state for initialization, discovery, fresh and resumed turns. `agent/codex/relay.rs` authenticates each mediated request before forwarding and rebuilds the allowed tool declarations. `agent/codex/tests.rs` drives installed 0.180.0 against a synthetic upstream. The restart tests exposed temporary thread IDs being treated as durable bindings. Only persistent threads now publish bindings and turn-only fixture access uses ephemeral dispatch. |
| U5 | `main.rs` exposes one `provider_models` command, matched by `conversation.mjs`. Startup failures block Send. A catalog failure permits default-model send where supported. OpenCode still requires explicit model selection. Provider-specific authentication flows, data formats, legacy history keys and sign-in controls remain separate. |

### U6 follow-up · Cursor reads the poem but cannot stage an edit

The maintainer reported a denied edit of an existing Markdown file in native Cursor chat. The matching chat was saved in Edit mode. The installed Linux CLI's symlink-safe writer reproduced the refusal offline because it traverses and verifies files through `/proc/self/fd`. Direct Node writes in the previous tests skipped that verification. Keep the scope of [ADR-0037](../../decisions/ADR-0037-cursor-native-workspace.md). Provide only the running CLI's descriptor directory in the Edit namespace, keep the rest of procfs absent and deny model tools direct access to proc paths. Preserve the Ask mount, private copy, tools policy, credential handling and review. Verify both a descriptor-based edit to an existing file and creation, then Reject and Accept on a disposable three-line document. Never grant unrestricted CLI approval.

Implemented in `apps/desktop/src/agent/cursor/workspace.rs`. Linux native Cursor Edit uses a read-only bind of `/proc/self/fd` and [Bubblewrap's PID 1 option](https://github.com/containers/bubblewrap/blob/main/bubblewrap.c) so the directory belongs to the process executing Node. Ask and the native Codex command sandbox keep procfs absent. No Windows launcher or model approval change is required.

On 26 December 2026 both focused tests failed before the fix with missing descriptor paths and passed after it. An independent temporary offline probe of the installed Cursor 2026.12.23-045d656 writer reproduced the verification refusal, then extended a three-line Markdown file to six lines and created another file inside the actual Offish namespace with Bubblewrap 0.13.1. The committed tests exercise the descriptor operations without depending on private CLI module names. Desktop chat with a scripted CLI verified citations, unchanged originals on preview and Reject, and six lines after Accept. Repeat with `cargo test --locked --no-default-features --lib agent::cursor::workspace:: -- --ignored --test-threads=1`. The follow-up also passed 347 Rust tests, 132 frontend tests, formatting, desktop check and build, and diff checks. Clippy completed with the existing warnings. A signed-in model turn remains a separate gate.

### Evidence and next actions

- Linux x86_64, 26 December 2026. Clean desktop npm install, bundle and 132 frontend tests passed. The installed Codex CLI was 0.180.0. All 17 selected offline integration tests passed including the four Windows regression scenarios below, native Codex and Cursor, staged review, restart, grants and cancellation. The simulated Cursor tests do not establish live CLI compatibility.
- Linux Rust verification passed with 311 unit, 11 Markdown and 25 workspace tests, plus 32 ignored by default. Run `cargo test --locked --offline --no-default-features -- --test-threads=2` with the host systemd user bus available for the PDF checks. The first sandboxed run lacked that bus and also reported a history lease error. Both full host reruns passed. The ACP feature run passed five tests plus four separately selected offline cases. Formatting, locked desktop check, build, Node tests, YAML parsing and whitespace checks passed. System Clippy completed with warnings, including existing type complexity and style findings.
- Repeating the restart case uncovered a second fixture issue. A polling reader swept a temporary evidence file before publication. A focused concurrent polling test failed with a missing file before the correction. `agent/native.rs` now holds the same directory lock for staging and publication as for cleanup. The focused case passed 20 repetitions. One installed App Server startup ended early under concurrent cross-build load when temporary storage also reached quota. After freeing temporary storage, all 20 consecutive restart and review cycles passed in a separate run. No product retries were added.
- Windows x86_64 GNU cross-checks from Linux passed with warnings denied for the ordinary and native candidate test targets, default desktop check and linking the ordinary library test executable. The latest link passed with incremental compilation disabled after clearing temporary cross-build caches. No Windows executable ran on Linux. No macOS host exists in this checkout. OpenCode remains Linux-only. No new application dependency.
- Use [Windows qualification](../../../apps/desktop/src/agent/workspace/WINDOWS_QUALIFICATION.md#ordinary-windows-provider-regression-dc-33u) first on Windows. The Windows job in `.github/workflows/phase-1.yml` installs the SHA-512 pinned 0.180.0 x64 package into a temporary path with spaces. It must report three profile, installation and Job checks and four offline App Server scenarios. The workflow has not run on this local change. Do not equate cross-compilation with that gate.
- After those checks, build and launch the standard desktop, test with a disposable workspace and an authorized account, and record each row below. Record the OS, package version, build, pass or failing step and sanitized diagnostic. Never commit tokens, raw prompts, personal paths or the contents of provider state. A failed gate takes priority over all subsequent feature work. Reproduce in a focused fixture, correct the shared layer or connector responsible, repeat the gate and update this checkpoint.

| Remaining gate | Status |
|---|---|
| Native Windows MSVC build, ordinary suite and seven focused checks using Codex 0.180.0 | Awaiting Windows |
| Windows Codex sign-in, discovery, default, Ask, cited read, Edit preview with original unchanged, Reject, Accept, cancel, restart and disconnect | Awaiting Windows and authorized account |
| Windows Cursor ordinary route, equivalent supported scenarios and account cleanup | Awaiting Windows and authorized account |
| Linux live verification of supported routes for Codex, Cursor and opt-in OpenCode | Awaiting authorized live tests |
| Final acceptance | Review the evidence above, update this checkpoint and remove the temporary priority notices together. Native Windows workspace access stays separately gated by DC-33M. |


### Reproduce offline Linux checks

Use the repository prerequisites for the Omarchy native runner, installed Codex, OpenCode, Bubblewrap and converter checks. These commands exercise local fixtures only. Do not select all ignored tests because others use live accounts.

```sh
cargo test --locked --no-default-features --lib -- --ignored --test-threads=1 \
  agent::codex::pilot::tests:: agent::cursor::workspace:: \
  native_editing_keeps_review_decisions_across_restarts native_session_resumes_after_offish_restarts \
  grouped_amendments_cross_both_transports native_app_server_researches_after_resume_through_the_local_relay \
  pinned_answer_streams_before_the_final_completion pinned_binary_initializes_and_starts_an_ephemeral_thread_offline \
  sandbox_hides_the_workspace_and_refuses_direct_writes the_production_launcher_forwards_sixteen_requests_under_the_research_policy \
  pinned_research_turn_uses_the_production_transport_offline mediated_installed_server_discovery_and_resume \
  fresh_review_batches_use_ordinary_relay native_edit_forwards_complete_explicit_document_to_synthetic_relay
cargo test --locked --no-default-features --features acp-prototype --lib agent::acp
cargo test --locked --no-default-features --features acp-prototype --lib -- --ignored --test-threads=1 \
  cancellation_stops_a_peer_that_does_not_exit contained_peer_and_invalid_actions fake_handshake installed_console_import_is_disposable
```
