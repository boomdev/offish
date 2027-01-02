# <img src="apps/desktop/web/logo.png" alt="" width="28" height="28"> Offish

Using AI on a document often means uploading a copy, explaining where the
relevant sections are, and pasting the suggestions back into your file. Then
you still have to work out what changed. Offish brings that workflow into an
open-source desktop editor where you can work on your files and review AI
suggestions alongside your own writing.

Offish is for people who regularly draft, revise, or review documents and
spreadsheets with AI, from writers and researchers to teams working on
reports, proposals, and budgets. You can edit locally without signing in to
an AI provider and bring one in when you need it.

## What you can do

- **Work in text-based formats.** Write in Markdown (`.md`) and switch between
  an editable Preview and the source. Spreadsheet files (`.sheet`) have a
  grid, formulas, and editable TOON source. Both formats work with text
  editors and Git.
- **Ask questions or propose edits in the same workspace.** Use Ask for
  read-only questions about your files, or use Edit to request changes.
  Connect Codex with ChatGPT sign-in, Cursor, or OpenCode. Provider
  availability varies by platform.
- **Review changes before keeping them.** Compare AI suggestions with the
  original wording, refine suggested wording in Markdown, and accept or
  reject changes. Add comments to selected text and use Track Changes for
  your own edits.
- **Keep files where you already work.** Add folders from different locations
  to one workspace and give AI context from those folders. Keep using Dropbox,
  SharePoint, Google Drive, or another sync service by opening its local
  folders, or manage your files with Git.
- **Exchange documents with other tools.** Import DOCX and PDF files into
  Markdown using local converters, without spending AI tokens. Export
  Markdown to DOCX or PDF on Omarchy.
- **Customize your editor.** Offish follows the active theme on Omarchy and
  the system's light or dark appearance elsewhere. You can choose your own
  colors and fonts and adjust the Preview text width.

## Try Offish

```sh
git clone https://github.com/boomdev/offish.git
cd offish
```

Follow the build instructions for [Omarchy](#run-on-omarchy) or try the
[Windows development build](#run-on-windows). Open a test folder and try
editing a Markdown file or [working through the sample spreadsheet](#try-a-spreadsheet).
With a provider connected, ask a question about a saved document, then switch
to Edit and ask it to tighten one paragraph. Review the suggestion in place.

## Contribute

Try Offish on a real workflow and tell us what would make it easier. Feature
requests are welcome, especially with a short example of the task you want
to accomplish. For a bug report, include your platform, the steps to
reproduce it, and a small sample file if you can share one.
[Open an issue](https://github.com/boomdev/offish/issues/new).

Pull requests are welcome for fixes, tests, and documentation. For a larger
change, start with an issue so we can discuss the approach. See the
[contributor guidance](AGENTS.md), [planning index](plans/README.md), and
[project roadmap](plans/MASTER_PLAN.md).

## Run on Omarchy

On Omarchy, use Rust, Node.js, npm and the Tauri Linux development libraries,
including GTK 3 and WebKitGTK 4.1. From the repository root:

```sh
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
cargo run --locked -p offish -- /absolute/path/to/a/test-folder
```

The Codex integration requires Codex CLI 0.172.0 or newer with a compatible
App Server protocol. Offish looks for the native executable, including in
mise installs and the Arch package. Set `OFFISH_CODEX_BINARY` to an absolute
executable path to use a specific installation. On Linux, keep the
installation's `codex-code-mode-host` beside `codex` so models that use it
can use workspace tools. Native Codex chat on Omarchy x86_64 also needs
Bubblewrap, Bash, ripgrep, GNU coreutils, findutils, grep and sed in the
standard system locations.

Launch without a folder argument to restore the last workspace. If no
workspace was active, choose a saved workspace or select **Create Workspace**
to pick one or more folders. **File → Add Folder to Workspace** appends folders
to the Files tree and saves the workspace automatically in Offish’s local
configuration. **File → Close Workspace** returns to the saved workspace
chooser. **File → Open Folder** starts a single-folder workspace, and
**File → Open File** opens a document directly.

### Try a spreadsheet

Choose **File → New spreadsheet…** in a workspace folder or open a copy of
[budget.sheet](plans/phases/04-spreadsheets/fixtures/budget.sheet). Select D9
to see `=SUM(D5:D7)` in the formula bar. Change B5 to 3 and press Enter.
The total changes from 1250 to 1400. Use Alt+M to switch between the grid
and editable [TOON Source](plans/phases/04-spreadsheets/FORMAT.md).
Both views share undo and save. Start a formula with `=` or force literal
text with an apostrophe. Local editing works offline.

With a saved copy of the original budget active, try **Ask** with “How is
D9 calculated?” or **Edit** with “Set B5 to 3 and C6 to 60”. Review both
inputs and the recalculated total of 1440. Accept or reject the changes
together. One checkpoint restores the previous sheet.

If a proposal uses linked worksheets, Offish checks the saved versions used
for the comparison again before saving. If a link changes, close and reopen
the sheet to check the recalculated values before accepting.

AI works with one saved sheet at a time, up to the editor's 16 MiB file
limit. Offish sends an overview and lets the provider request pages of cells,
search values, inspect formulas and follow their inputs. A provider can read
the whole sheet over multiple requests. The existing provider response and
context limits still apply. Use smaller batches for very large edits.

### Edit Markdown

Editable Markdown opens in **Preview**. Use the mode selector beside the tabs
to switch between **Preview** and **Source**. The preview setting controls
whether Markdown syntax is visible on the active line.
Click a plain-text cell in a supported table and type a new value. Use
Shift+Enter for a line break inside the cell. Press Enter or click another
cell to apply the edit, or press Escape to cancel. Save with Ctrl+S.
Use Source for cells that contain Markdown formatting. Images resolve
inside the document's workspace root.

In Preview or Source, type `/` at the start of a line or after a space to open
formatting and insert commands. Type to filter, use ↑ or ↓ to select, and
press Tab to apply. The **Table of contents** command adds a list of heading
links in Preview.

Select text and choose **Add comment** in the floating toolbar. Turn on
**Track Changes** beside the tabs or press Alt+T to mark your insertions
and deletions. Use the chevron beside **Track Changes** to navigate and
accept or reject pending edits. Saving keeps these annotations in the
Markdown file.

Use **Edit → Find in Workspace** or Ctrl+Shift+F to search saved UTF-8 text
across all open roots. Select a result to jump to the matching line.
Search rechecks disk changes and reads each root’s nested `.gitignore` and
`.offishignore` rules. If a rule file is unreadable or a pattern cannot be
parsed, search skips that folder and its descendants. AI reads there are
blocked too. Correct the rule and retry. **Rebuild Index** clears the
in-memory cache and scans the roots again. The dialog shows when the scan ran
and reports scan limits.

Use a disposable copy of the pilot fixtures for the first run. Select a Markdown file, edit
the source, and use **File → Save** or Ctrl+S. Hover or focus a folder row
in the Files pane to show its **New file** and **New folder** icons. Use the
pencil next to the workspace name to rename it. Each file or subfolder’s **⋯** menu
offers Rename, Move, Duplicate, and Move to Trash. Expand folders directly
in the tree. With focus on a tree row, use the arrow keys to navigate, Enter
to open, F2 to rename, Delete to move to Trash, and Shift+Delete to confirm
permanent deletion. Shift+F10 opens the row’s actions. Use Alt+Left or
Alt+Right to move focus between panes and dividers. Alt+Up focuses File,
and Alt+Down returns focus to the workspace from the menu bar. Left and
Right move between dialog buttons. Ctrl+W closes the focused editor tab.
Ctrl+Tab cycles right through open tabs and Ctrl+Shift+Tab cycles left, wrapping
at either end. **Edit** includes undo, redo, and plain-text clipboard actions. Move takes a folder path
relative to the file’s root folder. Duplicate copies the saved contents.
Moving an entry to Trash or deleting it permanently closes affected tabs and
discards their unsaved edits after confirmation. Use the **Trash** line at the
bottom of the Files pane to restore a trashed entry to its original path. Trash
requires the workspace and private recovery storage to support atomic renames
between them. An existing entry at the original path blocks restore. The details panel displays
a conflicting disk version while the draft remains in the editor.
An interrupted save can leave a recovery copy. Reopen the file and select
**Load recovered draft** to inspect it. Empty Trash keeps a folder that
contains an unresolved recovery copy. Restore the folder and resolve the
draft before deleting it permanently.

The Linux build preserves owner, group, mode, POSIX access ACLs and
`user.*` extended attributes on ordinary local files. It refuses saves when
those attributes cannot be preserved, a file has another extended attribute
type, or a file has multiple hard links. Recovery storage must be outside
the opened folder. Open a project folder rather than your
entire home directory. See the [Phase 1 plan](plans/phases/01-core-workspace/PLAN.md)
for guarantees under test and remaining tasks.

Run the filesystem tests with `cargo test --locked --no-default-features`.

### Choose a chat model

Open **Model settings** in the chat composer. Offish shows the options
advertised by the current provider and model. Switching models clears effort
and fast mode. Cursor and OpenCode currently list model names without those options.
If the catalog is unavailable, Codex and Cursor can still use their defaults.
Reopen settings to retry discovery.

Offish checks explicit model choices before sending the prompt. Cursor
queries its model list once per turn with an explicit choice, which can add
latency. Model settings never grant workspace access. Whole-document Review
uses separate sessions with the provider default for Codex and Cursor and
the selected Zen model for OpenCode.

### Use OpenCode on Linux

Install OpenCode v2 and Bubblewrap at `/usr/bin/opencode` and `/usr/bin/bwrap`.
Use a running Linux Secret Service with `secret-tool`, `curl` and `xdg-open`.

1. Open **Model settings** in the chat composer and select **OpenCode**.
2. Choose **Continue with OpenCode**. Confirm the displayed device code in
   your browser and choose the Console organization to use.
3. Return to Offish and choose a Zen model. Your account limits and any
   applicable charges apply. The model catalog alone does not guarantee access.

Offish saves the login in a separate OS secret entry and renews it automatically.
Use **Reconnect OpenCode** to renew authorization for the same account.
To change accounts or organizations, first choose **Disconnect OpenCode**.
Disconnect removes the local login. It does not sign you out of the website
or change your terminal's OpenCode account.

**Use public models this session** explicitly enables anonymous access until
disconnect or exit. Anonymous limits apply. Offish no longer reads
`OPENCODE_API_KEY` from its launch environment.

Offish starts OpenCode with a disposable home and no access to the workspace
or your regular CLI profile. Offish mediates document requests. Console may
apply organization policies and settings. Zen and its model providers can
receive your prompts and approved content, including for automatic title
generation. Check the chosen model’s data policies before sharing sensitive text.

Chat history is stored locally. Offish supplies bounded recent messages to
fresh sessions under the same identity. To switch between OpenCode, Codex
and Cursor, select the new provider and send a text-only **Ask**. Review the
preview and choose **Send with context**, **Send question only** or **Cancel**.

### Ask about a large Markdown document

Open the saved Markdown file and choose **Ask** with Codex, Cursor or OpenCode.
Check the **Reading** label above the message box, then ask about a clause
or section. Switching tabs changes the document. Save unsaved work or
choose **Remove** to ask without attaching it. Offish remembers removal
for that path in the current chat until the workspace reloads. Use `@`
to include it again. Removing a reference leaves workspace research enabled.

Attaching a passage, file or folder replaces automatic context for that
message. A selected passage supplies its text and citation. The provider
can still use the authorized workspace.

**Codex and Cursor on Linux** use native tools automatically in ordinary Ask
and Edit chats. Each turn starts fresh with a private copy of eligible saved
Markdown and `.txt` files from all added roots. The automatic **Reading**
reference and `@` file mentions point to those files. The provider can search
or read them directly, including beyond the first 48 KiB. Hidden, ignored,
linked, private and provider instruction files stay out of the copy. Save
drafts before asking about them. Chat shows native tool activity as it runs.
Cursor uses its native file tools in the isolated CLI and requires the installed
Cursor CLI Node distribution. If the private workspace cannot start, the turn stops.

Ask is read-only. Edit can change Markdown in the private copy. Offish
checks the final changes against the saved files and presents a proposal.
You can review individual wording changes in a Markdown proposal. A selected
passage limits edits to that passage. New files can contain up to 64 KiB. A group
can include two to four Markdown files of up to 64 KiB each. Changes to
the saved workspace can invalidate a pending proposal, even if they affect
a different file. Reject the proposal and ask again in that case.

The next turn includes recent eligible chat history for the same account
and workspace. Switching from an older mediated chat starts fresh while keeping
its visible history. Separate whole-document Review, review discussions,
provider transfers and PDF correction have their own workflows.

**Other workspace routes** use Offish tools. Offish includes small files
in the initial message. Larger or additional Markdown and plain-text files
stay available through saved references. On Windows, Codex can also receive
complete files explicitly attached with `@` when they fit the initial request.

For a large contract in Cursor on Windows, start a **new chat** and attach the
saved file with `@`. Use **Ask**, or choose **Edit** and leave the edit target
empty to request a separate comments file. Offish can send the full
attachment once if the complete encoded prompt fits Cursor’s 4 MiB stdin
limit in Offish. Other large files and resumed sessions use saved references.
The chat status distinguishes full delivery, heading lookups and returned
byte ranges. Delivery does not establish that the model read every clause.
A full attachment may use more tokens or exceed the model’s context window.
Set `OFFISH_CURSOR_REFERENCE_ONLY=1` before launch to keep the previous
large-file behavior.

For example, ask “Read Clause 7.2 and check its reference to Annex A.”
With Offish tools, the provider can request the outline of a large file, look up
a heading or clause number, and read a section up to the next heading.
Repeated numbers can have several matches. If the imported document uses
plain paragraphs for clause numbers, ask for a text search as well.

For repeated terms, try “Find occurrences of ‘notice’ regardless of case
and tell me which sections you checked.” Search through Offish tools matches literal
text, including multiple occurrences on one line. It defaults to matching
case. The provider can request more pages, each with up to eight hits.

In **Ask** and **Edit**, Codex, Cursor and OpenCode can list folders,
search and read saved Markdown and `.txt` files across the workspace.
The provider decides which files to request. You can mention files or
folders with `@` to direct its attention. Offish checks access when preparing
the private copy or serving a read and excludes hidden, ignored and private paths. The editor supports
UTF-8 text files up to 16 MiB.

Offish places no per-turn quota on research calls, files, bytes read or
tokens used. The provider can request more pages until it has what it
needs. A broad question may send more content to the selected provider
and cost more. The chat shows token and context figures when reported.
Session totals can include earlier turns. These figures are not a bill.
Use **Cancel turn** to interrupt a turn. Workspace turns time out after 30 minutes.
Provider context windows and individual request sizes still apply.
Check cited passages and any reported gaps before relying on an answer.

For a separate report, choose **Edit**, leave the edit target empty and
ask for the review in a new Markdown file. For example, “Review contract.md
against comments.txt and put the outstanding issues in review.md.”
Check the proposed file before choosing **Accept**. Rejecting the
proposal leaves the workspace unchanged. If a large source reference
changes while you review a new file, request an updated proposal.

Choose **Source** under a cited answer to highlight the saved passage.
Markdown citations open in **Source** view so you can select the exact text.
**Read** opens a retrieved passage the answer did not explicitly cite.
Press Escape in the editor to return. Older messages and discovery results
may have line labels only.

### Review a whole document

Open and save a Markdown document, select a connected provider, then choose
**Review** beside Ask. Check the destination and request count before
choosing **Start review**. This sends the entire saved file, including
front matter, to the displayed destination in fresh sessions. Each
batch contains up to 16 KiB plus 512 bytes of preceding context. Reviews
are limited to 128 batches, with two attempts per batch. Charges may apply.

**Stop** or Escape interrupts processing. Reopen Review in the same chat
with the same account and unchanged file to **Resume**. An interrupted
attempt counts toward the limit. The omissions list gives the batch states
and byte ranges. Starting over replaces the chat’s previous review.
Clearing or deleting the chat removes its local checkpoint and findings.

Check the quoted evidence and unresolved references. A fully processed
document can still have a partial result. The model can miss important
clauses and Offish checks at most 32 reference targets. Review makes no
changes to the file. Choose **Amend** on a finding and send with optional
instructions. Review each proposed edit before accepting it.

### Recover from a failed question

If a question fails, check the message above the composer.

- **Offish could not prepare the turn** means the draft is still available.
  Resolve the reported issue, such as a changed file, before sending again.
- **Provider context limit** means the model could not fit the request.
  Start a new chat or attach a shorter passage.

### Export Markdown on Omarchy

Save the Markdown document, then choose **File → Export DOCX…** or
**File → Export PDF…**. Save As can write inside or outside the workspace.
Offish asks before replacing an existing file and shows the style
substitution report after export.

DOCX import and export preserve supported anchored comments, pending text
changes and heading-based tables of contents. In Word, update the exported
TOC field to calculate page numbers. The conversion report identifies
unsupported review and layout details.

Both formats use Pandoc 3.11 in the existing Bubblewrap and systemd user
sandbox. PDF export also uses WeasyPrint 70.0 and Liberation fonts. The
Omarchy packages are `pandoc-cli`, `bubblewrap`, `python-weasyprint` and
`ttf-liberation`. See the [converter decision](plans/decisions/ADR-0023-converter-toolchain.md#export-p3-08)
for the qualified versions, supported content and expected substitutions.

## Run on Windows

A Windows build with Omarchy parity is in progress under the proposed
[Windows port decision](plans/decisions/ADR-0025-windows-port.md). On
Windows 10 or 11 x64, install the MSVC Rust toolchain with the Visual Studio
C++ build tools, Node.js with npm, and the WebView2 runtime. WebView2 is
preinstalled on Windows 11. From the repository root in PowerShell:

```powershell
npm --prefix apps/desktop ci --ignore-scripts --no-audit --no-fund
npm --prefix apps/desktop run build
cargo run --locked -p offish -- C:\absolute\path\to\a\test-folder
```

DOCX import uses Pandoc. PDF import uses Poppler, and Tesseract with its
English data for pages that need OCR:

```powershell
winget install JohnMacFarlane.Pandoc oschwartz10612.Poppler UB-Mannheim.TesseractOCR
```

Offish finds these tools on `PATH` or in their default install folders. On
first use, it may add a read and execute entry for its converter sandbox to
a tool folder. Converters run in per-task AppContainers.

On Windows, ordinary Codex and Cursor chats use Offish tools. Install a
trusted CLI. Offish starts the provider with your Windows permissions in
a managed Job with a private profile. Offish checks requests for document
content and asks you to review proposed edits before applying them.
Windows does not prevent the provider executable itself from accessing
other files or the network. The optional native workspace candidate
still requires separate AppContainer qualification.

The Windows build preserves the security descriptor, file attributes,
extended attributes and alternate data streams. It refuses saves of files
with multiple hard links, and refuses saves when encryption or compression
can't be matched. Settings live in `%APPDATA%\org.offish.desktop`, and
recovery and runtime data live in `%LOCALAPPDATA%\org.offish.desktop`.

Run the tests with `cargo test --locked`. Set
`OFFISH_REQUIRE_DOCX_ISOLATION=1` and `OFFISH_REQUIRE_PDF_ISOLATION=1` to fail
instead of skipping when the converters are missing. File symbolic link
tests need Developer Mode. Build the release zip with
`python distribution\package_windows.py --output offish-windows-x64.zip`.

Offish is licensed under the [MIT License](LICENSE).
