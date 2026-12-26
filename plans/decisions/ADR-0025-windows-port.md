# ADR-0025 — Port Offish to Windows with AppContainer isolation

[ADR-0039](ADR-0039-universal-providers.md) supersedes the AppContainer requirement for mediated Windows Codex. Converter and native workspace isolation still apply.

Status: Proposed\
Date: 2026-12-08\
Owner and reviewers: Project maintainer\
Requirements and phase: NFR-01, NFR-03, NFR-06, IO-01, IO-02 · Phase 2 and Phase 3 parity\
Related decisions: [ADR-0004](ADR-0004-project-license.md), [ADR-0008](ADR-0008-linux-codex-pilot.md), [ADR-0011](ADR-0011-linux-codex-network.md), [ADR-0012](ADR-0012-omarchy-mvp-first.md), [ADR-0013](ADR-0013-omarchy-release-tarball.md), [ADR-0020](ADR-0020-bounded-codex-research-relay.md), [ADR-0023](ADR-0023-converter-toolchain.md)

## Context

[ADR-0012](ADR-0012-omarchy-mvp-first.md) defers the macOS and Windows ports until the Omarchy MVP is accepted. The maintainer asked to bring Windows to the same level as Omarchy now, as an exception to that order. Each port must verify filesystem and recovery behaviour, credential storage, provider isolation, WebView interaction, accessibility and distribution before it can claim support.

The Linux implementation relies on POSIX file identity, `openat`-style no-follow opens, `renameat2(RENAME_NOREPLACE)`, POSIX ACLs and extended attributes, Bubblewrap namespaces, systemd user services, a Unix-socket research relay, the Secret Service and GTK. Windows has no direct equivalent for several of these. The port keeps the shared Rust, document and frontend code and replaces only the platform-specific layer.

## Decision

Build Windows natively with the MSVC Rust toolchain, Node.js and the WebView2 runtime. Keep the Linux behaviour unchanged. Put operating-system differences behind `crate::platform`. Its Linux side wraps the existing `std::os::unix` calls. Its Windows side uses `windows-sys`, plus the `windows` and `webview2-com` crates for the desktop shell. All three are MIT or Apache-2.0 licensed and maintained by Microsoft or the Tauri ecosystem.

### Filesystem and recovery

- File identity is the volume serial number and the file index from `GetFileInformationByHandle`.
- No-follow opens use `FILE_FLAG_OPEN_REPARSE_POINT` and reject reparse points.
- Atomic no-replace publication uses `SetFileInformationByHandle` with `FileRenameInfoEx` and no `REPLACE_IF_EXISTS` flag.
- Directory sync flushes a directory handle opened with backup semantics.
- Private directories and files carry a protected DACL that grants only the current user, SYSTEM and Administrators. Ownership checks accept the current user or Administrators as owner.
- Directory locks use a session-local named mutex keyed by the directory's identity.
- Paths returned to the frontend drop the `\\?\` verbatim prefix when the simplified path is equivalent.

On Windows, saves and copies preserve the security descriptor, the file attributes and timestamps, extended attributes and alternate data streams. As on Linux, they refuse files with more than one hard link. They also refuse saves when the staged file can't match the encryption, compression, sparse or integrity-stream attributes. Windows filename rules apply to create, rename and move: reserved device names, trailing dots or spaces, and `<>:"/\|?*` are rejected.

### Codex provider isolation

Each Codex turn runs in its own AppContainer, created with `CreateAppContainerProfile` and deleted with its storage after the turn. A kill-on-close Job object limits the process tree to 32 processes. The container has no network capabilities, so it reaches only loopback within itself. It can read only objects that grant its SID, `ALL APPLICATION PACKAGES`, or the `offishRuntime` capability.

- Offish copies the resolved Codex executable and the relay launcher into the private runtime directory `%LOCALAPPDATA%\org.offish.desktop\runtime`. The copies are keyed by source path, size and modification time and readable through `offishRuntime` only.
- The container profile folder is the Codex home, temporary folder and profile root. When a provider session needs persistent state, Offish grants the container SID full access to that state folder and lowers its integrity label for the turn. Both changes are reverted when the turn ends.
- The research relay keeps the [ADR-0020](ADR-0020-bounded-codex-research-relay.md) policy and bounds. It replaces the Unix socket with a per-turn named pipe, `\\.\pipe\offish-turn-*`, Its DACL grants read and write only to that container SID besides the current user, and it rejects remote clients. The launcher listens on a free loopback port inside the container and rewrites Codex's configured relay address to it, because the loopback port space is shared across the machine.
- Sign-in tokens are DPAPI-protected files in a private directory. Windows Credential Manager limits a secret to 2,560 bytes, which is too small for OAuth token sets. The browser opens through `ShellExecuteW`, and token requests use the system `curl.exe` from `System32` with a cleared environment.

### Converters

DOCX import and PDF extraction run the [ADR-0023](ADR-0023-converter-toolchain.md) commands as host-driven steps in Rust instead of shell scripts. Each import gets one AppContainer. Each tool run gets a fresh kill-on-close Job with a 512 MiB memory limit, 64 processes and a hard CPU rate of one processor. The 60-second deadline covers the whole request.

- Converter executables are found on `PATH` or in the default winget install folders. If a tool folder doesn't already grant read and execute to `ALL APPLICATION PACKAGES`, Offish adds an inheritable read and execute entry for the `offishConverterTools` capability.
- The staged input folder is read-only for the container. The output and scratch folders live in the container profile.
- A Windows AppContainer has no sized tmpfs. Offish polls the profile size against the staged input plus the ADR-0023 scratch and result limits, and ends the step on breach.
- Standard output and diagnostics share the ADR-0023 bounds. Overflow fails the conversion without publishing anything.
- Results are read from the output folder with the existing path, type, size and inventory validation. Links and reparse points are rejected.

Windows reference packages, installed with winget:

| winget package | Validated version | License |
| --- | --- | --- |
| `JohnMacFarlane.Pandoc` | 3.11 | GPL-2.0-or-later |
| `oschwartz10612.Poppler` | 25.07.0-0 | GPL-2.0-or-later, GPL-3.0-or-later |
| `UB-Mannheim.TesseractOCR` | 5.5.0.20241111, with `eng.traineddata` | Apache-2.0 |

They stay outside the Offish payload under [ADR-0004](ADR-0004-project-license.md).

### Desktop shell

- File and folder pickers use `IFileOpenDialog` with the same filters as Linux.
- The plain-text clipboard uses `CF_UNICODETEXT`.
- WebView2 swallows Ctrl+Tab before the page sees it, so a WebView2 `AcceleratorKeyPressed` handler forwards it as the existing tab-cycle event.
- Settings live in `%APPDATA%\org.offish.desktop` and recovery state in `%LOCALAPPDATA%\org.offish.desktop`.

GTK remains the Linux implementation.

### Distribution

`distribution/package_windows.py` mirrors the [ADR-0013](ADR-0013-omarchy-release-tarball.md) tarball as a deterministic zip, `offish-windows-x64.zip`. It contains:

- `offish.exe`, built with the static C runtime so that no Visual C++ Redistributable is needed;
- the license, lockfiles and dependency inventory;
- the MPL source snapshots and the relay launcher source;
- the build inputs and Windows installation notes.

WebView2 is a prerequisite and is preinstalled on Windows 11. The package isn't signed. Signing and an installer are left for release acceptance.

## Limitations

- Converter storage limits are polled rather than enforced by a sized filesystem, so a fast writer can exceed a limit briefly before the step is ended.
- Less-privileged AppContainers (LPAC) aren't used, because Pandoc, Poppler and Tesseract need the standard AppContainer read access to system DLLs.
- Container names are random per task, so a crash leaves that AppContainer profile and its storage behind. Offish doesn't yet sweep stale `offish.*` profiles.
- File symbolic links need Developer Mode or administrator rights. The workspace tests fall back to directory junctions and skip file links when they're unavailable.
- Narrator and the specific Ctrl+Tab tab-cycling behavior still need recorded manual checks in an unlocked interactive session.

## Validation and reconsideration

Validated on Windows 10.0.26200 with Rust 1.100.1 (MSVC) and Node 26.13.1 on 8 December 2026:

| Check | Result |
| --- | --- |
| Rust tests with converter isolation required | 141 library tests passed and 2 ignored. 3 binary, 8 Markdown and 22 workspace integration tests passed, with 1 ignored. |
| Codex sandbox | A sandboxed `curl.exe` couldn't read a user-profile file, reach the internet or write outside the container. The container reached the host only through its relay pipe. Only the chat's provider state was granted. The relay bound and timeout tests passed. |
| Converters | DOCX import, PDF text, geometry, OCR, diagnostics overflow, timeouts and cancellation passed with the reference packages. |
| Desktop | Through the WebView2 DevTools protocol, the debug and packaged builds opened a workspace, rendered a note in live preview and round-tripped Unicode through the clipboard. |
| Package | Two runs from the same tree produced the same zip hash. `offish.exe` doesn't import `vcruntime140.dll`. |

The maintainer ran these manual desktop checks on Windows on 8 December 2026 before commit `5af3a09`.

| Check | Result |
| --- | --- |
| Native Windows file picker | PASS |
| Keyboard navigation | PASS |
| DOCX import | PASS |
| PDF import | PASS |

On Linux, the test results and Clippy warning count match the pre-port baseline.

Reconsider if Windows adds a native sized-storage or namespace primitive for AppContainers, if LPAC becomes viable for the converters, or if WebView2 or the winget packages change their distribution terms.
