# Windows native workspace qualification

Run from native Windows PowerShell under a regular Windows user account. Use a disposable workspace and synthetic fixtures. A local editor window opened on the Windows checkout can run the PowerShell commands. Use WSL for Linux checks with a separate Cargo target directory. Keep credentials, raw provider frames, and user document content out of the report.

## Ordinary Windows provider regression (DC-33U)

Run the following on the standard build before considering native qualification. Use a disposable folder. These tests use installed Codex with a local synthetic upstream and require no sign-in. They exercise private profile cleanup, initialization, catalog, resumed Ask, authorized search and reads, and Edit proposals. The Windows CI job pins the previously failing 0.180.0 for regression coverage only.

```powershell
$env:RUSTFLAGS = '-Dwarnings'
cargo test --locked --no-default-features --lib mediated_windows_
cargo test --locked --no-default-features --lib -- --ignored --test-threads=1 mediated_installed_server_discovery_and_resume pinned_research_turn_uses_the_production_transport_offline native_edit_forwards_complete_explicit_document_to_synthetic_relay fresh_review_batches_use_ordinary_relay
```

Expect three profile, installation and process cleanup tests and four installed-runtime tests. Stop on any failure. Record the [DC-33U](../../../../../plans/phases/03-versioning-and-interoperability/UNIVERSAL_PROVIDERS.md) signed-in cases separately. Do not enable the native candidate for these checks.

### Ordinary desktop acceptance

Run the standard desktop bundle and Rust suite on Windows before signing in. Use the same CLI installation for the focused checks and desktop. From the repository root in PowerShell, check each exit status before continuing.

```powershell
Push-Location apps/desktop
npm ci --ignore-scripts --no-audit --no-fund
npm run build
node --test
Pop-Location
cargo test --locked --no-default-features
cargo build --locked -p offish
```

Use an authorized test account and a new disposable workspace with no existing chats or personal files. Repeat for Codex and Cursor in a clean chat. Record only the outcome, OS, build and CLI versions.

1. Make `notes.md` contain the single line `Delivery is on Tuesday.` and save it. Connect, open model settings and confirm discovery works. Send an Ask using the default where available and another using an explicit model. Confirm the route uses Offish tools.
2. Ask which day delivery is scheduled for and request a citation. Check the citation opens the correct file and line. Ask a follow-up after restarting Offish. Confirm a different chat does not inherit that conversation.
3. In Edit, request changing Tuesday to Friday. Verify the saved file is byte-identical while previewing and after Reject. Repeat, accept and verify that only the requested change was saved. Make another proposal, modify the source externally before acceptance and check that Offish protects the newer revision.
4. Cancel a running request and confirm no later output or proposal is applied. Check the provider process tree exits and the temporary profile is removed. Persistent chat state has its own lifecycle. Disconnect and confirm a new send requires reconnection.
5. If sign-in, model discovery or sending fails, capture the failed step and sanitized diagnostic. Distinguish an unavailable runtime, a failed catalog request and an account error. Do not retry by enabling the native candidate.

## Prerequisites

- Windows 10 or 11 with AppContainer support and the repository's Windows MSVC Rust toolchain.
- The installed Codex CLI and Cursor CLI Node package. Node.js is also needed to build the desktop bundle.
- Dependencies from `cargo fetch --locked` in a fresh checkout. For desktop builds, use the Windows npm installation in the Windows checkout.

Record the Windows build and installed versions. Offish resolves Codex from `OFFISH_CODEX_BINARY`, mise installs, `PATH`, or npm vendor folders. It resolves Cursor from `OFFISH_CURSOR_BINARY`, `PATH`, or the standard per-user Cursor CLI launcher. Record the version of the executable or package actually selected.

```powershell
[System.Environment]::OSVersion.VersionString
rustc -vV
codex --version
$cursorLauncher = Join-Path $env:LOCALAPPDATA 'cursor-agent\cursor-agent.cmd'
if (Test-Path -LiteralPath $cursorLauncher) { & $cursorLauncher --version }
Get-PSDrive -PSProvider FileSystem | Select-Object Name, Root
```

If the host control itself fails with WinSock 10013, or the execution environment blocks creating profiles, rerun from an ordinary Windows terminal. The host loopback control must succeed before the access test can establish AppContainer denial. Keep host and AppContainer policy unchanged.

## Run the offline suite

From the repository root, set `OFFISH_WINDOWS_SECOND_VOLUME` to an existing disposable folder on a different writable volume if available:

```powershell
$env:OFFISH_WINDOWS_SECOND_VOLUME = 'D:\Offish-qualification'
```

Run the [PowerShell test runner](Test-WindowsWorkspace.ps1):

```powershell
.\apps\desktop\src\agent\workspace\Test-WindowsWorkspace.ps1
$LASTEXITCODE
```

The runner compiles the library test binary with warnings denied, verifies the exact test names, and runs each case serially. It reports each named result and Cargo exit status. A failed case leaves later cases runnable. Without a second volume supplied, the table reports that case as pending. The runner exits nonzero if an executed test fails or its filter does not select exactly one test.

To run a single fixture, use the library target and exact test name:

```powershell
$env:RUSTFLAGS = '-Dwarnings'
$prefix = 'agent::workspace::windows_qualify::windows_workspace_'
cargo test --locked --no-default-features --lib -- --list | Select-String 'windows_workspace_'
cargo test --locked --no-default-features --lib "${prefix}codex_offline_ask_edit" -- --ignored --exact --nocapture --test-threads=1
$LASTEXITCODE
```

For the non-ignored route test, omit `--ignored`. Repeat it with `--features windows-native-workspace-candidate` to verify the candidate routing configuration.

## Evidence required

- Routes. Ordinary Windows builds select mediated for both providers. In the candidate configuration the route test allows native Codex and keeps Cursor mediated.
- Access. The contained probe starts and reads the private view. Ask cannot write. The host and credential canaries stay unread. The host control reaches the local endpoint first. Loopback denial establishes local reachability only.
- Scope. The projection excludes the junction or refuses the snapshot, excludes hidden and ignored files, and contains no alternate stream on the projected contract. Case aliases produce one projected file or a refusal. On a distinct second volume, the host reads the canary and the contained probe cannot.
- Lifetime. The helper signals readiness. Cancellation stops the root and descendant before the test releases the workspace. Record confirmed descendant termination and the conversation's lease and saved-file assertions.
- Codex. The mediated version and projection test passes. The sign-in preflight initializes App Server without an account. In the offline conversation App Server uses the production launch and relay, the synthetic upstream observes a file-tool result, the late citation is exact, a selected-range edit preserves surrounding bytes, Reject preserves originals, Accept uses workspace review validation, and stale-source Accept is refused. Cancellation must reach a running turn before it exercises the lease and cleanup assertions.
- Cursor. The installed CLI reports an accepted version on the host. The fixture copies the Node package to a disposable folder and grants read and execute access only on the copy. Bare Node and the Cursor version command each complete inside the Job within their respective deadlines. On failure report whether discovery, the host control, Node or the version command failed. Qualification also needs separate evidence for the real CLI's outbound network and credential boundaries.

## Candidate desktop build

Build the Codex desktop candidate after both route checks, the applicable shared isolation and Job tests, and the Codex launch, offline Ask/Edit and cancellation tests pass. Record the second-volume and Cursor results separately.

```powershell
npm.cmd --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm.cmd --prefix apps/desktop run build
$env:RUSTFLAGS = '-Dwarnings'
cargo build --locked --features desktop,windows-native-workspace-candidate
.\target\debug\offish.exe
```

This feature is temporary and build-only. Confirm the native workspace route in Codex chat and Offish tools in Cursor chat. The maintainer controls signed-in Ask, Edit, and Cancel checks using the existing Offish sign-in on a disposable workspace. Record the observed route, process cleanup and review results without live data.

## Installed provider results

On Windows build 26200, Codex CLI 0.180.0 passes the contained version check. App Server exits with code 1 before initialization when it cannot canonicalize the private `CODEX_HOME` inside AppContainer. At de27b74 this blocked all Windows Codex calls. DC-33U moves ordinary sign-in, discovery and turns to a private user Job. The native candidate still requires AppContainer. Re-run the sign-in preflight and offline cases with an AppContainer-compatible App Server before launching the desktop candidate. [Upstream Codex issue](https://github.com/openai/codex/issues/45871)

With Cursor CLI `2026.12.10-bbb5732`, the installed CLI version control and contained bare Node probe pass. The contained Cursor entry point times out during the offline version check. Re-run the startup case when a compatible CLI is available. Both native provider pairings remain unqualified. The separate-volume case is pending on this machine.
