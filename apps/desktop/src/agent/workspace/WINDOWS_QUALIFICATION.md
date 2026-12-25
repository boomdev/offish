# Windows native workspace qualification

Start with the offline tests on a regular Windows account and use a disposable workspace with synthetic files. The desktop candidate enables native workspace mode for Codex only. Keep credentials, raw provider frames, and user document content out of the report.

## Prerequisites

- Windows 10 or 11 with AppContainer support
- The repository MSVC Rust toolchain
- Node.js, matching the current Windows CI job
- Codex CLI for Codex checks
- Cursor CLI for the Cursor startup probe
- For the separate-volume case, set `OFFISH_WINDOWS_SECOND_VOLUME` to an existing disposable folder on a second writable volume.

A fresh checkout needs dependency preparation before the compile and test commands:

```powershell
cargo fetch --locked
```

Record:

```powershell
[System.Environment]::OSVersion.VersionString
codex --version
cursor-agent --version
Get-PSDrive -PSProvider FileSystem | Select-Object Name, Root
```

Distinct failures to record:

- missing Codex or Cursor runtime
- AppContainer startup blocked
- contained CLI nonzero exit or invalid version
- probe executable could not start or could not read the private view
- process observation unavailable
- no second writable volume, reported as pending for that case only

## Compile the Windows tests first

```powershell
$env:RUSTFLAGS = "-Dwarnings"
cargo test --locked --no-default-features --no-run windows_workspace_
```

Expected: the test binary builds. Do not treat a successful compile as Windows qualification.

Discover the exact Windows test names:

```powershell
cargo test --locked --no-default-features -- --list | Select-String "windows_workspace_"
```

Every `--exact` filter below must match one of those names.

## Executable discovery

Offish resolves Codex from `OFFISH_CODEX_BINARY`, mise installs, `PATH`, or the npm vendor folders. It resolves Cursor from `OFFISH_CURSOR_BINARY`, `PATH`, or `%LOCALAPPDATA%\cursor-agent\cursor-agent.cmd`. The contained Cursor probe uses that same discovery, copies the CLI into a disposable runtime folder, and starts `node.exe` with the CLI `index.js` entry point. Installed-package permissions stay unchanged.

## Route checks

Ordinary Windows build, both providers stay mediated:

```powershell
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_default_route_stays_mediated -- --exact --nocapture
```

Expected output includes `running 1 test` and a pass. Codex and Cursor resolve to the mediated route.

Candidate feature build, Codex may resolve native and Cursor stays mediated:

```powershell
cargo test --locked --no-default-features --features windows-native-workspace-candidate agent::workspace::windows_qualify::windows_workspace_default_route_stays_mediated -- --exact --nocapture
```

Expected output includes `running 1 test`.

## Independent offline tests

Run each ignored test on its own. Every command must print `running 1 test`. A command that prints `running 0 tests` is not evidence.

```powershell
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_launch_and_access_policy -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_scope_rejects_links_and_streams -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_scope_second_volume -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_codex_launch -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_codex_offline_ask_edit -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_codex_cancellation -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_cancellation_drains_the_job -- --ignored --exact --nocapture --test-threads=1
cargo test --locked --no-default-features agent::workspace::windows_qualify::windows_workspace_cursor_startup -- --ignored --exact --nocapture --test-threads=1
```

Set the separate-volume folder before running that case. Replace the example path with your disposable folder. If you have one volume, record that case as pending.

```powershell
$env:OFFISH_WINDOWS_SECOND_VOLUME = "D:\Offish-qualification"
```

Expected outcomes:

- Access: the contained probe starts and reads the private view. Ask cannot write. Host and credential canaries stay unread. The host control reaches the local endpoint first. Loopback denial is local reachability evidence only.
- Scope: junction, case alias, alternate stream, hidden and ignored fixtures are created. Projection excludes the junction or refuses the snapshot. The projected contract has no extra stream. Case aliases produce one projected file or a refusal.
- Second volume: the host control reads a canary on a volume with a different identity, and the contained probe cannot. If no second writable volume exists, record that case as pending.
- Codex launch: contained `codex --version` succeeds and the synthetic contract is projected.
- Codex Ask/Edit: Conversation selects the native route, the synthetic upstream observes a file-tool result, the late citation is exact, a selected-range edit keeps surrounding bytes, Reject leaves originals unchanged, Accept uses workspace review validation, and a stale source refuses Accept.
- Cancellation: the helper writes a readiness file, cancel or job termination stops the process tree, descendant observation succeeds, the lease is released, and saved files stay unchanged.
- Cursor startup: missing runtime, blocked AppContainer startup, nonzero exit, and successful version output are distinct. Cursor stays unqualified unless startup succeeds.

The Cursor candidate stays unavailable while outbound network and credential boundaries for the real Cursor CLI remain unverified. A synthetic probe with the Cursor capability is not that evidence.

## Candidate desktop build

Build the Codex desktop candidate after the shared isolation and job tests, the Codex launch, Ask/Edit and cancellation tests, and both route checks pass. Record the second-volume result separately if you have one writable volume. Report Cursor startup separately so a Cursor failure does not hide the Codex results.

```powershell
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
$env:RUSTFLAGS = "-Dwarnings"
cargo build --locked --features desktop,windows-native-workspace-candidate
.\target\debug\offish.exe
```

This feature is temporary and build-only. There is no persistent app setting. In the candidate desktop, Codex chat should show the native workspace route. Cursor should remain on Offish tools.

Signed-in Ask, Edit, and Cancel checks use the existing Offish sign-in on a disposable workspace and stay under maintainer control.
