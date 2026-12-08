Offish local development candidate for Windows 10 and 11, x64

Extract the archive into a user-owned folder and run offish.exe [workspace].
The editor works offline and uses the Microsoft Edge WebView2 Runtime that
ships with Windows 11 and current Windows 10 releases. For a live provider,
install the pinned Codex CLI 0.172.0 with mise or npm, or set
OFFISH_CODEX_BINARY. Offish runs Codex in an AppContainer and stores the
ChatGPT credentials with DPAPI. Codex is supplied separately.

DOCX import needs Pandoc (winget install JohnMacFarlane.Pandoc). PDF import
needs Poppler (winget install oschwartz10612.Poppler); scanned pages also
need Tesseract with English data (winget install UB-Mannheim.TesseractOCR).
Converters run without network access in an AppContainer. Offish grants that
container read access to per-user tool folders the first time it uses them.

To update locally, close Offish, extract the next build into a fresh folder
and launch its executable. Keep the earlier folder until verification
finishes. Application settings and workspaces live outside the installation
folder, under %APPDATA% and %LOCALAPPDATA%\org.offish.desktop.

DEPENDENCIES.tsv inventories the Windows Cargo normal dependency graph and
npm modules that contribute bytes to the editor. LICENSES and sources hold
collected notices and MPL sources. BUILD-INPUTS.txt records local versions
and the source revision. The binary links the C runtime statically. Signing,
an installer, and automatic updates are later work.
