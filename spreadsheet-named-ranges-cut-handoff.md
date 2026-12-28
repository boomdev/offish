# Spreadsheet Named Ranges close and Cut feedback

Task `9a93bb19-6333-458c-81fb-b12531ea4a42` · package `spreadsheet-named-ranges-cut`

Baseline `1dafaa251f1ec14beb65fd753eafe73ee38b7630`. The index and worktree were clean and Git reported no untracked files. Preserve subsequent maintainer edits and follow `.cursor/rules/executor.mdc`.

This desktop Preview follow-up covers P4-05 and P4-06 (SHEET-01 and ED-01) in `plans/phases/04-spreadsheets/PLAN.md`. Preserve the same-sheet move and reference behavior implemented under P4-09 and documented in `plans/phases/04-spreadsheets/FORMAT.md`. Scope the changes to the grid, dialog markup and CSS, and focused desktop tests. No format, engine, dependency, or provider changes are needed.

## Named Ranges close button

Move the Close action from `.sheet-names-actions` into the dialog heading row in `apps/desktop/web/index.html`. Use a right-aligned, keyboard-focusable `type="button"` with the app's close icon and icon-button styling in `apps/desktop/web/offish.css`. Give the control the accessible name “Close Named Ranges” and keep its focus indication visible. Keep the dialog's accessible heading and initial focus on the Name field.

In `apps/desktop/sheet.mjs`, keep the icon and the dialog's Escape handler on the existing `closeNamesDialog()` path so the ownership ticket invalidates delayed name replies. Update the dialog fixture in `apps/desktop/tests/sheet.test.mjs` as needed.

## Cut outline and Escape

- When the grid receives Ctrl+X, show a dotted outline around the captured source range immediately in the current selection, including while clipboard preparation or the native write is pending. Apply the same behavior to the existing platform-equivalent shortcut. Preserve range and active-cell selection, keyboard navigation, and the selection's normal visuals once Cut is cancelled. When selection moves, continue to show the dotted source and the solid selection at the new location.
- In `sheet.mjs` and `offish.css`, prevent the coincident solid selection edge from filling the gaps between dots. The cut outline already has a higher z-index. Keep the existing clipping and range geometry, and verify the actual rendered border in a WebView or browser. Leave formula references, scroll behavior and the fill handle working.
- With grid focus, Escape consumes an active or pending Cut and immediately redraws without its outline. Keep the current selection and restore ordinary selection status if the footer still reports that Cut. Preserve the existing Escape handling for an open grid menu, the Named Ranges dialog and formula editing. With no pending or active Cut, preserve existing grid Escape behavior.
- Keep the existing clipboard queue, source and revision guards, and native clipboard formats. Tie pending feedback and completion to the same cut request. If Escape is pressed during clipboard preparation or write, a late reply must never restore the outline, advertise Cut in the status, or authorize a move. A failed write must clear feedback for that request and surface the existing error. Completion of an older request must never clear or re-arm a newer Cut. If the clipboard already contains the cut cells when Escape is pressed, the retained payload may paste as an ordinary copy. Escape need not erase the system clipboard. Only a current successfully written marker can authorize same-sheet Paste All to move the source. Keep a successful move atomic and undoable.

## Validation and acceptance

Extend `apps/desktop/tests/sheet.test.mjs` to cover immediate feedback with the selection unchanged, Escape after clipboard success, and Escape while a deferred clipboard write is pending. Verify after the deferred reply resolves that the outline stays gone and Paste All with the retained marker issues an ordinary paste instead of a move. Retain the successful same-sheet move test and the Names close test with an operation pending.

Run the relevant checks from the repository root and report the commands and actual results:

```sh
npm --prefix apps/desktop run build
node --test apps/desktop/tests/*.test.mjs
git diff --check
```

Install frontend dependencies with the workflow command if needed. On a disposable spreadsheet in the desktop app where available, verify the close icon is at the top right and outside the action row. Verify mouse and keyboard closure and normal action availability after reopening. Cut a single cell and a rectangle and confirm visible dots on the selected source without navigating. Press Escape and confirm the dots disappear with the selection preserved, and a paste cannot clear the original cells. Repeat with an uncancelled Cut, navigate to another cell, paste, and verify that undo restores the move. Record the platform and any checks that remain unverified. Leave the changes for independent Codex review.
