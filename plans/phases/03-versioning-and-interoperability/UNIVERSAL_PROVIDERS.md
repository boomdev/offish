# DC-33U · Universal AI provider runtime

**Closed · 26 December 2026.** The maintainer accepted DC-33U and confirmed the shared connector architecture as the baseline for future provider and platform work. The priority hold is lifted.

[Decision 0039](../../decisions/ADR-0039-universal-providers.md) · [Phase 3](DOCUMENT_COLLABORATION.md) · AI-01/02, WS-02, CHG-01/02, NFR-03/04/06. Starting point `de27b74` on main, clean checkout. The maintainer reproduced Codex 0.180.0 failing to canonicalize CODEX_HOME before sign-in in AppContainer. The preflight at that revision diagnosed the failure but could not restore chat. Choosing a default model cannot help a dead runtime.

## Intent to preserve

Build one integration architecture across providers and operating systems. A new provider supplies one connector or uses a compatible shared protocol. Adding a platform supplies services once. Neither addition should require a fork of conversation, review, permission or presentation logic. Restore Windows Codex as part of this design. Preserve Linux functionality, saved histories and existing document review. Scope includes all existing drivers, including experimental and offline ones at their actual capabilities. Do not invent support for another vendor or claim a macOS application port before the host exists.

Follow T3 Code's [provider rules](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/docs/internals/03_providers.md), [adapter contract](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/packages/provider-core/src/server/ProviderAdapter.ts) and [Codex adapter](https://github.com/pingdotgg/t3code/blob/9db2dcf5c60648802876e0a86fe7570b30ef0f4c/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts). Adopt instance-scoped credentials and state, passive discovery, explicit capabilities, normalized events, shared contract tests, honest permission modes and ordinary child launch where appropriate. Translate those patterns into existing Rust/Tauri interfaces. No second Node server or new dependency. Reuse common ACP protocol handling for conforming agents. Keep OpenCode-specific setup separate. T3's coding permissions do not determine Offish document publication.

## Work and acceptance order

Planned assignments follow the [DC model table](DOCUMENT_COLLABORATION.md#model-assignments). A/I/T = analysis, implementation, verification. Codex owned delivery and acceptance throughout.

| ID | A/I/T | Work and exit test |
|---|---|---|
| U1 | H/M/H | Record the trust change, product priority and recovery plan. Audit ordinary, dedicated and native calls including preflight, catalog, sign-in, session resume, review, PDF and tests. Preserve converter isolation. |
| U2 | H/M/H | Consolidate connector registration, feature declarations, platform qualification, account eligibility, session rules and workspace routing. Use the same declarations for UI capabilities and dispatch. Select by operation, capabilities and grant. Prove with a synthetic connector and per-driver contract matrix including unsupported features. Keep existing keys and revalidate at send. |
| U3 | H/M/H | Share platform services for private environment, cwd, process supervision and shutdown. Use a cleared environment, private transient profile and explicit credential material. Use a Windows user Job for ordinary Codex and Cursor, keep OS-isolated native workspaces. Check no inherited credentials or real workspace cwd, handle paths with spaces, launch failure and descendants. Keep Linux privacy controls. |
| U4 | H/H/H | Exercise all Windows mediated Codex entry points through the same launch policy. Use a per-turn secret to authenticate local Responses traffic before upstream use. Keep the real token host-side, fixed upstream, cancellation and size limits. Use real Windows paths in thread start and resume. Test invalid, absent and duplicate authorization, cleanup, and a synthetic offline chat through the installed server. Keep native candidate isolated with no fallback. |
| U5 | M/M/H | Normalize availability and diagnostics at the connector boundary. Fail closed on a dead runtime and retain usable provider defaults on catalog-only failure. Exercise refresh, recovery, stale result, account changes, cancellation and review across connectors. Keep prompts, credentials and machine paths out of errors. |
| U6 | H/M/H | Review the entire diff against the trust decision and repeat focused negative tests. Run build, host, UI, platform and offline provider gates below. Fix failures, document limits and record maintainer sign-off. |

## Validation and release

- Run repository workflow checks from root. Use npm clean install, build, Node tests, Cargo fmt, locked host tests with no default features, check, clippy, desktop build and git diff checks. Exercise ACP with its feature switch. Cross-compile ordinary and candidate Windows test targets when possible.
- On actual Windows, build the ordinary app and run the offline tests before testing a signed-in account. Include an installed 0.180.0 or later App Server, private home, version, initialize, model list, a synthetic turn with no live credentials, resumed chat and cleanup. Confirm real sign-in, model list and default, Ask, cited authorized reads, Edit preview with unchanged originals, Reject, Accept, cancel, restart and disconnect. Repeat applicable cases for Cursor. Use synthetic documents. Test unsupported operations before sending content.
- On Linux preserve qualified native Codex and Cursor Ask/Edit, mediated and dedicated routes, and ACP opt-in. Repeat identical acceptance scenarios on each supported pairing. Future systems implement platform services and pass the same contract before advertising support. No silent downgrade to unprotected native access.
- If an integrated path fails, disable that capability and diagnose it. Preserve user data and bindings. Revert only scoped implementation changes if rollback is required. Do not loosen permissions to make a test pass.

## Acceptance record

The maintainer confirmed all eight ordinary Ask and Edit cases below and explicitly closed DC-33U. Commit `9cab0e6` contains the provider implementation and Linux Cursor fix. Commit `0db6cb5` contains the CI corrections. Future integrations follow [ADR-0039](../../decisions/ADR-0039-universal-providers.md).

Both platforms use the same connector for each provider. For authorized workspace chat, Linux runs native tools on a private snapshot. Standard Windows builds let the provider request scoped content through Offish and return proposals. Offish checks changes and applies only accepted proposals on both routes.

### Maintainer verification · 26 December 2026

| Operating system | Provider | Ask | Edit |
|---|---|---|---|
| Linux | Codex | Passed | Passed |
| Linux | Cursor | Passed | Passed |
| Windows | Codex | Passed | Passed |
| Windows | Cursor | Passed | Passed |

This resolves the reported Windows Codex connection blocker and Linux Cursor editing failure for ordinary use. The report did not specify exact provider versions, individual review actions, or the experimental Windows native workspace build. Keep those claims separate.

### CI follow-up

[Run 52012423237](https://github.com/boomdev/offish/actions/runs/52012423237) on `9cab0e6` built the Windows desktop and passed six of seven focused checks. The research fixture failed before contacting App Server. Linux failed the OpenCode account-switch fixture and PDF rendering prerequisite. The three Windows profile, installation and Job checks passed, along with discovery and resume, document delivery and review. The fourth App Server case stopped when the saved root did not open.

- The research test now uses the desktop folder picker’s canonical root handling. An aliased temporary path reproduced the exact failure on Linux before the correction and passed afterwards. The actual alias on the Windows runner was not logged.
- OpenCode’s ACP launcher now mounts the host’s `/lib64` read-only when available. The previous mapping to `/usr/lib` prevented Python from starting in a simulated Ubuntu multiarch layout. The account-switch test passed under that layout with the correction.
- The Ubuntu job now installs `poppler-utils` for `pdfinfo` and `pdftoppm`. Production workspace validation and the CI test selection are unchanged.

Local follow-up passed 347 Rust tests with DOCX isolation required, all four installed Codex regression cases, the aliased path repeat, four ACP offline cases and the simulated Ubuntu loader check. Formatting, workflow YAML, desktop check, build and diff checks passed. Clippy completed with warnings. Both Windows and Linux jobs passed in [run 52014354368](https://github.com/boomdev/offish/actions/runs/52014354368) on `0db6cb5`.

### Implementation map

| Step | Recorded outcome |
|---|---|
| U1 | The root instructions and plans now point to the accepted architecture. Temporary priority notices were removed at closure. The user-facing trust boundary is in the Windows section of the root README. |
| U2 | `apps/desktop/src/agent/connector.rs` owns registration, capability routing and common lifecycle contracts. `agent/connector/*_driver.rs` owns Codex, Cursor, OpenCode and offline specifics. `agent/provider.rs` keeps stable account and history keys. Nine connector tests passed including synthetic declarations that override built-in identity, routing, cancellation, review and account changes. |
| U3 | `platform/linux.rs` shares namespace setup for mediated providers and a separate policy for private workspace commands. `platform/windows/{sandbox,provider}.rs` shares profile, environment, suspended launch and Job control. Codex and Cursor use that launcher in ordinary Windows builds. The isolated Windows candidate and converters continue using AppContainer. |
| U4 | `agent/codex/windows.rs` resolves new and legacy npm layouts. `agent/codex.rs` uses private cwd and state for initialization, discovery, fresh and resumed turns. `agent/codex/relay.rs` authenticates each mediated request before forwarding and rebuilds the allowed tool declarations. `agent/codex/tests.rs` drives installed 0.180.0 against a synthetic upstream. The restart tests exposed temporary thread IDs being treated as durable bindings. Only persistent threads now publish bindings and turn-only fixture access uses ephemeral dispatch. |
| U5 | `main.rs` exposes one `provider_models` command, matched by `conversation.mjs`. Startup failures block Send. A catalog failure permits default-model send where supported. OpenCode still requires explicit model selection. Provider-specific authentication flows, data formats, legacy history keys and sign-in controls remain separate. |
| U6 | The maintainer accepted all eight ordinary Ask and Edit cases. Windows and Linux CI passed after the corrections above. |

### U6 follow-up · Cursor reads the poem but cannot stage an edit

The maintainer reported a denied edit of an existing Markdown file in native Cursor chat. The matching chat was saved in Edit mode. The installed Linux CLI's symlink-safe writer reproduced the refusal offline because it traverses and verifies files through `/proc/self/fd`. Direct Node writes in the previous tests skipped that verification. Keep the scope of [ADR-0037](../../decisions/ADR-0037-cursor-native-workspace.md). Provide only the running CLI's descriptor directory in the Edit namespace, keep the rest of procfs absent and deny model tools direct access to proc paths. Preserve the Ask mount, private copy, tools policy, credential handling and review. Verify both a descriptor-based edit to an existing file and creation, then Reject and Accept on a disposable three-line document. Never grant unrestricted CLI approval.

Implemented in `apps/desktop/src/agent/cursor/workspace.rs`. Linux native Cursor Edit uses a read-only bind of `/proc/self/fd` and [Bubblewrap's PID 1 option](https://github.com/containers/bubblewrap/blob/main/bubblewrap.c) so the directory belongs to the process executing Node. Ask and the native Codex command sandbox keep procfs absent. No Windows launcher or model approval change is required.

On 26 December 2026 both focused tests failed before the fix with missing descriptor paths and passed after it. An independent temporary offline probe of the installed Cursor 2026.12.23-045d656 writer reproduced the verification refusal, then extended a three-line Markdown file to six lines and created another file inside the actual Offish namespace with Bubblewrap 0.13.1. The committed tests exercise the descriptor operations without depending on private CLI module names. Desktop chat with a scripted CLI verified citations, unchanged originals on preview and Reject, and six lines after Accept. Repeat with `cargo test --locked --no-default-features --lib agent::cursor::workspace:: -- --ignored --test-threads=1`. The follow-up also passed 347 Rust tests, 132 frontend tests, formatting, desktop check and build, and diff checks. Clippy completed with the existing warnings. The maintainer subsequently confirmed live Cursor Edit on Linux.

### Verification evidence

- Linux x86_64, 26 December 2026. Clean desktop npm install, bundle and 132 frontend tests passed. The installed Codex CLI was 0.180.0. All 17 selected offline integration tests passed including the four Windows regression scenarios below, native Codex and Cursor, staged review, restart, grants and cancellation. The simulated Cursor tests do not establish live CLI compatibility.
- Linux Rust verification passed with 311 unit, 11 Markdown and 25 workspace tests, plus 32 ignored by default. Run `cargo test --locked --offline --no-default-features -- --test-threads=2` with the host systemd user bus available for the PDF checks. The first sandboxed run lacked that bus and also reported a history lease error. Both full host reruns passed. The ACP feature run passed five tests plus four separately selected offline cases. Formatting, locked desktop check, build, Node tests, YAML parsing and whitespace checks passed. System Clippy completed with warnings, including existing type complexity and style findings.
- Repeating the restart case uncovered a second fixture issue. A polling reader swept a temporary evidence file before publication. A focused concurrent polling test failed with a missing file before the correction. `agent/native.rs` now holds the same directory lock for staging and publication as for cleanup. The focused case passed 20 repetitions. One installed App Server startup ended early under concurrent cross-build load when temporary storage also reached quota. After freeing temporary storage, all 20 consecutive restart and review cycles passed in a separate run. No product retries were added.
- Windows x86_64 GNU cross-checks from Linux passed with warnings denied for the ordinary and native candidate test targets, default desktop check and linking the ordinary library test executable. The latest link passed with incremental compilation disabled after clearing temporary cross-build caches. No Windows executable ran on Linux. No macOS host exists in this checkout. OpenCode remains Linux-only. No new application dependency.

The [Windows runbook](../../../apps/desktop/src/agent/workspace/WINDOWS_QUALIFICATION.md#ordinary-windows-provider-regression-dc-33u) covers ordinary regression checks. DC-33M covers native Windows workspace qualification separately. Live OpenCode testing falls outside this acceptance.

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
