# Windows native workspace qualification

Run from native Windows PowerShell under a regular Windows user account. Use a disposable workspace and synthetic fixtures. A local editor window opened on the Windows checkout can run the PowerShell commands. Use WSL for Linux checks with a separate Cargo target directory. Keep credentials, raw provider frames, and user document content out of the report.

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
- Codex. The contained version and projection test passes. The sign-in preflight initializes App Server without an account. In the offline conversation App Server uses the production launch and relay, the synthetic upstream observes a file-tool result, the late citation is exact, a selected-range edit preserves surrounding bytes, Reject preserves originals, Accept uses workspace review validation, and stale-source Accept is refused. Cancellation must reach a running turn before it exercises the lease and cleanup assertions.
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

On Windows build 26200, Codex CLI 0.180.0 passes the contained version check. App Server exits with code 1 before initialization when it cannot canonicalize the private `CODEX_HOME` inside AppContainer. This blocks the sign-in preflight, model lookup for existing accounts, ordinary mediated turns, and the offline native conversation cases. Re-run the sign-in preflight and offline cases with an AppContainer-compatible App Server before launching the desktop candidate. [Upstream Codex issue](https://github.com/openai/codex/issues/45871)

With Cursor CLI `2026.12.10-bbb5732`, the installed CLI version control and contained bare Node probe pass. The contained Cursor entry point times out during the offline version check. Re-run the startup case when a compatible CLI is available. Both native provider pairings remain unqualified. The separate-volume case is pending on this machine.
