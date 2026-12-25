# Cursor correction 4 · Resume Windows native workspace qualification

Continue the [original handoff](WINDOWS_NATIVE_WORKSPACE_HANDOFF.md) and [correction 3](WINDOWS_NATIVE_WORKSPACE_CORRECTION_3.md) under [ADR-0038](../../decisions/ADR-0038-shared-provider-workspace-runtime.md). Requirements DC-33M, AI-01/02, WS-02, CHG-01/02, NFR-03/04. Metrics task `721c8d56-3b3c-414c-995c-78635810311a`, package `windows-native-workspace`. Review baseline is `79de0c646ae118ff8695d576319ce45688884db8` with a clean index and worktree. Preserve both assigned commits and any subsequent user edits. Return the correction as a working-tree diff under the [Cursor executor rule](../../../.cursor/rules/executor.mdc).

## What Codex verified on Windows

Commit `431bd36` scoped Linux fixtures and helpers to Linux and made the review symlink test portable. Commit `79de0c6` changed private AppContainer home permissions, staged Codex helpers, adjusted Cursor's Node arguments, canonicalized the turn-private path, and updated the launcher and Job probes. Formatting and commit whitespace checks passed. The Windows MSVC test build passed with `RUSTFLAGS=-Dwarnings`. Cargo separately warned that `libc` is an unused manifest dependency on Windows. The test binary listed all nine expected test names.

The following results are from Windows build 26200, Rust 1.100.1 MSVC, Codex CLI 0.180.0 and Cursor CLI `2026.12.10-bbb5732`. Each executed qualification command selected one unit test. The tests that need AppContainer profiles or loopback used normal Windows user permissions. In the restricted command environment the host loopback control failed with WinSock 10013 and AppContainer setup also failed. The same shared access, Job drain and Codex version checks passed in the normal user context.

| Check | Result |
| --- | --- |
| Ordinary and candidate route tests | Passed in both build configurations |
| Shared AppContainer launch and access policy | Passed |
| Junction, stream and projection scope | Passed |
| Contained descendant and Job drain | Passed |
| Contained Codex version and projection | Passed |
| Codex offline Ask/Edit | Failed. The App Server closed its connection before the request finished |
| Codex cancellation | Failed. The native runner never signalled readiness within 15 seconds |
| Cursor contained startup | Failed. The version probe timed out with empty stdout and stderr |
| Second volume | Pending. Only one filesystem drive was available to the review session |
| Candidate desktop and signed-in testing | Pending the Codex offline suite |

The standard Rust unit suite returned 259 passed, 10 failed and 12 ignored. The failures were the two existing Windows Codex relay/profile tests (sandbox preparation), the connector route matrix (Linux-only command capability expectation), and seven cases involving fixture workspace roots: the registered connector fixture, two agent review tests, export, and three changeset review/recovery tests. The Markdown integration suite returned 9 passed and 2 failed. Its two byte-sensitive tests embed pilot documents checked out as CRLF, and the tests construct CRLF again from the embedded bytes. Git on this machine reports `i/lf w/crlf` for both documents and `core.autocrlf=true`. The workspace integration suite returned 21 passed, 4 failed and 1 ignored under both command contexts. Its failures report recovery directory privacy or unavailable private history.

## Execute the runbook in the Windows user session

1. Open the Windows checkout in a **local Cursor window**, with the WSL remote connection closed for this work package. Use the integrated Windows PowerShell terminal under the regular Windows user account. Run from the repository root in the Windows checkout. If Cursor's execution sandbox blocks loopback or AppContainer creation, have the maintainer run just the affected commands in a regular Windows PowerShell terminal and return the evidence. Keep WSL for Linux checks. Run any WSL builds serially or give them a separate Cargo target directory.
2. Record `[System.Environment]::OSVersion.VersionString`, `rustc -vV`, `Get-Command cargo.exe, node.exe, codex.exe`, and the CLI versions. Check the actual Cursor launcher Offish resolves. The Windows installation on this machine includes a `cursor-agent.cmd` launcher at `Join-Path $env:LOCALAPPDATA 'cursor-agent\cursor-agent.cmd'`. It returned a version with installer-side warnings during review. A shell alias or the Windows Cursor editor command is insufficient to identify the CLI package. Use the documented executable overrides only when needed to identify the intended installed package.
3. Use the commands in [WINDOWS_QUALIFICATION.md](../../../apps/desktop/src/agent/workspace/WINDOWS_QUALIFICATION.md). Add the execution-context checks and evidence rules there. A fresh checkout can run `cargo fetch --locked` before local tests. Treat the host loopback and profile creation failures as environment prerequisites and keep their original error codes in the report. Leave user permissions, firewall policy, installed package ACLs, AppContainer capabilities and loopback exemptions in their ordinary configuration.
4. Run each exact test separately with `--lib` before the filter so integration binaries do not emit unrelated zero-test lines. Record the named test result and the native command exit code immediately. Keep going through independent cases after a failure. For example, from Windows PowerShell:

```powershell
$env:RUSTFLAGS = '-Dwarnings'
$prefix = 'agent::workspace::windows_qualify::windows_workspace_'
cargo test --locked --no-default-features --lib --no-run
cargo test --locked --no-default-features --lib -- --list
cargo test --locked --no-default-features --lib "${prefix}codex_offline_ask_edit" -- --ignored --exact --nocapture --test-threads=1
$LASTEXITCODE
```

## Correct the remaining failures

1. **Codex App Server.** Use the passing contained version test as a control. Start with `agent/codex/{windows.rs,pilot_windows.rs}`, the relay launcher and the existing synthetic fixture. Distinguish the host profile and runtime preparation, relay launcher startup, App Server spawn, initialize response and first turn. Capture bounded, sanitized startup diagnostics and the process exit status for the offline fixture. The current launcher uses `Stream::Null` for stderr, which leaves generic EOF as the only evidence. Keep raw frames, credentials and user paths out of reports. Resolve the first failing stage and rerun the production-path Ask/Edit test. In the cancellation test, surface a terminal startup failure while waiting for readiness so it reports the underlying cause. Keep the existing readiness, lease, descendant and saved-file assertions.
2. **Codex runtime bundle.** When fixing startup, correct helper staging in `agent/codex/windows.rs`. The current shared helper names reuse any same-length file, and the rename recovery accepts any existing destination. That can pair an updated CLI with an older helper and can leave a staging file after a race. Stage the CLI and its actual sibling helpers together in a private, version-specific directory, with cache identity covering the bundle. Publish complete entries and reuse only a verified matching entry. Use unique staging paths and clean them on every outcome. Keep capability grants read/execute only for installed code. Keep low-integrity write grants scoped to the per-turn home, scratch and state, and restore or discard partially prepared state if setup fails.
3. **Cursor startup.** Compare the discovered Windows package's host version control and its disposable AppContainer version probe. Record the selected Node executable and entry-point layout, then localize the timeout. The startup probe and native launcher currently use different runtime copies and startup inputs. Share the relevant discovery and launch preparation if that is needed to make the probe representative. Bound the total startup, process-tree drain and reader waits by a documented deadline. The current timeout branch calls unbounded `join`; the normal branches also have early returns that can leave the disposable copy behind. Clean up after the contained process tree exits on success and all failures. Keep diagnostic output capped and sanitized. If the installed package cannot start within the accepted policy, report its exact failing prerequisite and keep the provider pending.
4. **Regression suite.** Reproduce the two existing Codex sandbox failures individually and in the suite to check for shared-runtime races. Make the connector route matrix assert the platform's declared capabilities. Build connector and review fixtures using the canonical private-root setup already used in `windows_qualify.rs` where that is the failing prerequisite. Run the Markdown suite from a disposable checkout created with `git -c core.autocrlf=false clone --no-hardlinks <local-checkout> <new-directory>` to verify the line-ending diagnosis without modifying the current checkout or global Git configuration. Compare the remaining export, changeset and workspace integration failures to the pre-package baseline `9039ef4` under the same Windows account. Fix confirmed package regressions and report separately any baseline failures outside the assigned paths. Keep all production path and privacy checks enforced.

## Return evidence for review

- Update the PowerShell runbook and report the changed paths and commands actually run. Include the Windows build, Rust and CLI versions, selected route, test counts, native exit codes and process cleanup observations. Keep absent second-volume evidence explicitly pending.
- Run formatting, diff checks, the Windows warnings-as-errors build and standard Rust suite, both route configurations and the independent offline cases. Rerun the affected Linux native Codex and Cursor suites and repository checks from the original handoff. Preserve Linux native behavior and the ordinary Windows mediated routes.
- Build the Codex desktop candidate only when the shared checks, both route checks and the Codex offline checks pass. The maintainer controls launching a signed-in candidate and recording Ask, Edit and Cancel evidence. Cursor qualification remains independent and still needs verified network and credential boundaries. Keep release eligibility and signed-in checks pending until the relevant evidence is reviewed. Do not commit, push or trigger external CI.
