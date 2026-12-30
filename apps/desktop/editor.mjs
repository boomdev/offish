import { deleteCharBackward, deleteLine, history, historyKeymap, insertNewline, isolateHistory, moveLineDown, moveLineUp, redo, redoDepth, undo, undoDepth } from "@codemirror/commands";
import { ChangeSet, Compartment, EditorState, Prec, Transaction } from "@codemirror/state";
import { syntaxTree } from "@codemirror/language";
import { EditorView, keymap, lineNumbers } from "@codemirror/view";
import { isSaveShortcut, saveShortcut } from "./save-shortcut.mjs";
import { citationRange, setupConversation } from "./conversation.mjs";
import { fitPanes, paneWidth, toggleFocusMode, toggleSidePane } from "./layout.mjs";
import { setupTabDrag, setupTabScroll } from "./tab-scroll.mjs";
import { inlineReview, reviewHunks, trackedAIReview } from "./inline-review.mjs";
import { listEnter, listTab } from "./list-enter.mjs";
import { markdownPreview, markdownWordCount, previewLanguage } from "./markdown-preview.mjs";
import { DEFAULT_AUTHOR, isTrackedAI, markdownReview, markdownStart, resolveReviewRange, trackedRevisionGroups, trackChangesEdit } from "./markdown-review.mjs";
import { markdownControls } from "./markdown-controls.mjs";
import { previewLinkTarget, workspaceDocumentLink } from "./markdown-format.mjs";
import { tableExit, tableStructureChanges } from "./markdown-table.mjs";
import { jumpToMarkdown, markdownAnchor } from "./markdown-toc.mjs";
import {createExportTemplatePicker} from "./export-templates.mjs";
import { dialogButtonIndex, floatingMenu } from "./menu.mjs";
import { ancestorFolders, detailsEntry, paneDestination, tabCycleIndex } from "./pane-focus.mjs";
import { isSheet, futureSheet, sheetGrid, sheetVersion, acceptSheetOperationReply } from "./sheet.mjs";
import { sourceEditBatch } from "./source-edits.mjs";
import { markdownSlashCommands } from "./markdown-slash.mjs";
import { setupThemes } from "./theme.mjs";

import { sourceExcerpt } from "./composer.mjs";
import {defaultBundleName, displayPath, editTargetSelection, fileImportAction, folderImportActions, gitRowLabel, importBundleName, isDocx, isMarkdown, isPng, isSvg, matchingFileViews, pathInFolder, remapOpenDocuments, renamedPath, reviewTarget, searchSelection, treeCommand, workspaceFilePath} from "./explorer.mjs";
import {createGitDetails, renderGitDetails, withGitDetailsAction} from "./git-details.mjs";
import { fileIconName, icon, hydrateIcons } from "./icons.mjs";
import {fileFindExtensions, revealTextMatches, showFindMatches, textMatches} from "./file-find.mjs";
import {imagePasteExtension, pasteTarget, readClipboardImage, setPasteTarget} from "./markdown-image-paste.mjs";

const { invoke } = window.__TAURI__.core;
const $ = id => document.getElementById(id);
let markdownAuthor = localStorage.getItem("offish.markdownAuthor")?.trim() || DEFAULT_AUTHOR;
const themes = setupThemes(invoke);
hydrateIcons();
document.querySelectorAll(".tab-scroll").forEach(setupTabScroll);
const documents = new Map();
setupTabDrag($("tabs"), (from, to) => {
    const ordered = [...documents];
    ordered.splice(to, 0, ...ordered.splice(from, 1));
    documents.clear();
    for (const [path, item] of ordered) documents.set(path, item);
    renderTabs();
    rememberOpenDocuments();
});
const branches = new Map();
const expanded = new Set();
let workspace = "";
let folder = "";
let active = null;
let editor = null;
let grid = null;
const closedDocumentScroll = new Map();
function destroyEditor() {
    closeFileFind(false);
    if (active && editor) {
        const scroll = editor.scrollDOM;
        active.editorScroll = {doc: editor.state.doc, effect: editor.scrollSnapshot(),
            left: scroll.scrollLeft, top: scroll.scrollTop};
        const sheetScroll = $("editor").querySelector(".sheet-scroll");
        if (sheetScroll) active.sheetScroll = {left: sheetScroll.scrollLeft, top: sheetScroll.scrollTop};
        if (!documents.has(active.path)) {
            const {left, top} = active.editorScroll;
            closedDocumentScroll.set(active.path, {left, top, sheet: active.sheetScroll});
        }
    }
    grid?.destroy();
    grid = null;
    editor?.destroy();
}
let citationReturn = null;
let choosing = false;
let mutating = false;
let searching = false;
let viewEpoch = 0;
let workspaceId = "";
let exportAvailable = false;
let entryAction = null;
let treeFocusPath = null;
let lastWorkspaceZone = "editor";
let lastWorkspaceControl = null;
let keyboardPaneFocus = false;
let pathCopyTimer;
let wordCountTimer;
let wordCountDocument;
let wordCountSource;
let creationReviewId = null;
let creationUndoPath = null;
let changesetReview = null;
let changesetStatus = null;
const editorLabel = new Compartment();
const editorPreview = new Compartment();
const editorReview = new Compartment();
const editorLines = new Compartment();
const editorChrome = EditorView.theme({
    ".cm-gutters": {
        backgroundColor: "var(--surface)",
        borderColor: "transparent",
    },
    ".cm-lineNumbers .cm-gutterElement": {
        color: "color-mix(in srgb, var(--muted) 48%, var(--surface))",
        fontSize: ".78em",
        // Match one editor line (line-height 1.4 on the 1em text) so the
        // smaller digits are centered on the first visual row of a wrap.
        lineHeight: "calc(1.4em / 0.78)",
        padding: "0 .7rem 0 .45rem",
    },
    ".cm-activeLineGutter": {
        backgroundColor: "transparent",
    },
});

const status = message => { $("status").textContent = message; };
const report = error => status(String(error));
const dirty = document => document.base.text !== null && document.text !== document.base.text;
const editedCell = item => item.cellDraft && item.cellDraft.value !== item.cellDraft.original;
const hasChanges = item => dirty(item) || editedCell(item);
const unsaved = () => [...documents.values()].some(hasChanges);
const filename = path => path.split("/").at(-1);
const shownPath = path => displayPath(path, branches.get("") ?? []);
const listOpenFiles = () => [...documents.values()].filter(item => item.text !== null).map(item => ({
    path: item.path, name: filename(item.path), label: shownPath(item.path), directory: false,
}));

function button(label, action) {
    const element = document.createElement("button");
    element.textContent = label;
    element.onclick = () => Promise.resolve().then(action).catch(report);
    return element;
}

function renderDetails() {
    renderDocumentPath();
    const problem = active?.problem ?? active?.sheetProblem ?? "";
    const notice = $("details-problem");
    if (notice.textContent !== problem) notice.textContent = problem;
    notice.hidden = !problem;
    $("recovery").hidden = active?.recovered == null;
    $("recover").disabled = !active || hasChanges(active) || active.readOnly || active.text === active.recovered;
    $("discard").disabled = Boolean(active?.saving);
    $("conflict").hidden = !active?.conflict;
    $("disk").value = active?.conflict?.text ?? "";
    $("keep").disabled = active?.conflict?.text == null || active?.saving;
    $("reload").disabled = active?.conflict?.text == null || active?.saving;
    renderReview();
    $("document-details").hidden = ["details-problem", "recovery", "conflict", "review"]
        .every(id => $(id).hidden);
}

function renderDocumentPath() {
    const bar = $("document-path-bar");
    const path = active?.path ?? "";
    if (bar.dataset.path !== path) {
        bar.dataset.path = path;
        closeCheckpointPopover();
        clearTimeout(pathCopyTimer);
        $("path-copy-status").textContent = "";
    }
    bar.hidden = !path;
    renderWordCount();
    const relative = $("copy-document-path");
    const label = path ? shownPath(path) : "";
    if (relative.textContent !== label) relative.textContent = label;
    relative.title = label ? `Copy workspace path ${label}` : "";
    relative.setAttribute("aria-label", relative.title);
    $("copy-document-full-path").disabled = !path || !workspaceFilePath(path, branches.get("") ?? []);
}

function renderWordCount() {
    const item = active?.kind === "markdown" && typeof active.text === "string" ? active : null;
    const source = item?.text;
    if (item === wordCountDocument && source === wordCountSource) return;
    const label = $("document-word-count");
    clearTimeout(wordCountTimer);
    if (item !== wordCountDocument) label.textContent = "";
    label.hidden = !item;
    wordCountDocument = item;
    wordCountSource = source;
    if (item) {
        // Keep full-document parsing out of the keystroke update.
        wordCountTimer = setTimeout(() => {
            const count = markdownWordCount(source);
            label.textContent = `${count.toLocaleString("en")} ${count === 1 ? "Word" : "Words"}`;
        }, 120);
    }
}

async function copyDocumentPath(full) {
    const item = active;
    if (!item) return;
    const path = item.path;
    const text = full ? workspaceFilePath(path, branches.get("") ?? []) : shownPath(path);
    if (!text) return;
    await invoke("copy_text", {text});
    if (active !== item || item.path !== path) return;
    const notice = $("path-copy-status");
    notice.textContent = "Copied";
    clearTimeout(pathCopyTimer);
    pathCopyTimer = setTimeout(() => { notice.textContent = ""; }, 1800);
}

$("copy-document-path").onclick = () => copyDocumentPath(false).catch(report);
$("copy-document-full-path").onclick = () => copyDocumentPath(true).catch(report);

const checkpointPopover = $("review-history");

function closeCheckpointPopover() {
    if (checkpointPopover.matches(":popover-open")) checkpointPopover.hidePopover();
}

function anchorPanePopover(popover, anchor) {
    function position() {
        const bounds = anchor.getBoundingClientRect();
        const width = Math.min(Math.max(bounds.width, 245), window.innerWidth - 16);
        popover.style.width = `${width}px`;
        popover.style.left = `${Math.min(bounds.left, window.innerWidth - width - 8)}px`;
        popover.style.bottom = `${window.innerHeight - bounds.top + 5}px`;
        popover.style.maxHeight = `${Math.max(0, bounds.top - 13)}px`;
    }
    popover.addEventListener("beforetoggle", event => {
        if (event.newState === "open") position();
    });
    function reposition() {
        if (popover.matches(":popover-open")) position();
    }
    new ResizeObserver(reposition).observe(anchor);
    window.addEventListener("resize", reposition);
}
anchorPanePopover(checkpointPopover, $("checkpoint-open"));
anchorPanePopover($("conversation-settings"), $("conversation-toolbar"));
const changesToolbar = $("markdown-changes-toolbar");
const trackingControl = $("markdown-tracking");
const changesToggle = $("markdown-changes-open");
let changesToolbarDocument = null;
function closeChangesToolbar() {
    if (changesToolbar.matches(":popover-open")) changesToolbar.hidePopover();
}
function positionChangesToolbar() {
    if (!changesToolbar.matches(":popover-open")) return;
    const bounds = (trackingControl.hidden ? $("editor-tabs") : trackingControl).getBoundingClientRect();
    const left = trackingControl.hidden ? bounds.right - changesToolbar.offsetWidth : bounds.left;
    changesToolbar.style.left = `${Math.max(4, Math.min(left, innerWidth - changesToolbar.offsetWidth - 4))}px`;
    changesToolbar.style.top = `${bounds.bottom + 4}px`;
}
changesToolbar.addEventListener("beforetoggle", event => {
    changesToolbarDocument = event.newState === "open" ? active : null;
});
changesToolbar.addEventListener("toggle", () => {
    changesToggle.setAttribute("aria-expanded", String(changesToolbar.matches(":popover-open")));
    positionChangesToolbar();
});
new ResizeObserver(positionChangesToolbar).observe($("editor-tabs"));
window.addEventListener("resize", positionChangesToolbar);
document.addEventListener("keydown", event => {
    if (event.key !== "Escape" || event.isComposing || !changesToolbar.matches(":popover-open")) return;
    const fromToolbar = changesToolbar.contains(document.activeElement);
    closeChangesToolbar();
    if (fromToolbar) {
        event.preventDefault();
        event.stopPropagation();
        if (trackingControl.hidden) focusEditorView();
        else changesToggle.focus();
    }
}, true);

function renderTabs() {
    if (changesToolbarDocument && documents.get(changesToolbarDocument.path) !== changesToolbarDocument) closeChangesToolbar();
    resetConversation.refreshDocument();
    $("editor-tabs").hidden = documents.size === 0;
    const pdfDerivative = Boolean(active && canPreview(active) && active.pdfInspection?.recognized);
    $("pdf-correct-open").hidden = !pdfDerivative;
    $("pdf-correct-open").disabled = Boolean(!pdfDerivative || active?.review || active?.reviewBusy || active?.saving);
    renderDocumentMode();
    $("tabs").replaceChildren(...[...documents.values()].map(item => {
        const tab = document.createElement("div");
        tab.className = "tab";
        const title = button(filename(item.path), () => display(item));
        title.className = "tab-title";
        title.setAttribute("aria-label", filename(item.path) + (hasChanges(item) ? ", unsaved changes" : ""));
        tab.classList.toggle("active", item === active);
        tab.classList.toggle("dirty", Boolean(hasChanges(item)));
        title.title = shownPath(item.path);
        if (item === active) title.setAttribute("aria-current", "true");
        const close = button("", () => closeTab(item));
        close.className = "tab-close";
        close.title = close.ariaLabel = `Close ${shownPath(item.path)}`;
        close.append(icon("x"));
        tab.append(title, close);
        return tab;
    }));
}

function closeTab(item) {
    if (choosing || mutating) return;
    if (item.saving) return status("Wait for the save to finish.");
    if (hasChanges(item) && !window.confirm(`Discard unsaved changes to ${filename(item.path)}?`)) return;
    if (item === active || item === changesToolbarDocument) closeChangesToolbar();
    item.cellDraft = null;
    clearPdfReviewSource(item);
    detachTabs([item.path], true);
}

function detachTabs(paths, focus) {
    const tabs = [...documents.values()];
    for (const path of paths) documents.delete(path);
    if (active && !documents.has(active.path)) {
        const index = tabs.indexOf(active);
        const survives = item => documents.has(item.path);
        const neighbor = tabs.slice(index + 1).find(survives) ?? tabs.slice(0, index).reverse().find(survives);
        if (neighbor) {
            display(neighbor, focus);
            return;
        }
        destroyEditor();
        editor = active = null;
        releaseEditorImage();
        $("editor").textContent = "Select a file.";
        if (focus) {
            if ($("files-pane").hidden) focusEditorView();
            else ($("files").querySelector("button") ?? $("file-menu")).focus();
        }
    }
    renderTabs();
    renderDetails();
    updateTreeSelection();
    rememberOpenDocuments();
    if (focus && active) {
        $("tabs").querySelector('[aria-current="true"]')?.focus();
    }
}

function cycleTabs(backward) {
    if (choosing || mutating || document.querySelector("dialog[open]")) return;
    const tabs = [...documents.values()];
    const next = tabCycleIndex(tabs.indexOf(active), tabs.length, backward);
    if (next === null) return;
    menus.close();
    display(tabs[next]);
    $("tabs").querySelector('[aria-current="true"]')?.scrollIntoView({block: "nearest", inline: "nearest"});
}

function setupPanes() {
    const layout = $("workspace-layout");
    const controls = ["files", "details"].map(pane => ({
        pane, panel: $(pane + "-pane"), divider: $(pane + "-divider"),
        boundary: $(pane + "-boundary"), toggle: $(pane + "-pane-toggle"),
    }));
    let wanted = {files: 260, details: Math.round(document.body.clientWidth * .22)};
    let visibility = {hidden: {}, beforeFocus: null};
    let sizes;
    const dividerSpace = () => controls.reduce((width, {boundary}) => width + boundary.offsetWidth, 0);
    const update = () => {
        if (layout.hidden) return;
        const total = layout.clientWidth;
        const space = dividerSpace();
        sizes = fitPanes(total, wanted.files, wanted.details, visibility.hidden, space);
        for (const {pane, divider} of controls) {
            layout.style.setProperty(`--${pane}-width`, `${sizes[pane]}px`);
            if (visibility.hidden[pane]) continue;
            const other = pane === "files" ? sizes.details : sizes.files;
            const {min, max, width} = paneWidth(total, pane, other, sizes[pane], space);
            divider.setAttribute("aria-valuemin", min);
            divider.setAttribute("aria-valuemax", max);
            divider.setAttribute("aria-valuenow", width);
        }
    };

    function show(next) {
        visibility = next;
        const focused = document.activeElement;
        let restoreFocus;
        for (const {pane, panel, divider, toggle} of controls) {
            const hidden = Boolean(visibility.hidden[pane]);
            if (hidden) {
                if (panel.contains(focused) || focused === divider) restoreFocus = toggle;
                for (const popover of panel.querySelectorAll(":popover-open")) popover.hidePopover();
            }
            panel.hidden = divider.hidden = hidden;
            toggle.setAttribute("aria-expanded", String(!hidden));
            const label = `${hidden ? "Show" : "Hide"} ${pane === "files" ? "Files" : "Details"} pane`;
            toggle.setAttribute("aria-label", label);
            toggle.title = label;
        }
        update();
        restoreFocus?.focus();
        if (editor) editor.requestMeasure();
    }

    for (const {pane, divider, toggle} of controls) {
        const direction = pane === "files" ? 1 : -1;
        const resize = requested => {
            const other = pane === "files" ? sizes.details : sizes.files;
            wanted[pane] = paneWidth(layout.clientWidth, pane, other, requested, dividerSpace()).width;
            update();
        };
        toggle.onclick = () => show(toggleSidePane(visibility, pane));
        let drag;
        divider.addEventListener("pointerdown", event => {
            if (event.button !== 0 || drag) return;
            event.preventDefault();
            divider.setPointerCapture(event.pointerId);
            drag = {id: event.pointerId, x: event.clientX, width: sizes[pane]};
            divider.classList.add("dragging");
            divider.focus({preventScroll: true});
        });
        divider.addEventListener("pointermove", event => {
            if (drag?.id === event.pointerId) resize(drag.width + direction * (event.clientX - drag.x));
        });
        divider.addEventListener("lostpointercapture", event => {
            if (drag?.id !== event.pointerId) return;
            drag = null;
            divider.classList.remove("dragging");
        });
        divider.addEventListener("keydown", event => {
            const adjustment = {ArrowLeft: -16 * direction, ArrowRight: 16 * direction}[event.key];
            if (adjustment === undefined) return;
            event.preventDefault();
            resize(sizes[pane] + adjustment);
        });
    }
    show(visibility);
    new ResizeObserver(update).observe(layout);
    return {
        get hidden() { return visibility.hidden; },
        get focused() { return Boolean(visibility.hidden.files && visibility.hidden.details); },
        toggleFocus() {
            show(toggleFocusMode(visibility));
            focusEditorView();
        },
    };
}

function setBase(item, base) {
    item.base = base;
    item.text = base.text;
    item.editorState = null;
    item.cellDraft = null;
    item.review = null;
    item.pendingAI = null;
    item.aiRanges = null;
    item.reviewPreimage = null;
    const text = base.text ?? "";
    const unsupported = /\r(?!\n)/.test(text) ||
        (/\r\n/.test(text) && /(?<!\r)\n/.test(text));
    const future = item.kind === "sheet" && futureSheet(text);
    item.sheetProblem = null;
    item.sheetMode = future || unsupported ? "source" : item.sheetMode;
    item.readOnly = !["markdown","sheet"].includes(item.kind) || base.text === null || unsupported || future;
    item.problem = future ? "Unsupported spreadsheet version. Source is read-only." :
        isPng(item.path) ? null : ["markdown","sheet"].includes(item.kind) && unsupported ?
        "Mixed or standalone CR line endings. This file is read only." : base.reason;
}

const normalizeCrlf = EditorState.transactionFilter.of(transaction => {
    const { lineBreak } = transaction.startState;
    if (!transaction.docChanged || lineBreak === "\n" ||
        !(transaction.isUserEvent("input") || transaction.isUserEvent("paste"))) return transaction;
    let changed = false;
    const changes = [];
    transaction.changes.iterChanges((from, to, _fromB, _toB, inserted) => {
        const text = inserted.sliceString(0, inserted.length, lineBreak);
        const insert = text.replace(/\r\n|\r|\n/g, lineBreak);
        changed ||= insert !== text;
        changes.push({ from, to, insert });
    });
    if (!changed) return transaction;
    // Each bare break becomes one separator, so positions and the selection are unchanged.
    return {
        changes, selection: transaction.selection, scrollIntoView: transaction.scrollIntoView,
        userEvent: transaction.annotation(Transaction.userEvent),
    };
});

function labelFor(item) {
    return EditorView.contentAttributes.of({ "aria-label": filename(item.path), tabindex: "0" });
}

const canPreview = item => item?.kind === "markdown" && !item.readOnly;
const documentModes = {
    sheet: [["live", "Preview"], ["source", "Source"]],
    markdown: [["preview", "Preview"], ["source", "Source"]],
    svg: [["preview", "Preview"], ["source", "Source"]],
};
let markdownVisible = false;
const previewWidthInput = $("settings-preview-width");
const previewWidthKey = "offish.previewColumnWidth";
previewWidthInput.value = localStorage.getItem(previewWidthKey) ?? previewWidthInput.defaultValue;
if (!previewWidthInput.validity.valid) previewWidthInput.value = previewWidthInput.defaultValue;
let previewWidth = previewWidthInput.valueAsNumber;
function applyPreviewWidth() {
    document.documentElement.style.setProperty("--preview-column-width", `${previewWidth}in`);
    editor?.requestMeasure();
}
applyPreviewWidth();

function markdownView(item) {
    return item?.markdownMode === "source" ? "source" : "preview";
}

function wysiwygPreview(item) {
    return markdownView(item) !== "source" && !markdownVisible;
}

function activeDocumentMode() {
    if (active?.kind === "sheet" && !active.readOnly) return {kind:"sheet", value:active.sheetMode ?? "live"};
    if (canPreview(active)) return {kind: "markdown", value: markdownView(active)};
    if (active && isSvg(active.path)) return {kind: "svg", value: active.svgMode ?? "preview"};
    return null;
}

function renderDocumentMode() {
    const button = $("document-mode");
    const current = activeDocumentMode();
    const tracking = $("markdown-track-changes");
    trackingControl.hidden = !canPreview(active);
    tracking.disabled = Boolean(active?.saving || active?.review || active?.reviewBusy || active?.conflict);
    tracking.setAttribute("aria-pressed", String(Boolean(active?.editorState && active.markdownReview?.trackingEnabled(active.editorState))));
    updateChangeToolbar();
    button.hidden = !current;
    if (!current) return positionChangesToolbar();
    const options = documentModes[current.kind];
    const label = options.find(([value]) => value === current.value)?.[1] ?? options[0][1];
    button.textContent = label;
    button.disabled = Boolean(active?.reviewBusy);
    button.setAttribute("aria-label", `${label}. Switch mode`);
    positionChangesToolbar();
}

function sourceLineNumbers(item) {
    const source = (canPreview(item) && markdownView(item) === "source") || (isSvg(item.path) && item.svgMode === "source");
    return source || item.kind === "sheet" ? lineNumbers() : [];
}

function sourceEditorActive(view) {
    if (!view?.hasFocus || view.state.readOnly || !active) return false;
    if (active.review || active.reviewBusy || active.readOnly) return false;
    if (active.kind === "sheet") return active.sheetMode === "source";
    if (canPreview(active)) return true;
    if (isSvg(active.path)) return active.svgMode === "source";
    return true;
}

function sourceLineCommand(command) {
    return view => sourceEditorActive(view) && command(view);
}

function enterMarkdown(view) {
    if (active?.kind !== "markdown" || view.composing || view.state.readOnly) return false;
    const {head, empty} = view.state.selection.main;
    const edit = empty && usePreview(active) && listEnter(view.state.doc.toString(), head, "\n");
    // Let CodeMirror insert one newline instead of relying on the browser's contenteditable behavior.
    if (!edit) return insertNewline(view);
    view.dispatch({
        changes: {from: edit.from, to: edit.to, insert: edit.insert},
        selection: {anchor: edit.caret},
        userEvent: "input",
    });
    return true;
}

function insertDocumentSpaces(view) {
    if (view.state.readOnly) return false;
    if (!view.composing && view.state.selection.main.empty && canPreview(active)) {
        const edit = listTab(view.state.doc.toString(), view.state.selection.main.head, "\n");
        if (edit) {
            view.dispatch({
                changes: {from: edit.from, to: edit.to, insert: edit.insert},
                selection: {anchor: edit.caret},
                userEvent: "input",
            });
            return true;
        }
    }
    view.dispatch(view.state.replaceSelection("  "), {scrollIntoView: true, userEvent: "input"});
    return true;
}

function removeDocumentSpaces(view) {
    if (view.state.readOnly) return false;
    const range = view.state.selection.main;
    if (!range.empty) return true;
    const before = view.state.sliceDoc(Math.max(0, range.from - 2), range.from);
    const count = before.endsWith("  ") ? 2 : before.endsWith(" ") ? 1 : 0;
    if (count) view.dispatch({changes: {from: range.from - count, to: range.from}, userEvent: "delete"});
    return true;
}
const usePreview = item => canPreview(item) && markdownView(item) !== "source";

function finishCell(item, draft) {
    if (item.cellDraft !== draft) return;
    item.cellDraft = null;
    draft?.onFinish?.();
    renderTabs();
    renderDetails();
}

async function applyCell(item, draft = item.cellDraft) {
    if (!draft || item.cellDraft !== draft) return;
    if (draft.pending) return draft.pending;
    if (!editedCell(item)) return finishCell(item, draft);
    const replacement = draft.value;
    draft.pending = (async () => {
        const sheet = draft.sheet ? await invoke("sheet_view", {
            source:draft.source, edit:{address:draft.address, input:replacement},
            operation:null, path:item.path,
        }) : null;
        if (sheet?.upgrade) {
            const accepted = confirm(`This change needs Offish Sheet v2.\n\n${draft.source.split("\n")[0]} → version: 2\n\nAccept the upgrade and apply the change?`);
            if (!accepted) throw new Error("The version upgrade was cancelled.");
            sheet.source = sheet.upgrade.source;
        }
        const {from, to, text} = sheet ? {from:0, to:item.editorState.doc.length, text:sheet.source} : await invoke("edit_table_cell", {
            source: draft.source, address: draft.address, replacement,
        });
        if (item.cellDraft !== draft || documents.get(item.path) !== item) return;
        if (draft.value !== replacement || item.text !== draft.source) {
            throw new Error("The cell changed during validation. Apply the edit again.");
        }
        const focused = active === item && document.activeElement?.matches(".cm-editable-table textarea");
        const changes = item.editorState.changes({from, to, insert: text});
        const transaction = {
            changes,
            annotations: isolateHistory.of("full"),
            userEvent: "input.table",
        };
        finishCell(item, draft);
        if (sheet && sheet.source === draft.source) return;
        if (active === item) {
            if (sheet) item.nextSheetView = sheet;
            editor.dispatch(transaction);
            if (focused) editor.focus();
            if (sheet && replacement.startsWith("=") && replacement.includes("!")) {
                offerAddressNames(item, draft.address, replacement);
            }
        } else {
            item.editorState = item.editorState.update(transaction).state;
            item.text = (draft.source.startsWith("\uFEFF") ? "\uFEFF" : "") + item.editorState.sliceDoc();
            renderTabs();
        }
        return {changes, source: item.text};
    })();
    try { return await draft.pending; }
    finally { draft.pending = null; }
}

function offerAddressNames(item, address, formula) {
    const owner = grid;
    if (!owner) return;
    const path = item.path;
    const workspace = workspaceId;
    let source = item.text;
    const seen = new Set();
    const sameDraft = () => documents.get(path) === item && path === item.path && source === item.text &&
        !item.cellDraft && !item.review && !item.reviewBusy && workspace === workspaceId;
    const current = () => active === item && grid === owner && sameDraft();
    async function next(restoreFocus = false) {
        if (!current()) return;
        const offers = await invoke("sheet_link_names", {workspaceId: workspace, path, formula});
        if (!current() || document.querySelector("dialog[open]")) return;
        const offer = offers.find(candidate => !seen.has(candidate.file + "!" + candidate.address));
        if (!offer) { if (restoreFocus) owner.focus(); return; }
        seen.add(offer.file + "!" + offer.address);
        owner.offerLinkName(offer, {
            focus: () => owner.focus(),
            next: () => next(true).catch(report),
            async apply(name) {
                if (!current()) throw new Error("The formula changed. Finish editing it to open a new prompt.");
                const target = documents.get(path.split("/")[0] + "/" + offer.file);
                if (name !== offer.name && target && (hasChanges(target) || target.saving || target.review || target.reviewBusy || target.conflict)) {
                    throw new Error("Finish the open changes in the linked worksheet before naming its cell.");
                }
                const choice = {file: offer.file, address: offer.address, revision: offer.revision, name};
                const rewritten = await invoke("name_sheet_link", {workspaceId: workspace, path, formula, choice});
                try {
                    if (!sameDraft()) throw new Error("The formula changed before it could use the linked name.");
                    const view = await invoke("sheet_view", {source, edit: {address, input: rewritten}, operation: null, path});
                    if (!sameDraft() || !view.source) throw new Error("The formula could not be updated with the linked name.");
                    applySheetSource(item, view.source, view);
                    source = item.text;
                    formula = rewritten;
                } catch (error) {
                    if (!current()) report(error);
                    throw error;
                } finally {
                    if (target && name !== offer.name) refresh().catch(report);
                }
            },
        });
    }
    // Let the grid finish its Enter, Tab or pointer navigation before focusing the prompt.
    next().catch(report);
}

async function applySheetOperation(item, operation, copyOnly = false, guard) {
    if (!copyOnly && (item.review || item.reviewBusy)) throw new Error("Finish the spreadsheet review first.");
    const source = item.text;
    const view = await invoke("sheet_view", {source, edit: null, operation, path: item.path});
    const decision = acceptSheetOperationReply({
        guard, item, current: documents.get(item.path), source, copyOnly,
    });
    if (decision === "canceled") return;
    if (decision !== "ok") throw new Error(decision === "review" ? "Finish the spreadsheet review first." : "The spreadsheet changed during validation. Try again.");
    if (copyOnly) return view.clipboard;
    if (view.upgrade) {
        const accepted = confirm(`This change needs Offish Sheet v2.\n\n${source.split("\n")[0]} → version: 2\n${view.upgrade.trigger ?? operation.type ?? "edit"} ${operation.address ?? operation.range ?? operation.origin ?? ""}\n\nAccept the upgrade and apply the change?`);
        if (!accepted) return;
        applySheetSource(item, view.upgrade.source, view);
        return view;
    }
    if (!view.source || view.source === source) return view;
    applySheetSource(item, view.source, view);
    return view;
}

function applySheetSource(item, source, view) {
    const transaction = {
        changes: {from: 0, to: item.editorState.doc.length, insert: source},
        annotations: isolateHistory.of("full"),
        userEvent: "input.table",
    };
    if (active === item) {
        item.nextSheetView = view;
        editor.dispatch(transaction);
    } else {
        item.editorState = item.editorState.update(transaction).state;
        item.text = (item.text.startsWith("\uFEFF") ? "\uFEFF" : "") + item.editorState.sliceDoc();
        renderTabs();
    }
    return view;
}

function renderSheetReview(item) {
    const host = $("editor");
    const existing = host.querySelector(".sheet-review");
    if (item?.kind !== "sheet" || !item.review) {
        existing?.remove();
        return;
    }
    const key = `${item.review.operation_id}:${item.reviewBusy ? 1 : 0}`;
    if (existing?.dataset.key === key) return;
    existing?.remove();
    const panel = document.createElement("div");
    panel.className = "sheet-review";
    panel.dataset.key = key;
    panel.setAttribute("role", "region");
    panel.ariaLabel = "Spreadsheet review";
    const summary = item.sheetReview ?? {direct: [], recalculated: []};
    const title = document.createElement("strong");
    title.textContent = "Proposed spreadsheet changes";
    const direct = document.createElement("div");
    direct.className = "sheet-results";
    direct.textContent = item.pendingAI?.stale ? "The spreadsheet changed. Reject this review before requesting another." :
        (summary.direct ?? []).join("\n") || "No cell changes";
    const recalc = document.createElement("div");
    recalc.className = "sheet-results";
    recalc.textContent = "Recalculated\n" + ((summary.recalculated ?? []).join("\n") || "No other results changed");
    const actions = document.createElement("div");
    actions.className = "review-actions";
    const hunk = item.review.hunks[0];
    const accept = document.createElement("button");
    accept.type = "button";
    accept.textContent = "Accept";
    accept.disabled = Boolean(item.reviewBusy || item.pendingAI?.stale);
    accept.dataset.reviewAccept = hunk.id ?? "document";
    accept.onclick = () => decideReview(item, true, hunk).catch(report);
    const reject = document.createElement("button");
    reject.type = "button";
    reject.textContent = "Reject";
    reject.disabled = Boolean(item.reviewBusy);
    reject.onclick = () => decideReview(item, false, hunk).catch(report);
    actions.append(accept, reject);
    panel.append(title, direct, recalc, actions);
    host.append(panel);
}

function tableActions(item) {
    let latestRequest = 0;
    const current = address => {
        const draft = item.cellDraft;
        return draft && Object.keys(address).every(key => address[key] === draft.address[key]) ? draft : null;
    };
    return {
        current, report, save,
        async begin(address) {
            const request = ++latestRequest;
            const view = editor;
            if (item.cellDraft) {
                const draft = item.cellDraft;
                if (current(address) && !draft.pending) return draft;
                try {
                    const applied = await applyCell(item, draft);
                    if (applied) {
                        if (applied.source !== item.text) return;
                        address = {
                            ...address,
                            table_from: applied.changes.mapPos(address.table_from, -1),
                            table_to: applied.changes.mapPos(address.table_to, 1),
                        };
                    }
                } catch (error) {
                    if (request !== latestRequest || editor !== view) return;
                    draft.focus?.();
                    throw error;
                }
            }
            const stillOpening = () => request === latestRequest && editor === view &&
                active === item && !item.cellDraft && usePreview(item) && !item.review && !item.reviewBusy;
            if (!stillOpening()) return;
            const source = item.text;
            try {
                const {text} = await invoke("inspect_table_cell", {source, address});
                if (!stillOpening() || source !== item.text) return;
                return item.cellDraft = {source, address, original: text, value: text};
            } catch (error) {
                if (stillOpening() && source === item.text) throw error;
            }
        },
        change(draft, value) {
            if (item.cellDraft !== draft) return;
            const before = hasChanges(item);
            draft.value = value;
            if (editedCell(item)) dismissCreationUndoFor(item.path);
            if (Boolean(before) !== Boolean(hasChanges(item))) {
                renderTabs();
                renderDetails();
            }
        },
        apply: draft => applyCell(item, draft),
        cancel: draft => finishCell(item, draft),
        async leave(address, direction) {
            const request = ++latestRequest;
            const view = editor;
            if (active !== item || !view || view.state.readOnly) return;
            const source = item.text;
            const {number} = view.state.doc.lineAt(direction > 0 ? address.table_to : address.table_from);
            if (direction < 0 && number === 1) return;
            // Cell line breaks are encoded as <br>, so the boundary line
            // number stays valid even when committing changes its offsets.
            const applied = await applyCell(item);
            if (request !== latestRequest || active !== item || editor !== view || item.cellDraft ||
                !usePreview(item) || item.review || item.reviewBusy || view.state.readOnly ||
                (applied?.source ?? source) !== item.text || !view.dom.contains(document.activeElement)) return;
            const exit = tableExit(view.state, number, direction, view.state.field(item.markdownReview.field));
            if (exit) {
                view.dispatch(exit);
                view.focus();
            }
        },
    };
}

async function openPreviewLink(item, destination) {
    if (active !== item) return;
    const target = previewLinkTarget(item.path, destination);
    if (!target) throw new Error("This link does not point to a workspace document or a supported URL.");
    if (target.external) return invoke("open_markdown_url", {destination: target.external});
    const opened = target.path === item.path ? item : await open(target.path, isMarkdown(target.path) ? "markdown" : "reference");
    if (!opened || !target.anchor || active !== opened || !editor || opened.kind !== "markdown") return;
    const anchor = markdownAnchor(editor.state.doc, previewLanguage.parser, target.anchor);
    if (anchor == null) return status("Heading not found: " + target.anchor);
    jumpToMarkdown(editor, anchor);
}

function previewFor(item) {
    const simple = wysiwygPreview(item);
    return usePreview(item) ? markdownPreview(reference => invoke("read_preview_image", {
        path: item.path, reference,
    }), {
        simple,
        revisions: state => item.pendingAI ? pendingRanges(item, state) : [],
        actions: tableActions(item),
        openLink: destination => openPreviewLink(item, destination).catch(report),
        async structure(view, from, to, operation, row, column) {
            const available = () => active === item && editor === view && usePreview(item) &&
                !item.review && !item.reviewBusy && !view.state.readOnly;
            if (!available()) return;
            const draft = item.cellDraft;
            try {
                const applied = await applyCell(item, draft);
                if (!available() || item.cellDraft) return;
                if (applied) {
                    if (applied.source !== item.text) return;
                    from = applied.changes.mapPos(from, -1);
                    to = applied.changes.mapPos(to, 1);
                }
                const state = view.state;
                let node = syntaxTree(state).resolveInner(from, 1);
                while (node && node.name !== "Table") node = node.parent;
                if (node?.from !== from || node.to !== to) return;
                const edits = tableStructureChanges(state, node, operation, row, column);
                if (!edits.length) return;
                let changes = state.changes(edits);
                if (item.markdownReview.trackingEnabled(state)) {
                    const text = changes.apply(state.doc).sliceString(
                        changes.mapPos(from, -1), changes.mapPos(to, 1), state.lineBreak);
                    changes = {from, to, insert: text};
                }
                view.dispatch({changes, userEvent: "input.table", annotations: isolateHistory.of("full")});
                const table = view.dom.querySelector(`[data-table-start="${from}"]`);
                const targetRow = table?.rows[Math.min(row, table.rows.length - 1)];
                const targetCell = targetRow?.cells[Math.min(column, targetRow.cells.length - 1)];
                const control = targetCell?.querySelector("button");
                if (control) control.focus();
                else view.focus();
            } catch (error) {
                draft?.focus?.();
                report(error);
            }
        },
    }) : [];
}

function markdownReviewFor(item) {
    const review = markdownReview(previewLanguage.parser, {
        tracking: state => !item.review && !item.reviewBusy && review.trackingEnabled(state),
        preview: () => usePreview(item) && !item.review,
        blocked: status,
        author: () => markdownAuthor,
    });
    return review;
}

async function toggleMarkdownTracking() {
    const item = active;
    if (!editor || !canPreview(item) || item.saving || item.review || item.reviewBusy || item.conflict || choosing || mutating) return;
    const {base, path} = item;
    const state = editor.state;
    const enabled = !item.markdownReview.trackingEnabled(state);
    const bom = base.text.startsWith("\uFEFF") ? "\uFEFF" : "";
    const savedDoc = state.toText(base.text.slice(bom.length));
    const edit = trackChangesEdit(savedDoc, state.lineBreak, previewLanguage.parser, enabled);
    const updated = ChangeSet.of(edit, savedDoc.length, state.lineBreak).apply(savedDoc);
    const text = bom + updated.sliceString(0, updated.length, state.lineBreak);
    item.saving = true;
    renderTabs();
    renderDetails();
    try {
        const result = await invoke("save_source_edits", {path, base: base.revision, batch: sourceEditBatch(base.text, text)});
        if (documents.get(path) !== item) return;
        if (result.status === "conflict") {
            item.conflict = result.disk;
            status("Track Changes could not be saved because the disk version changed.");
            return;
        }
        item.base = {text, revision: result.revision};
        const draft = item.editorState;
        const changes = draft.changes(trackChangesEdit(draft.doc, draft.lineBreak, previewLanguage.parser, enabled));
        if (!changes.empty) {
            const spec = {changes, selection: draft.selection.map(changes, 1),
                annotations: Transaction.addToHistory.of(false), filter: false};
            if (active === item) editor.dispatch(spec);
            else {
                item.editorState = draft.update(spec).state;
                item.text = bom + item.editorState.sliceDoc();
            }
        }
        await loadReviewHistory(item).catch(report);
        loadPdfInspection(item).catch(() => {});
        await reloadTree().catch(report);
    } finally {
        item.saving = false;
        renderTabs();
        renderDetails();
    }
}
$("markdown-track-changes").onclick = () => toggleMarkdownTracking().catch(report);

function trackedChanges(state = editor?.state) {
    if (!state || !active?.markdownReview || active.reviewBusy) return [];
    if (active.pendingAI) return state.sliceDoc() === active.text.replace(/^\uFEFF/, "") ? pendingRanges(active, state) : [];
    if (active.review) return [];
    return trackedRevisionGroups(state.field(active.markdownReview.field, false) ?? []);
}

function pendingRanges(item, state) {
    if (!item.pendingAI || item.pendingAI.stale) return [];
    if (item.aiRanges?.doc === state.doc) return item.aiRanges.ranges;
    const ranges = reviewHunks(state, item.text, item.review).map(hunk => ({
        ...hunk, ai: true, contentFrom: hunk.from, contentTo: hunk.to,
        kind: hunk.edit.expected ? (hunk.edit.replacement ? "replacement" : "deletion") : "insertion",
        metadata: {author: item.pendingAI.author, date: item.pendingAI.date},
    }));
    item.aiRanges = {doc: state.doc, ranges};
    return ranges;
}

function decodePrefix(source, bytes) {
    return new TextDecoder("utf-8", {fatal: true, ignoreBOM: true}).decode(new TextEncoder().encode(source).subarray(0, bytes));
}

async function readPendingAI(path, base, kind) {
    if (!base.text?.includes("offish:ai-review ")) return;
    const pending = await invoke("pending_ai_edit", {path});
    if (!pending || pending.proposal.base_revision !== base.revision) return;
    if (kind === "sheet" && !pending.stale) {
        const source = decodePrefix(base.text, pending.body_bytes);
        const [{edit}] = pending.proposal.hunks;
        const candidate = decodePrefix(source, edit.from) + edit.replacement +
            source.slice(decodePrefix(source, edit.to).length);
        try {
            pending.sheetReview = await invoke("sheet_review", {source, candidate, path});
        } catch (error) {
            pending.stale = true;
            report(error);
        }
    }
    return pending;
}

function installPendingAI(item, pending) {
    if (!pending) return;
    item.pendingAI = pending;
    item.review = pending.proposal;
    item.sheetReview = pending.sheetReview;
}

async function loadPendingAI(item) {
    const {path, base, kind} = item;
    const pending = await readPendingAI(path, base, kind);
    if (item.base === base) installPendingAI(item, pending);
}

async function stageDocumentRevision(path, proposal, chatId, item, reveal) {
    const epoch = viewEpoch;
    let installed = false;
    if (item) {
        item.saving = item.reviewBusy = true;
        updateReviewEditor(item);
        renderTabs();
    }
    try {
        const result = await invoke("stage_ai_edit", {path, proposal, chatId, date: new Date().toISOString()});
        if (result.status === "conflict") throw new Error("The document changed. Request a new edit.");
        if (!item || epoch !== viewEpoch || documents.get(path) !== item) return;
        const staged = await invoke("read_document", {path});
        if (staged.revision !== result.revision) throw new Error("The document changed after staging the review.");
        const pending = await readPendingAI(path, staged, item.kind);
        if (epoch !== viewEpoch || documents.get(path) !== item) return;
        setBase(item, staged);
        installPendingAI(item, pending);
        installed = true;
    } finally {
        if (item) {
            item.saving = item.reviewBusy = false;
            if (epoch === viewEpoch && documents.get(path) === item) {
                if (installed && (reveal || active === item)) display(item, false);
                else if (item.editorState) updateReviewEditor(item);
                renderTabs();
                renderDetails();
            }
        }
    }
    if (reveal && active === item) {
        const change = !item.review && trackedChanges().find(isTrackedAI);
        if (change) {
            editor.dispatch({selection: {anchor: change.contentFrom}, scrollIntoView: true});
            editor.focus();
        } else focusReviewHunk(item);
    }
}

function currentChange(changes, position) {
    return changes.find(range => (range.members ?? [range]).some(member => position >= member.from && position <= member.to));
}

function updateChangeToolbar() {
    const changes = trackedChanges();
    const current = changes.length && currentChange(changes, editor.state.selection.main.head);
    for (const action of ["previous", "next", "accept-all", "reject-all"]) {
        $("markdown-change-" + action).disabled = !changes.length;
    }
    if (active?.pendingAI?.stale && !active.reviewBusy) $("markdown-change-reject-all").disabled = false;
    for (const action of ["accept", "reject"]) $("markdown-change-" + action).disabled = !current;
}

function goToChange(direction) {
    if (!editor) return;
    const changes = trackedChanges();
    const position = editor.state.selection.main.head;
    const next = direction > 0
        ? changes.find(range => range.from > position) ?? changes[0]
        : changes.findLast(range => range.to < position) ?? changes.at(-1);
    if (next) editor.dispatch({selection: {anchor: next.contentFrom}, scrollIntoView: true});
    editor.focus();
}

function resolveChangesFromToolbar(accept, all, stay) {
    const view = editor;
    const changes = trackedChanges();
    if (!view) return;
    if (active?.pendingAI) {
        const item = active;
        const position = view.state.selection.main.head;
        const ids = all ? item.review.hunks.map(hunk => hunk.id)
            : [currentChange(changes, position)?.id].filter(Boolean);
        if (ids.length) {
            decidePendingAI(item, accept, ids, all || stay).then(resolved => {
                if (resolved && all && active === item && !item.pendingAI) resolveChangesFromToolbar(accept, true, true);
            }).catch(report);
        }
        return;
    }
    if (view.state.readOnly || !changes.length) return;
    const field = active.markdownReview.field;
    const {state} = view;
    let draft = state;
    let combined = state.changes([]);
    const current = currentChange(changes, state.selection.main.head);
    if (!all && !current) return;
    for (let remaining = all ? changes : [current]; remaining.length;) {
        const range = remaining[0];
        const resolved = resolveReviewRange(range, accept, draft.field(field));
        if (!resolved) return status("Resolve the overlapping comment or change first.");
        const step = draft.changes(resolved);
        combined = combined.compose(step);
        if (!all) break;
        draft = draft.update({changes: step, filter: false}).state;
        remaining = trackedChanges(draft);
    }
    const position = combined.mapPos(state.selection.main.head);
    let next;
    if (!all && !stay) {
        const after = trackedChanges(state.update({changes: combined, filter: false}).state);
        next = after.find(range => range.from >= combined.mapPos(current.to)) ?? after[0];
    }
    view.dispatch({changes: combined, selection: {anchor: next?.contentFrom ?? position},
        scrollIntoView: true, userEvent: "input.review", annotations: isolateHistory.of("full")});
    view.focus();
}

$("markdown-change-previous").onclick = () => goToChange(-1);
$("markdown-change-next").onclick = () => goToChange(1);
$("markdown-change-accept").onclick = event => resolveChangesFromToolbar(true, false, event.ctrlKey);
$("markdown-change-reject").onclick = event => resolveChangesFromToolbar(false, false, event.ctrlKey);
$("markdown-change-accept-all").onclick = () => resolveChangesFromToolbar(true, true, true);
$("markdown-change-reject-all").onclick = () => resolveChangesFromToolbar(false, true, true);

function bytesToBlobUrl(bytes, mime = "image/png") {
    return URL.createObjectURL(new Blob([new Uint8Array(bytes)], {type: mime}));
}

function clearPdfReviewSource(item) {
    if (!item) return;
    item.reviewSourceRequest = null;
    if (item.reviewSource?.imageUrl) URL.revokeObjectURL(item.reviewSource.imageUrl);
    item.reviewSource = null;
}

async function loadPdfInspection(item) {
    if (!item || !canPreview(item)) {
        if (item) item.pdfInspection = null;
        return null;
    }
    const {path, base} = item;
    const request = item.pdfInspectionRequest = {};
    try {
        const inspection = await invoke("inspect_pdf_derivative", {path});
        if (documents.get(path) !== item || item.base !== base || item.pdfInspectionRequest !== request) return null;
        item.pdfInspection = inspection;
        if (active === item) renderTabs();
        return inspection;
    } catch {
        if (documents.get(path) === item && item.pdfInspectionRequest === request) {
            item.pdfInspection = null;
            if (active === item) renderTabs();
        }
        return null;
    }
}

async function loadPdfReviewPage(item, chatId, proposal) {
    const ref = proposal?.source_reference;
    if (!ref || chatId == null) return;
    clearPdfReviewSource(item);
    const request = item.reviewSourceRequest = {};
    item.reviewSource = {
        sourceLabel: ref.source_label,
        page: ref.page,
        imageUrl: null,
        loading: true,
        error: "",
    };
    updateReviewEditor(item);
    try {
        const rendered = await invoke("read_pdf_review_page", {
            chatId,
            operationId: proposal.operation_id,
            path: item.path,
            baseRevision: proposal.base_revision,
        });
        const imageUrl = bytesToBlobUrl(rendered.bytes, rendered.mime || "image/png");
        if (documents.get(item.path) !== item || item.review !== proposal || item.reviewSourceRequest !== request) {
            URL.revokeObjectURL(imageUrl);
            return;
        }
        item.reviewSource = {
            sourceLabel: rendered.source_label || ref.source_label,
            page: rendered.page || ref.page,
            imageUrl,
            loading: false,
            error: "",
        };
        updateReviewEditor(item);
    } catch (error) {
        if (documents.get(item.path) !== item || item.review !== proposal || item.reviewSourceRequest !== request) return;
        item.reviewSource = {
            sourceLabel: ref.source_label,
            page: ref.page,
            imageUrl: null,
            loading: false,
            error: String(error),
        };
        updateReviewEditor(item);
    }
}

function reviewFor(item, state) {
    if (!item.review) return item.reviewBusy ? inlineReview([], true) : [];
    const reference = item.review.source_reference ? (item.reviewSource ?? {
        sourceLabel: item.review.source_reference.source_label,
        page: item.review.source_reference.page,
        imageUrl: null,
        loading: true,
        error: "",
    }) : null;
    if (item.kind === "sheet") {
        return [EditorState.readOnly.of(true), EditorView.editable.of(false)];
    }
    if (item.pendingAI) {
        const body = decodePrefix(item.text, item.pendingAI.body_bytes).replace(/^\uFEFF/, "");
        const hunks = item.pendingAI.stale ? [] : reviewHunks(state, item.text, item.review);
        return trackedAIReview(hunks, state.toText(body).length, state, usePreview(item));
    }
    const hunks = reviewHunks(state, item.text, item.review);
    return inlineReview(hunks, item.reviewBusy,
        (accept, hunk) => decideReview(item, accept, hunk).catch(report),
        index => focusReviewHunk(item, index), reference);
}

function reviewPreviewFor(item) {
    return item.review && !item.pendingAI ? [] : previewFor(item);
}

function updateReviewEditor(item) {
    if (active === item && editor) {
        if (item.kind === "sheet") {
            if (item.reviewBusy) renderSheetReview(item);
            else syncSheet(item);
        }
        editor.dispatch({effects: [
            editorPreview.reconfigure(reviewPreviewFor(item)),
            editorReview.reconfigure(reviewFor(item, editor.state)),
        ]});
    } else if (item.editorState) {
        item.editorState = item.editorState.update({effects: [
            editorPreview.reconfigure(reviewPreviewFor(item)),
            editorReview.reconfigure(reviewFor(item, item.editorState)),
        ]}).state;
    }
}

const reviewable = item => canPreview(item) || (item?.kind === "sheet" && !item.readOnly);
const canReview = item => reviewable(item) && !item.sheetProblem && !hasChanges(item) && !item.cellDraft &&
    !item.saving && !item.conflict && item.recovered == null;

function renderReview() {
    const item = active;
    const reviewing = Boolean(item?.review && (!item.pendingAI || item.kind === "sheet" || item.pendingAI.stale));
    const pending = item?.reviewHistory?.recovery === "conflict";
    const available = canReview(item) && !pending;
    const checkpoints = item?.reviewHistory?.checkpoints ?? [];
    const select = $("review-checkpoints");
    const selected = select.value;
    const key = JSON.stringify([item?.path, checkpoints]);
    if (select.dataset.history !== key) {
        const options = [...checkpoints].reverse().map(checkpoint => {
            const option = document.createElement("option");
            option.value = checkpoint.id;
            const change = checkpoint.hunk_ids.join(", ");
            option.textContent = `#${checkpoint.id}${change ? " · " + change : ""}` +
                (checkpoint.restorable ? "" : " · restore unavailable");
            return option;
        });
        select.replaceChildren(...options);
        if (options.some(option => option.value === selected)) select.value = selected;
        select.dataset.history = key;
    }
    $("checkpoint-open").disabled = !checkpoints.length;
    if (!checkpoints.length) closeCheckpointPopover();
    select.disabled = Boolean(item?.saving);
    $("review-jump").hidden = $("review-close").hidden = !reviewing;
    $("review-jump").disabled = $("review-close").disabled = Boolean(item?.saving);
    $("review-restore").disabled = !available ||
        !checkpoints.find(checkpoint => checkpoint.id === Number(select.value))?.restorable;
    $("review-delete").disabled = !available;
    $("review-recovery").hidden = !pending;
    $("review-compare").disabled = Boolean(item?.saving);
    $("review-keep-disk").disabled = !canReview(item);
    const preimage = item?.reviewPreimage;
    $("review-preimage").hidden = $("review-preimage").labels[0].hidden =
        $("review-keep-disk").hidden = preimage == null;
    if ($("review-preimage").value !== (preimage ?? "")) $("review-preimage").value = preimage ?? "";
    const message = item?.pendingAI?.stale ? "The document or a linked input changed. Reject the pending AI revisions before starting another review." : {
        original_on_disk: "Review was interrupted. The original is on disk. You can start a fresh review.",
        committed: "An interrupted review was recovered. Check the current file and its checkpoints.",
        conflict: "Review was interrupted and the file changed. Compare the saved preimage with the current file.",
    }[item?.reviewHistory?.recovery];
    if ($("review-message").textContent !== (message ?? "")) $("review-message").textContent = message ?? "";
    $("review-message").hidden = !message;
    $("review").hidden = !reviewable(item) || !(reviewing || message);
}

async function loadReviewHistory(item) {
    if (!reviewable(item)) return;
    const {path, base} = item;
    const request = item.reviewHistoryRequest = {};
    const history = await invoke("review_history", {path});
    if (documents.get(path) !== item || item.base !== base || item.reviewHistoryRequest !== request) return;
    item.reviewHistory = history;
    if (history.recovery !== "conflict") item.reviewPreimage = null;
    if (active === item) renderDetails();
}

function focusReviewHunk(item, index = 0) {
    if (active !== item) return;
    if (!item.review) {
        focusEditorView();
        return;
    }
    const view = editor;
    const proposal = item.review;
    if (item.kind === "sheet") {
        requestAnimationFrame(() => {
            if (proposal !== item.review || item.reviewBusy) return;
            ($("editor").querySelector("[data-review-accept]") ?? $("review-jump")).focus();
        });
        return;
    }
    if (item.pendingAI) {
        const ranges = pendingRanges(item, view.state);
        const range = ranges[Math.min(index, ranges.length - 1)];
        if (range) view.dispatch({selection: {anchor: range.contentFrom}, scrollIntoView: true});
        view.focus();
        return;
    }
    const hunks = reviewHunks(view.state, item.text, proposal);
    const {id, anchor} = hunks[Math.min(index, hunks.length - 1)];
    view.dispatch({effects: EditorView.scrollIntoView(anchor, {y: "center"})});
    requestAnimationFrame(() => requestAnimationFrame(() => {
        if (view !== editor || proposal !== item.review || item.reviewBusy) return;
        const accept = [...view.dom.querySelectorAll("[data-review-accept]")]
            .find(button => button.dataset.reviewAccept === id);
        (accept ?? $("review-jump")).focus();
    }));
}

async function reviewOperation(item, operation, action) {
    if (choosing || mutating || active !== item || !canReview(item)) return;
    const path = item.path;
    const base = item.base.revision;
    item.saving = item.reviewBusy = true;
    updateReviewEditor(item);
    renderTabs();
    renderDetails();
    try {
        return await action({path, base});
    } catch (error) {
        await loadReviewHistory(item).catch(() => {});
        status(`${operation}: ${error}`);
    } finally {
        item.saving = item.reviewBusy = false;
        updateReviewEditor(item);
        renderTabs();
        renderDetails();
    }
}

async function installReviewVersion(item, base, remaining = null) {
    setBase(item, base);
    if (!remaining) clearPdfReviewSource(item);
    item.review = remaining;
    item.conflict = null;
    item.reviewHistory = null;
    if (!remaining) await loadPendingAI(item).catch(report);
    if (active === item) display(item, false);
    loadPdfInspection(item).catch(() => {});
}

async function confirmCheckpoint(action, id, message) {
    closeCheckpointPopover();
    $("checkpoint-open").focus();
    const dialog = $("review-confirm");
    $("review-confirm-title").textContent = `${action} checkpoint #${id}?`;
    $("review-confirm-message").textContent = message;
    $("review-confirm-action").textContent = `${action} checkpoint`;
    dialog.returnValue = "cancel";
    const closed = new Promise(resolve => dialog.addEventListener("close", resolve, {once: true}));
    dialog.showModal();
    await closed;
    return dialog.returnValue === "confirm";
}

async function decideReview(item, accept, hunk) {
    const proposal = item.review;
    if (!proposal || item.saving || active !== item) return;
    if (item.pendingAI) return decidePendingAI(item, accept, [hunk.id]);
    if (item.kind === "sheet" && item.editorState) {
        hunk = reviewHunks(item.editorState, item.text, proposal).find(entry => entry.id === hunk.id) ?? hunk;
    }
    const index = proposal.hunks.findIndex(({id}) => id === hunk.id);
    if (index === -1) return;
    const fixtureChat = item.fixtureReview?.operation === proposal.operation_id ? item.fixtureReview.chat : undefined;
    if (!accept) {
        const reject = () => {
            const hunks = proposal.hunks.filter(({id}) => id !== hunk.id);
            item.review = hunks.length ? {...proposal, hunks} : null;
            if (!item.review) clearPdfReviewSource(item);
            updateReviewEditor(item);
            renderTabs();
            renderDetails();
            status("Change rejected.");
        };
        if (fixtureChat === undefined) {
            if (item.reviewChat == null) {
                status("This proposal is not tied to a chat.");
                return;
            }
            try {
                await invoke("note_review_decision", {
                    chatId: item.reviewChat,
                    id: proposal.operation_id,
                    revision: proposal.base_revision,
                    stateName: "rejected",
                    hunkIds: [hunk.id],
                });
            } catch (error) {
                report(error);
                return;
            }
            reject();
        } else await reviewOperation(item, "Could not reject change", async ({path}) => {
            await invoke("reject_fixture_review", {path, proposal, fixtureChat});
            reject();
        });
    } else {
        const roots = branches.get("") ?? [];
        const aliases = matchingFileViews(item.path, fileViews(), roots);
        if (aliases.some(view => view.path !== item.path && view.blocked)) {
            status("Save or close the other view of this file before accepting the change.");
            return;
        }
        await reviewOperation(item, "Could not accept change", async ({path}) => {
            const text = item.text.slice(0, hunk.start) + hunk.edit.replacement + item.text.slice(hunk.end);
            const result = await invoke("accept_review_hunk", {
                path, proposal, hunkId: hunk.id, fixtureChat, chatId: item.reviewChat,
                dependencies: item.kind === "sheet" ? item.sheetReview?.dependencies ?? [] : null,
            });
            if (result.status === "conflict") {
                await installReviewVersion(item, result.disk);
                status("The file changed on disk. The proposal was dismissed.");
            } else {
                await installReviewVersion(item, {revision: result.revision, text}, result.remaining);
                status(`Change accepted. Checkpoint #${result.checkpoint_id} saved.`);
            }
            await loadReviewHistory(item).catch(report);
        });
    }
    focusReviewHunk(item, index);
}

async function decidePendingAI(item, accept, ids, stay = false) {
    if (!item.pendingAI || (accept && item.pendingAI.stale) || item.saving) return;
    const aliases = matchingFileViews(item.path, fileViews(), branches.get("") ?? []);
    if (aliases.some(view => view.path !== item.path && view.blocked)) {
        return status("Save or close the other view of this file before resolving the change.");
    }
    const state = editor.state;
    let position = state.selection.main.head;
    if (stay && accept && item.kind === "markdown") {
        const applied = pendingRanges(item, state).filter(range => ids.includes(range.id));
        position = state.changes(applied.map(({from, to, edit}) => ({from, to, insert: edit.replacement}))).mapPos(position);
    }
    const index = Math.max(0, item.review.hunks.findIndex(hunk => hunk.id === ids[0]));
    const resolved = await reviewOperation(item, "Could not resolve the AI change", async ({path, base}) => {
        const result = await invoke("decide_ai_edit", {path, base, selected: ids, accept,
            dependencies: item.kind === "sheet" ? item.sheetReview?.dependencies ?? null : null});
        if (documents.get(path) !== item) return;
        setBase(item, result.disk);
        item.reviewHistory = null;
        await loadPendingAI(item);
        if (active === item) display(item, false);
        if (result.conflict) status("The file changed on disk. Review the current revision.");
        else status(result.checkpoint_id ? `Change accepted. Checkpoint #${result.checkpoint_id} saved.` : "Change rejected.");
        await loadReviewHistory(item).catch(report);
        return !result.conflict;
    });
    if (active !== item || !resolved) return false;
    if (stay && item.kind === "markdown" && editor) {
        editor.dispatch({selection: {anchor: Math.min(position, editor.state.doc.length)}, scrollIntoView: true});
        editor.focus();
    } else focusReviewHunk(item, index < (item.review?.hunks.length ?? 0) ? index : 0);
    return true;
}

$("review-jump").onclick = () => focusReviewHunk(active);
$("review-close").onclick = () => {
    const item = active;
    if (item?.pendingAI) return decidePendingAI(item, false, item.review.hunks.map(hunk => hunk.id), true).catch(report);
    const proposal = item?.review;
    if ((proposal?.source_reference || proposal?.operation_id?.startsWith("ws-")) && item.reviewChat != null) {
        invoke("note_review_decision", {
            chatId: item.reviewChat,
            id: proposal.operation_id,
            revision: proposal.base_revision,
            stateName: "rejected",
            hunkIds: proposal.hunks.map(({id}) => id),
        }).catch(() => {});
    }
    clearPdfReviewSource(active);
    active.review = null;
    updateReviewEditor(active);
    renderTabs();
    renderDetails();
    focusEditorView();
    status("Proposal dismissed.");
};
$("review-checkpoints").onchange = renderReview;
$("review-restore").onclick = async () => {
    const item = active;
    const base = item.base;
    const id = Number($("review-checkpoints").value);
    if (!await confirmCheckpoint("Restore", id, "Restoring removes this checkpoint and any newer checkpoints.")) return;
    if (item.base !== base) return status("Restore stopped because the disk version changed.");
    await reviewOperation(item, "Could not restore checkpoint", async args => {
        const [result, text] = await invoke("restore_review_checkpoint", {...args, id});
        if (result.status === "conflict") {
            await installReviewVersion(item, result.disk);
            status("Restore stopped because the disk version changed.");
        } else {
            await installReviewVersion(item, {revision: result.revision, text});
            status(`Checkpoint #${id} restored.`);
        }
        await loadReviewHistory(item).catch(report);
    });
    if (active === item) focusEditorView();
};
$("review-delete").onclick = async () => {
    const item = active;
    const id = Number($("review-checkpoints").value);
    if (!await confirmCheckpoint("Delete", id, "This permanently removes the saved checkpoint.")) return;
    await reviewOperation(item, "Could not delete checkpoint", async ({path}) => {
        await invoke("delete_review_checkpoint", {path, id});
        await loadReviewHistory(item).catch(report);
        status(`Checkpoint #${id} deleted.`);
    });
    if (active === item) focusEditorView();
};
$("review-compare").onclick = async () => {
    const item = active;
    const id = item.reviewHistory?.interrupted_id;
    const base = item.base;
    try {
        const text = await invoke("review_preimage", {path: item.path, id});
        if (item.base !== base || item.reviewHistory?.interrupted_id !== id) return;
        item.reviewPreimage = text;
        if (active === item) {
            renderReview();
            $("review-preimage").focus();
        }
    } catch (error) { report(error); }
};
$("review-keep-disk").onclick = async () => {
    const item = active;
    const id = item.reviewHistory?.interrupted_id;
    await reviewOperation(item, "Could not resolve interrupted review", async args => {
        await invoke("keep_disk_after_review_conflict", {...args, id});
        item.review = null;
        await loadReviewHistory(item).catch(report);
        status("Kept the disk version and retained the preimage in checkpoint history.");
    });
    if (active === item) focusEditorView();
};

function configureMarkdownMode(item, mode) {
    item.markdownMode = mode;
    editor.dispatch({effects: [
        editorPreview.reconfigure(reviewPreviewFor(item)),
        editorLines.reconfigure(sourceLineNumbers(item)),
        ...(item.pendingAI ? [editorReview.reconfigure(reviewFor(item, editor.state))] : []),
    ]});
    renderDocumentMode();
}

async function setMarkdownMode(item, mode) {
    if (!editor || !canPreview(item) || (item.review && !item.pendingAI) || item.reviewBusy) return;
    try {
        await applyCell(item);
        if (active !== item) return;
        configureMarkdownMode(item, mode);
        refreshFileFind();
        editor.focus();
    } catch (error) { report(error); }
}

async function cycleDocumentMode() {
    const current = activeDocumentMode();
    if (!current || $("document-mode").disabled) return;
    const options = documentModes[current.kind];
    const index = Math.max(0, options.findIndex(([value]) => value === current.value));
    const next = options[(index + 1) % options.length][0];
    if (current.kind === "sheet") {
        const item = active;
        await applyCell(item);
        if (active !== item) return;
        item.sheetMode = next;
        syncSheet(item,true);
        return;
    }
    if (current.kind === "svg") {
        active.svgMode = next;
        display(active, false);
        return;
    }
    await setMarkdownMode(active, next);
}

$("document-mode").onclick = () => cycleDocumentMode().catch(report);

function focusEditorView() {
    if (grid) grid.focus();
    else if ($("editor").classList.contains("sheet-preview-pending")) $("editor-pane").focus();
    else if (editor) editor.focus();
    else $("editor-pane").focus();
}

const findBar = $("file-find");
const findQuery = $("file-find-query");
const findPrevious = $("file-find-previous");
const findNext = $("file-find-next");
let fileMatches = [], fileMatchIndex = -1, fileMatchView = null;

const canFindInFile = () => Boolean(editor && (active?.kind === "markdown" || active?.kind === "sheet"));

function showFileMatch(scroll) {
    const match = fileMatches[fileMatchIndex];
    if (grid) grid.highlightFind(fileMatches, match, scroll);
    else if (!$("editor").classList.contains("sheet-preview-pending")) {
        revealTextMatches(editor, fileMatches, fileMatchIndex, scroll);
    }
    findPrevious.disabled = findNext.disabled = !match;
    $("file-find-status").textContent = match ? `${fileMatchIndex + 1} of ${fileMatches.length}${grid ? ` · ${match.address}` : ""}`
        : !findQuery.value ? "" : $("editor").classList.contains("sheet-preview-pending") ? "Loading…" : "No matches";
}

function refreshFileFind(scroll = false) {
    if (findBar.hidden || !canFindInFile()) return;
    const previous = fileMatches[fileMatchIndex];
    const sameView = fileMatchView === (grid ?? editor);
    fileMatchView = grid ?? editor;
    if (grid) fileMatches = grid.find(findQuery.value);
    else if ($("editor").classList.contains("sheet-preview-pending")) fileMatches = [];
    else {
        const hidden = usePreview(active) ? active.markdownReview.hiddenSpans(editor.state) : [];
        fileMatches = textMatches(editor.state.doc.toString(), findQuery.value, hidden);
    }
    if (scroll || !sameView || fileMatchIndex < 0) {
        const position = grid ? grid.address() : editor.state.selection.main.from;
        const index = fileMatches.findIndex(match => grid ? match.address === position : match.from >= position);
        fileMatchIndex = fileMatches.length ? Math.max(0, index) : -1;
    } else {
        const index = fileMatches.findIndex(match => grid ? match.address === previous?.address : match.from === previous?.from);
        fileMatchIndex = index >= 0 ? index : Math.min(fileMatchIndex, fileMatches.length - 1);
    }
    showFileMatch(scroll);
}

function moveFileMatch(step) {
    if (!fileMatches.length) return;
    fileMatchIndex = (fileMatchIndex + step + fileMatches.length) % fileMatches.length;
    showFileMatch(true);
}

async function openFileFind() {
    if (!canFindInFile() || document.querySelector("dialog[open]")) return;
    menus.close();
    const item = active;
    if (grid && item.cellDraft) await applyCell(item);
    if (active !== item || !canFindInFile()) return;
    if (findBar.hidden) {
        const {from, to} = editor.state.selection.main;
        const selected = editor.state.doc.sliceString(from, to);
        if (!grid && selected && !selected.includes("\n")) findQuery.value = selected;
        findBar.hidden = false;
        refreshFileFind(true);
    }
    findQuery.focus();
    findQuery.select();
}

function closeFileFind(focus = true) {
    if (findBar.hidden) return;
    findBar.hidden = true;
    fileMatches = [];
    fileMatchIndex = -1;
    fileMatchView = null;
    grid?.highlightFind([], null, false);
    editor?.dispatch({effects: showFindMatches.of(null)});
    if (focus) focusEditorView();
}

findQuery.oninput = () => refreshFileFind(true);
findBar.onsubmit = event => { event.preventDefault(); moveFileMatch(1); };
findPrevious.onclick = () => moveFileMatch(-1);
findNext.onclick = () => moveFileMatch(1);
$("file-find-close").onclick = () => closeFileFind();
findQuery.onkeydown = event => {
    if (event.key === "Enter" && event.shiftKey && !event.isComposing) {
        event.preventDefault();
        moveFileMatch(-1);
    }
};

document.addEventListener("keydown", event => {
    if (event.isComposing || event.altKey || event.metaKey || document.querySelector("dialog[open]")) return;
    if (event.ctrlKey && !event.shiftKey && event.key.toLowerCase() === "f" && canFindInFile()) {
        event.preventDefault();
        openFileFind().catch(report);
    } else if (event.key === "Escape" && !findBar.hidden &&
        (findBar.contains(event.target) || $("editor").contains(event.target))) {
        event.preventDefault();
        event.stopPropagation();
        closeFileFind(findBar.contains(event.target));
    }
}, true);

let editorImageUrl = null;
let editorImageRequest = 0;

function releaseEditorImage() {
    editorImageRequest++;
    if (editorImageUrl) URL.revokeObjectURL(editorImageUrl);
    editorImageUrl = null;
}

function displayImage(item) {
    const request = editorImageRequest;
    const viewer = document.createElement("div");
    viewer.className = "standalone-image";
    const feedback = document.createElement("p");
    feedback.setAttribute("role", "status");
    feedback.textContent = "Loading image…";
    viewer.append(feedback);
    $("editor").append(viewer);
    const current = () => editorImageRequest === request && active === item;
    const failed = message => {
        if (!current()) return;
        releaseEditorImage();
        feedback.textContent = message;
        viewer.replaceChildren(feedback);
    };
    invoke("read_standalone_image", {path: item.path}).then(({mime, bytes}) => {
        if (!current()) return;
        const image = document.createElement("img");
        image.alt = filename(item.path);
        image.draggable = false;
        image.onerror = () => failed("This image could not be displayed.");
        editorImageUrl = URL.createObjectURL(new Blob([Uint8Array.from(bytes)], {type: mime}));
        image.src = editorImageUrl;
        viewer.replaceChildren(image);
    }).catch(error => failed(String(error)));
}

// Source is the single undoable draft. A grid is a disposable view of that revision.
function syncSheet(item, focus = false) {
    if (item.kind !== "sheet" || item !== active || !editor) return;
    const host = $("editor");
    const source = item.text;
    const ticket = item.sheetTicket = {};
    const view = editor;
    const focusOrigin = document.activeElement;
    const current = () => item.sheetTicket === ticket && editor === view && item.text === source;
    const live = !item.readOnly && item.sheetMode !== "source";
    if (live && !grid) host.classList.add("sheet-preview-pending");
    function showSource() {
        host.classList.remove("sheet-preview-pending");
        grid?.destroy();
        grid = null;
        view.requestMeasure();
        if (focus) view.focus();
        queueMicrotask(() => { if (editor === view) refreshFileFind(); });
    }
    if (!live) showSource();
    renderDocumentMode();
    renderSheetReview(item);
    if (item.readOnly) return;
    function paint(data) {
        if (!current()) return;
        item.sheetDependencies = data.dependencies ?? [];
        item.sheetWatch = JSON.stringify(item.sheetDependencies);
        if (item.sheetProblem) {
            item.sheetProblem = null;
            resetConversation.refreshDocument();
        }
        renderDetails();
        renderSheetReview(item);
        if (!live) return;
        grid ??= sheetGrid(host,item,{
            commit:()=>applyCell(item), cancel:()=>finishCell(item,item.cellDraft),
            changed:()=>{renderTabs(); renderDetails();}, save: saveRequested, report,
            history:redoing=>(redoing ? redo : undo)(view),
            operate:(operation, copyOnly=false, guard)=>applySheetOperation(item, operation, copyOnly, guard),
            clipboardWrite: payload => invoke("sheet_clipboard_write", payload),
            clipboardRead: () => invoke("sheet_clipboard_read"),
            formulaScan: formula => invoke("sheet_formula", {formula}),
        });
        grid.update(data, {
            readOnly: Boolean(item.review || item.reviewBusy),
            review: item.review ? item.sheetReview : null,
        });
        host.classList.remove("sheet-preview-pending");
        queueMicrotask(() => { if (editor === view) refreshFileFind(); });
        const focused = document.activeElement;
        if (focused === $("editor-pane") || (focus && focused === focusOrigin)) {
            grid.focus();
        }
        const scroll = host.querySelector(".sheet-scroll");
        if (item.sheetScroll && scroll && item.restoreSheetScroll) {
            item.restoreSheetScroll = false;
            scroll.scrollTo(item.sheetScroll.left, item.sheetScroll.top);
        }
    }
    if (item.nextSheetView?.source === source) {
        const data = item.nextSheetView;
        item.nextSheetView = null;
        paint(data);
        return;
    }
    clearTimeout(item.sheetTimer);
    grid?.pending(true);
    const validate = () => invoke("sheet_view",{source,edit:null,operation:null,path:item.path}).then(paint).catch(error=>{
        if (!current()) return;
        item.sheetProblem = String(error);
        resetConversation.refreshDocument();
        item.sheetMode = "source";
        showSource();
        renderDocumentMode();
        renderDetails();
    });
    if (live) validate();
    else item.sheetTimer = setTimeout(validate,250);
}

function display(item, focusEditor = true) {
    citationReturn = null;
    if (active?.cellDraft && documents.get(active.path) === active) applyCell(active).catch(report);
    markdownUI.reset();
    destroyEditor();
    $("editor").replaceChildren();
    $("editor").classList.toggle("sheet-preview-pending",
        item.kind === "sheet" && !item.readOnly && item.sheetMode !== "source");
    releaseEditorImage();
    active = item;
    const closedScroll = closedDocumentScroll.get(item.path);
    if (closedScroll) {
        item.editorScroll ??= closedScroll;
        item.sheetScroll ??= closedScroll.sheet;
        closedDocumentScroll.delete(item.path);
    }
    if (isPng(item.path) || (isSvg(item.path) && item.svgMode !== "source")) {
        editor = null;
        displayImage(item);
    } else if (item.text === null) {
        const message = document.createElement("p");
        message.textContent = item.base.reason;
        $("editor").append(message);
        editor = null;
    } else {
        const bom = item.text.startsWith("\uFEFF") ? "\uFEFF" : "";
        const text = item.text.slice(bom.length);
        const separator = /\r\n/.test(text) && !/\r(?!\n)|(?<!\r)\n/.test(text) ? "\r\n" : "\n";
        const cached = item.editorState;
        if (item.kind === "markdown") item.markdownReview ??= markdownReviewFor(item);
        editor = new EditorView({
            parent: $("editor"),
            state: cached ?? EditorState.create({
                doc: text,
                selection: {anchor: usePreview(item) ? markdownStart(text, separator) : 0},
                extensions: [
                    editorReview.of([]),
                    EditorState.lineSeparator.of(separator), EditorState.readOnly.of(item.readOnly),
                    EditorView.editable.of(!item.readOnly), EditorView.lineWrapping, editorChrome,
                    editorLabel.of(labelFor(item)),
                    editorPreview.of(reviewPreviewFor(item)),
                    editorLines.of(sourceLineNumbers(item)),
                    history(), normalizeCrlf, keymap.of(historyKeymap), fileFindExtensions,
                    ...(item.kind === "markdown" ? [imagePasteExtension((file, view) => pasteMarkdownImage(item, view, file).catch(report))] : []),
                    ...(item.kind === "markdown" ? [markdownSlashCommands(() => !item.readOnly && !item.review && !item.reviewBusy, markdownUI.slash)] : []),
                    ...(item.markdownReview?.extensions ?? []),
                    saveShortcut(all => { saveRequested(all).catch(report); }),
                    ...(item.kind === "markdown" ? [Prec.high(keymap.of([
                        {key: "Ctrl-b", run: () => markdownUI.format("bold")},
                        {key: "Ctrl-i", run: () => markdownUI.format("italic")},
                        {key: "Ctrl-u", run: () => markdownUI.format("underline")},
                    ]))] : []),
                    keymap.of([
                        {key: "Alt-F10", run: markdownUI.focus},
                        {key: "Escape", run: markdownUI.escape},
                        {key: "Backspace", run: view => Boolean(item.markdownReview?.trackingEnabled(view.state) && !view.composing && deleteCharBackward(view))},
                        {key: "Enter", run: enterMarkdown},
                        {key: "Tab", run: view => !view.composing && (markdownUI.focus() || insertDocumentSpaces(view))},
                        {key: "Shift-Tab", run: removeDocumentSpaces},
                        {key: "Ctrl-l", run: addSelectionToChat},
                        {key: "Ctrl-k", run: sourceLineCommand(deleteLine), preventDefault: true},
                        {key: "Ctrl-Alt-ArrowUp", run: sourceLineCommand(moveLineUp)},
                        {key: "Ctrl-Alt-ArrowDown", run: sourceLineCommand(moveLineDown)},
                    ]),
                    EditorState.changeFilter.of(() => {
                        if (item.review || item.reviewBusy) return false;
                        if (!editedCell(item)) return true;
                        status("Apply or cancel the open cell edit first.");
                        return false;
                    }),
                    EditorView.updateListener.of(update => {
                        item.editorState = update.state;
                        if (update.selectionSet || update.docChanged) updateChangeToolbar();
                        if (update.selectionSet || update.docChanged) markdownUI.selectionChanged();
                        if (update.selectionSet || update.docChanged || update.focusChanged || update.geometryChanged ||
                            update.transactions.some(transaction => transaction.reconfigured)) {
                            requestAnimationFrame(() => { if (editor === update.view) markdownUI.position(); });
                        }
                        if (!update.docChanged) return;
                        const wasDirty = dirty(item);
                        item.text = bom + update.state.sliceDoc();
                        if (!findBar.hidden) queueMicrotask(() => { if (editor === update.view) refreshFileFind(); });
                        syncSheet(item);
                        if (dirty(item)) dismissCreationUndoFor(item.path);
                        if (wasDirty !== dirty(item)) renderTabs();
                        else if (item.markdownReview &&
                            item.markdownReview.trackingEnabled(update.startState) !== item.markdownReview.trackingEnabled(update.state)) {
                            renderDocumentMode();
                        }
                        renderDetails();
                    }),
                ],
            }),
        });
        const saved = item.editorScroll;
        editor.dispatch({effects: [
            ...(saved?.doc === editor.state.doc ? [saved.effect] : []),
            editorLabel.reconfigure(labelFor(item)),
            editorReview.reconfigure(reviewFor(item, editor.state)),
            editorLines.reconfigure(sourceLineNumbers(item)),
        ]});
        item.editorState = editor.state;
        item.restoreSheetScroll = true;
        syncSheet(item,focusEditor);
    }
    renderTabs();
    renderDetails();
    updateTreeSelection();
    markdownUI.position();
    rememberOpenDocuments();
    if (focusEditor) focusEditorView();
    if (editor && item.editorScroll && item.editorScroll.doc !== editor.state.doc) {
        editor.scrollDOM.scrollTo(item.editorScroll.left, item.editorScroll.top);
    }
}

let restoringDocuments = false;

function rememberOpenDocuments() {
    if (!workspace || restoringDocuments) return;
    const paths = [...documents.keys()];
    const activePath = paths.includes(active?.path) ? active.path : null;
    invoke("remember_open_documents", {paths, active: activePath}).catch(report);
}

async function restoreOpenDocuments(paths, activePath) {
    if (!Array.isArray(paths) || !paths.length) return;
    const epoch = viewEpoch;
    // Restore in saved order. Opening the active document last would move its tab.
    const ordered = paths.filter(Boolean);
    restoringDocuments = true;
    try {
        for (const path of ordered) {
            if (epoch !== viewEpoch) return;
            try {
                await open(path, isMarkdown(path) ? "markdown" : "reference", false);
            } catch { /* A removed file is left out of the restored set. */ }
        }
        if (epoch === viewEpoch && active) {
            const restored = documents.get(activePath);
            if (restored && restored !== active) display(restored);
            else focusEditorView();
        }
    } finally {
        if (epoch === viewEpoch) {
            restoringDocuments = false;
            rememberOpenDocuments();
        } else restoringDocuments = false;
    }
}

async function open(path, kind, focusEditor = true) {
    if (isSheet(path)) kind = "sheet";
    if (isDocx(path)) {
        showImport({source: path, parent: path.slice(0, Math.max(0, path.lastIndexOf("/")))});
        return;
    }
    let item = documents.get(path);
    if (!item) {
        const epoch = viewEpoch;
        const base = await invoke("read_document", {path});
        if ((choosing && !restoringDocuments) || mutating || epoch !== viewEpoch) return;
        item = {path, kind};
        setBase(item, base);
        await loadPendingAI(item).catch(report);
        if (kind === "markdown" || kind === "sheet") {
            try { item.recovered = await invoke("recovery_draft", {path}); }
            catch (error) { report(error); }
        }
        if ((choosing && !restoringDocuments) || mutating || epoch !== viewEpoch) return;
        documents.set(path, item);
        loadReviewHistory(item).catch(report);
        loadPdfInspection(item).catch(() => {});
    }
    display(item, focusEditor);
    return item;
}

function updateTreeSelection() {
    for (const row of $("files").querySelectorAll("[data-path]")) {
        const selected = row.dataset.path === active?.path;
        row.classList.toggle("selected", selected);
        if (selected) row.firstElementChild.setAttribute("aria-current", "true");
        else row.firstElementChild.removeAttribute("aria-current");
    }
}

const actionsForEntry = [["rename", "Rename"], ["move", "Move"], ["duplicate", "Duplicate"], ["trash", "Move to Trash"]];

function treeRows() {
    return [...$("files").querySelectorAll(".tree-row")];
}

const filesScroll = $("files-scroll");
const updateFilesOverflow = () => {
    const overlayScrollbar = filesScroll.scrollHeight > filesScroll.clientHeight &&
        filesScroll.offsetWidth === filesScroll.clientWidth;
    filesScroll.classList.toggle("has-overlay-scrollbar", overlayScrollbar);
};
const filesObserver = new ResizeObserver(updateFilesOverflow);
filesObserver.observe(filesScroll);
filesObserver.observe($("files"));

function setTreeFocus(path, focus = false) {
    const rows = treeRows();
    const primary = row => row.firstElementChild.disabled ? row.querySelector(".tree-more") : row.firstElementChild;
    const target = rows.find(row => row.dataset.path === path && primary(row)) ??
        rows.find(row => primary(row));
    treeFocusPath = target?.dataset.path ?? null;
    for (const row of rows) {
        for (const button of row.children) button.tabIndex = row === target ? 0 : -1;
    }
    if (focus && target) primary(target).focus();
    return Boolean(target);
}

$("files").addEventListener("focusin", event => {
    const row = event.target.closest(".tree-row");
    if (row && row.dataset.path !== treeFocusPath) setTreeFocus(row.dataset.path);
});

$("files").addEventListener("keydown", event => {
    if (choosing || mutating || event.altKey || event.ctrlKey || event.metaKey || event.isComposing) return;
    const row = event.target.closest(".tree-row");
    if (!row) return;
    const dom = treeRows();
    const rows = dom.map(element => ({
        path: element.dataset.path,
        disabled: element.firstElementChild.disabled && !element.querySelector(".tree-more"),
        root: element.dataset.root === "true",
        expanded: element.firstElementChild.hasAttribute("aria-expanded") ?
            element.firstElementChild.getAttribute("aria-expanded") === "true" : undefined,
    }));
    const command = treeCommand(rows, dom.indexOf(row), event.key, event.shiftKey, event.target !== row.firstElementChild);
    if (!command) return;
    event.preventDefault();
    switch (command.kind) {
        case "focus": setTreeFocus(command.path, true); break;
        case "activate": if (!event.repeat) row.firstElementChild.click(); break;
        case "menu": if (!event.repeat) row.querySelector(".tree-more")?.click(); break;
        case "rename": case "trash": case "delete":
            if (!event.repeat) {
                const path = row.dataset.path;
                const parent = path.slice(0, Math.max(0, path.lastIndexOf("/")));
                showEntryDialog({kind: command.kind, path, parent});
            }
            break;
    }
});

function folderCreateButton(kind, parent) {
    const control = button("", () => showEntryDialog({kind, parent}));
    control.className = "icon-button tree-create";
    control.title = entryTitles[kind];
    control.setAttribute("aria-label", `${entryTitles[kind]} in ${shownPath(parent)}`);
    control.append(icon(kind === "folder" ? "folder-plus" : "file-plus"));
    return control;
}

function renderWorkspaceName() {
    $("folder").textContent = workspace || "No folder open";
    $("folder").title = workspace;
}

function renderTree() {
    const focused = document.activeElement?.closest("[data-path]")?.dataset.path;
    const scroll = $("files-scroll").scrollTop;
    menus.close();
    function children(path) {
        return (branches.get(path) ?? []).map(entry => {
            const child = pathInFolder(path, entry.name);
            const item = document.createElement("li");
            const row = document.createElement("div");
            row.className = "tree-row";
            row.dataset.path = child;
            const isRoot = path === "";
            row.dataset.root = String(isRoot);
            const isFolder = entry.kind === "folder" || entry.kind === "root";
            const enabled = entry.kind !== "unsupported" && entry.kind !== "unavailable";
            const openRow = button("", async () => {
                if (choosing || mutating) return;
                if (!isFolder) {
                    folder = path;
                    if (entry.kind === "docx") {
                        showImport({source: child, parent: path});
                        return;
                    }
                    await open(child, entry.kind);
                    return;
                }
                folder = child;
                if (expanded.delete(child)) return renderTree();
                expanded.add(child);
                const epoch = viewEpoch;
                try {
                    const entries = await invoke("list_directory", {path: child});
                    if (epoch !== viewEpoch || !expanded.has(child)) return;
                    branches.set(child, entries);
                    renderTree();
                } catch (error) {
                    if (epoch === viewEpoch) expanded.delete(child);
                    throw error;
                }
            });
            openRow.title = entry.kind === "unavailable" ? `Unavailable: ${entry.hint}` : entry.hint ?? shownPath(child);
            openRow.className = `tree-name ${isFolder ? "folder" : entry.kind}`;
            openRow.setAttribute("aria-label", gitRowLabel(entry.label ?? entry.name, entry));
            const symbol = document.createElement("span");
            symbol.className = isFolder ? "tree-disclosure" : "tree-type";
            symbol.append(icon(isFolder ? (expanded.has(child) ? "caret-down" : "caret-right") :
                fileIconName(child, entry.kind)));
            const label = document.createElement("span");
            label.className = "tree-label";
            label.textContent = entry.label ?? entry.name;
            openRow.append(symbol, label);
            if (entry.branch) {
                const branch = document.createElement("span");
                branch.className = "git-branch";
                branch.textContent = entry.branch;
                openRow.append(branch);
            }
            if (entry.git && entry.git !== "unavailable") {
                const mark = document.createElement("span");
                mark.className = `git-mark ${entry.git}`;
                mark.textContent = entry.git === "added" ? "A" : entry.git === "untracked" ? "?" : "M";
                openRow.append(mark);
            }
            if (isFolder) openRow.setAttribute("aria-expanded", String(expanded.has(child)));
            openRow.disabled = !enabled;
            row.append(openRow);
            if (isFolder) row.append(folderCreateButton("file", child), folderCreateButton("folder", child));
            if (enabled || isRoot) {
                const actions = isRoot ? [] : withGitDetailsAction(actionsForEntry.map(([kind, label]) => ({
                    label, run: () => showEntryDialog({kind, path: child, parent: path}),
                })), entry.kind);
                if (isFolder || isRoot) {
                    actions.unshift({label:"New spreadsheet…", disabled:!enabled, run:()=>showEntryDialog({kind:"sheet",parent:child})});
                    for (const action of [...folderImportActions(enabled)].reverse()) {
                        actions.unshift({
                            label: action.label,
                            disabled: action.disabled,
                            run: () => showImport({parent: child, format: action.format}),
                        });
                    }
                } else {
                    const action = fileImportAction(entry.kind, child);
                    if (action) {
                        actions.unshift({
                            label: action.label,
                            run: () => showImport({source: child, parent: path, format: action.format}),
                        });
                    }
                    if (exportAvailable && isMarkdown(child)) {
                        actions.unshift({label: "Export…", run: () => exportEntry(child)});
                    }
                }
                if (isRoot) {
                    actions.push({label: "Remove from Workspace", run: () => removeWorkspaceRoot(child)});
                }
                if (actions.at(-1)?.git) actions.at(-1).run = () => showGitDetails(child, more);
                if (entry.kind !== "unavailable") actions.push({
                    label: "Open containing folder", run: () => invoke("open_containing_folder", {path: child}),
                });
                const more = button("", () => menus.open(more, actions));
                row.oncontextmenu = event => {
                    event.preventDefault();
                    menus.open(more, actions);
                };
                more.append(icon("dots-three"));
                more.className = "tree-more";
                more.setAttribute("aria-label", `Actions for ${shownPath(child)}`);
                more.setAttribute("aria-haspopup", "menu");
                more.setAttribute("aria-expanded", "false");
                more.setAttribute("aria-controls", "floating-menu");
                row.append(more);
            }
            item.append(row);
            if (isFolder && expanded.has(child)) {
                const nested = document.createElement("ul");
                nested.append(...children(child));
                item.append(nested);
            }
            return item;
        });
    }
    renderWorkspaceName();
    const note = $("git-note");
    const gitUnavailable = (branches.get("") ?? []).some(entry => entry.git === "unavailable");
    note.hidden = !gitUnavailable;
    note.textContent = gitUnavailable ? "Git is unavailable" : "";
    $("files").replaceChildren(...children(""));
    updateFilesOverflow();
    updateTreeSelection();
    setTreeFocus(focused ?? treeFocusPath);
    $("files-scroll").scrollTop = scroll;
    if (focused && !document.querySelector("dialog[open]")) {
        setTreeFocus(focused, true);
        $("files-scroll").scrollTop = scroll;
    }
}

async function reloadTree() {
    const epoch = viewEpoch;
    const root = await invoke("list_directory", {path: ""});
    if (epoch !== viewEpoch) return;
    const available = root.filter(entry => entry.kind === "root");
    const previouslyAvailable = new Set((branches.get("") ?? [])
        .filter(entry => entry.kind === "root").map(entry => entry.name));
    for (const entry of available) {
        if (!previouslyAvailable.has(entry.name)) expanded.add(entry.name);
    }
    const descendants = await Promise.all([...expanded].map(async path => {
        try { return [path, await invoke("list_directory", {path})]; }
        catch { return [path, null]; }
    }));
    if (epoch !== viewEpoch) return;
    branches.clear();
    branches.set("", root);
    if (!available.some(entry => entry.name === folder.split("/")[0])) {
        folder = available[0]?.name ?? "";
    }
    for (const [path, entries] of descendants) {
        if (entries && expanded.has(path)) branches.set(path, entries);
        if (!entries) expanded.delete(path);
    }
    renderTree();
    renderDocumentPath();
}

async function save(base = active?.base, item = active) {
    if (choosing || mutating || !item || item.readOnly || item.saving) return;
    await applyCell(item);
    if (choosing || mutating || documents.get(item.path) !== item || item.saving || !dirty(item)) return;
    const text = item.text;
    const upgrading = item.kind === "sheet" && sheetVersion(item.base.text ?? "") === 1 && sheetVersion(text) === 2;
    if (upgrading) {
        if (!confirm(`Saving publishes an Offish Sheet v2 upgrade.\n\n${(item.base.text ?? "").split("\n")[0]} → version: 2\n\nA recovery checkpoint will be kept. Continue?`)) return;
    }
    item.saving = true;
    renderDetails();
    try {
        const result = upgrading ?
            await invoke("publish_sheet_upgrade", {path: item.path, base: base.revision, text}) :
            usePreview(item) && base === item.base ?
            await invoke("save_source_edits", {path: item.path, base: base.revision, batch: sourceEditBatch(base.text, text)}) :
            await invoke("save_document", {path: item.path, base: base.revision, text});
        if (result.status === "conflict") {
            item.conflict = result.disk;
            status("Save stopped because the disk version changed.");
        } else {
            item.base = {text, revision: result.revision};
            item.conflict = null;
            item.problem = null;
            item.recovered = null;
            status("Saved");
            await loadReviewHistory(item).catch(report);
            loadPdfInspection(item).catch(() => {});
            await reloadTree().catch(report);
        }
    } catch (error) {
        try { item.recovered = await invoke("recovery_draft", {path: item.path}); } catch { /* Keep the save error. */ }
        throw error;
    } finally {
        item.saving = false;
        renderTabs();
        renderDetails();
    }
}

let saveAllOnShortcut = localStorage.getItem("offish.saveAllOnShortcut") === "true";
async function saveRequested(all = false) {
    if (!all && !saveAllOnShortcut) return save();
    const failures = [];
    for (const item of documents.values()) {
        try {
            await save(item.base, item);
            if (item.conflict) failures.push(item.path);
        } catch (error) {
            failures.push(item.path);
            report(error);
        }
    }
    if (failures.length) status("Could not save " + failures.join(", "));
}

async function refresh() {
    if (choosing || mutating) return;
    const epoch = viewEpoch;
    for (const item of documents.values()) {
        if (item.saving || item.cellDraft) continue;
        const base = item.base;
        const path = item.path;
        try {
            const disk = await invoke("read_document", {path});
            if (epoch !== viewEpoch || mutating) return;
            if (item.saving || item.cellDraft || item.base !== base || item.path !== path) continue;
            if (!item.readOnly) item.problem = null;
            if (disk.revision === base.revision) {
                item.conflict = null;
                if (item.kind === "sheet" && item === active && !item.reviewBusy) {
                    const source = item.text;
                    const current = source.includes("!") ? await invoke("sheet_stamps", {path, source}) : [];
                    if (epoch !== viewEpoch || mutating) return;
                    if (item.saving || item.cellDraft || item.base !== base || item.path !== path || item.text !== source) continue;
                    const stamps = JSON.stringify(current ?? []);
                    if (item.sheetWatch !== stamps) {
                        item.sheetDependencies = current ?? [];
                        item.sheetWatch = stamps;
                        syncSheet(item);
                    }
                }
                continue;
            }
            dismissCreationUndoFor(path);
            if (dirty(item)) item.conflict = disk;
            else {
                const reviewing = item.review;
                const focused = editor?.hasFocus || $("editor").contains(document.activeElement);
                const pending = await readPendingAI(path, disk, item.kind).catch(report);
                if (epoch !== viewEpoch || mutating || item.saving || item.cellDraft || item.base !== base ||
                    item.path !== path || documents.get(path) !== item) continue;
                if (dirty(item)) {
                    item.conflict = disk;
                    continue;
                }
                setBase(item, disk);
                installPendingAI(item, pending);
                clearPdfReviewSource(item);
                item.conflict = null;
                item.reviewHistory = null;
                if (item === active) {
                    display(item, focused);
                    if (reviewing) status("The file changed on disk. The proposal was dismissed.");
                }
                await loadReviewHistory(item).catch(report);
                loadPdfInspection(item).catch(() => {});
            }
        } catch (error) {
            if (epoch !== viewEpoch || mutating) return;
            item.problem = String(error);
        }
    }
    renderDetails();
    resetConversation.refreshDocument();
}

const entryTitles = {
    rename: "Rename", move: "Move", duplicate: "Duplicate", trash: "Move to Trash", delete: "Delete permanently",
    folder: "New folder", file: "New file", sheet: "New spreadsheet", workspace: "Rename workspace",
};

function showEntryDialog(action) {
    if (choosing || mutating || !workspace) return;
    entryAction = {parent: folder, ...action};
    const {kind, path} = action;
    const creating = kind === "folder" || kind === "file" || kind === "sheet";
    if (creating && !entryAction.parent) return;
    const move = kind === "move";
    const trash = kind === "trash";
    const deleting = trash || kind === "delete";
    $("entry-heading").textContent = entryTitles[kind];
    $("entry-submit").textContent = creating ? "Create" : kind === "workspace" ? "Rename" : entryTitles[kind];
    $("entry-description").hidden = kind === "rename" || kind === "workspace";
    $("entry-description").textContent = move ? "Enter a folder path relative to this root folder. Leave blank to move to the root." :
        trash ? `Move ${shownPath(path)} to this workspace's Trash?` :
        kind === "delete" ? `Permanently delete ${shownPath(path)} and any contents? This cannot be undone.` :
        kind === "duplicate" ? "Duplicate the saved version in this folder." :
        creating ? `Create in ${shownPath(entryAction.parent)}` : "";
    if (deleting && affectedTabs(path).length) {
        $("entry-description").textContent += " Open tabs for this entry will close, and any unsaved changes in them will be discarded.";
    }
    $("entry-field").hidden = deleting;
    $("entry-label").textContent = move ? "Destination folder" : "Name";
    $("entry-name").required = !(move || deleting);
    $("entry-name").value = kind === "workspace" ? workspace :
        kind === "rename" ? filename(path) : kind === "file" ? "untitled.md" : kind === "sheet" ? "untitled.sheet" : "";
    $("entry-error").hidden = true;
    $("entry-dialog").showModal();
    if (deleting) $("entry-cancel").focus();
    else $("entry-name").select();
}

async function changeEntry(action, name) {
    const {kind, path, parent} = action;
    if (kind === "folder" || kind === "file" || kind === "sheet") {
        const warning = await invoke("create_entry", {parent, name, folder: kind === "folder"});
        folder = parent;
        expanded.add(parent);
        return warning;
    }
    if (kind === "trash" || kind === "delete") {
        const rows = treeRows();
        const index = rows.findIndex(row => row.dataset.path === path);
        const survives = row => !row.firstElementChild.disabled &&
            renamedPath(row.dataset.path, path, "") === row.dataset.path;
        const neighbor = rows.slice(index + 1).find(survives) ?? rows.slice(0, index).reverse().find(survives);
        const closing = affectedTabs(path);
        const previousTabs = closing.length ? new Map(documents) : null;
        const previousActive = active;
        let warning;
        try {
            if (closing.length) detachTabs(closing, false);
            warning = await invoke(kind === "trash" ? "trash_entry" : "delete_entry", {path});
        } catch (error) {
            if (previousTabs) {
                documents.clear();
                for (const [tabPath, item] of previousTabs) documents.set(tabPath, item);
                if (active !== previousActive) display(previousActive, false);
                else {
                    renderTabs();
                    renderDetails();
                    rememberOpenDocuments();
                }
            }
            throw error;
        }
        for (const tabPath of closing) {
            const item = previousTabs.get(tabPath);
            item.cellDraft = null;
            clearPdfReviewSource(item);
            closedDocumentScroll.delete(tabPath);
        }
        dismissCreationUndoFor(path);
        treeFocusPath = neighbor?.dataset.path ?? null;
        for (const open of expanded) {
            if (renamedPath(open, path, "") !== open) expanded.delete(open);
        }
        if (renamedPath(folder, path, "") !== folder) folder = parent;
        return warning;
    }
    if (kind === "duplicate") return invoke("duplicate_entry", {path, name});

    const segments = name.split("/");
    if (kind === "rename" && (!name || segments.length !== 1) ||
        name && segments.some(part => !part || part === "." || part === "..")) {
        throw new Error(kind === "rename" ? "Enter a single file or folder name." :
            "Enter a root-relative folder path without a leading or trailing slash.");
    }
    const root = path.split("/")[0];
    const destinationFolder = name ? pathInFolder(root, name) : root;
    const destination = kind === "move" ? pathInFolder(destinationFolder, filename(path)) : pathInFolder(parent, name);
    if (affectedTabs(path).some(open => open.split("/")[0] !== root)) {
        throw new Error("Close affected tabs opened through another root before moving or renaming this entry.");
    }
    const entries = remapOpenDocuments(documents, path, destination);
    if (kind === "rename" && documents.has(path) && (isMarkdown(path) !== isMarkdown(destination) || isSheet(path) !== isSheet(destination))) {
        throw new Error("Close the file before changing its document type.");
    }
    const warning = kind === "move" ? await invoke("move_entry", {path, folder: destinationFolder}) :
        await invoke("rename_entry", {path, name});
    dismissCreationUndoFor(path);
    documents.clear();
    for (const [newPath, item] of entries) {
        if (item.path !== newPath && item.review && !item.pendingAI) {
            clearPdfReviewSource(item);
            item.review = null;
            updateReviewEditor(item);
        }
        item.path = newPath;
        documents.set(newPath, item);
        loadPdfInspection(item).catch(() => {});
    }
    if (editor) editor.dispatch({effects: [
        editorLabel.reconfigure(labelFor(active)),
        editorPreview.reconfigure(previewFor(active)),
    ]});
    const branchesAfterMove = [...expanded].map(open => renamedPath(open, path, destination));
    expanded.clear();
    for (const open of branchesAfterMove) expanded.add(open);
    folder = renamedPath(folder, path, destination);
    if (treeFocusPath) treeFocusPath = renamedPath(treeFocusPath, path, destination);
    rememberOpenDocuments();
    renderTabs();
    renderDetails();
    return warning;
}

function hasTrackedAI(item) {
    return item.markdownReview && item.editorState?.field(item.markdownReview.field, false)?.some(isTrackedAI);
}

function fileViews() {
    return [...documents.values()].map(item => ({
        path: item.path,
        base: item.base.revision,
        blocked: Boolean(item.review || item.reviewBusy || !canReview(item) || hasTrackedAI(item)),
    }));
}

function affectedTabs(path) {
    const roots = branches.get("") ?? [];
    const target = workspaceFilePath(path, roots);
    return [...documents.keys()].filter(open => {
        const file = workspaceFilePath(open, roots);
        return target && file ? file === target || file.startsWith(target + "/") :
            open === path || open.startsWith(path + "/");
    });
}

async function renderTrash() {
    const entries = await invoke("list_trash");
    $("trash-files").replaceChildren(...entries.map(entry => {
        const row = document.createElement("li");
        row.append(button(`Restore ${shownPath(entry.path)}`, () => restoreEntry(entry)));
        return row;
    }));
    if (!entries.length) $("trash-status").textContent = "Trash is empty.";
}

async function restoreEntry(entry) {
    if (mutating) return;
    mutating = true;
    viewEpoch++;
    try {
        if (affectedTabs(entry.path).length) {
            throw new Error("Close the affected tabs before restoring this entry.");
        }
        const warning = await invoke("restore_entry", {id: entry.id});
        await reloadTree();
        await renderTrash();
        $("trash-status").textContent = warning ?? `Restored ${shownPath(entry.path)}.`;
        $("trash-close").focus();
    } catch (error) {
        $("trash-status").textContent = String(error);
    } finally {
        mutating = false;
    }
}

$("trash-open").onclick = async () => {
    if (mutating || choosing) return;
    $("trash-files").replaceChildren();
    $("trash-status").textContent = "";
    $("trash-dialog").showModal();
    try { await renderTrash(); }
    catch (error) { $("trash-status").textContent = String(error); }
};
$("trash-close").onclick = () => { if (!mutating) $("trash-dialog").close(); };
$("trash-dialog").oncancel = event => { if (mutating) event.preventDefault(); };

$("trash-empty-open").onclick = () => {
    if (!workspace || choosing || mutating || document.querySelector("dialog[open]")) return;
    $("trash-empty-error").hidden = true;
    $("trash-empty-dialog").showModal();
    $("trash-empty-cancel").focus();
};
$("trash-empty-cancel").onclick = () => {
    if (!mutating) $("trash-empty-dialog").close();
};
$("trash-empty-dialog").oncancel = event => { if (mutating) event.preventDefault(); };
$("trash-empty-dialog").onclose = () => $("trash-empty-open").focus();
$("trash-empty-confirm").onclick = async () => {
    const dialog = $("trash-empty-dialog");
    if (!dialog.open || !workspace || choosing || mutating) return;
    const error = $("trash-empty-error");
    const confirm = $("trash-empty-confirm");
    const cancel = $("trash-empty-cancel");
    mutating = confirm.disabled = cancel.disabled = true;
    error.hidden = true;
    try {
        await invoke("empty_trash");
        dialog.close();
        status("Trash emptied.");
    } catch (failure) {
        error.textContent = String(failure);
        error.hidden = false;
    } finally {
        mutating = confirm.disabled = cancel.disabled = false;
        if (dialog.open) cancel.focus();
    }
};

const gitDetails = createGitDetails({
    query: path => invoke("git_file_details", {path}),
    commit: ({path, branchRef, expectedHead, expectedRevision, message}) => invoke("git_commit_saved_file", {
        path, branchRef, expectedHead, expectedRevision, message,
    }),
    epoch: () => viewEpoch,
    workspace: () => workspaceId,
    isOpen: () => $("git-dialog").open,
});
let gitReturnFocus = null;

function gitNodes() {
    return {
        path: $("git-path"),
        branch: $("git-branch"),
        compare: $("git-compare"),
        unsaved: $("git-unsaved"),
        status: $("git-status"),
        diff: $("git-diff"),
        history: $("git-history"),
        commits: $("git-commits"),
        form: $("git-commit-form"),
        messagePreview: $("git-message-preview"),
        commitStatus: $("git-commit-status"),
        commitButton: $("git-commit"),
        refresh: $("git-refresh"),
        close: $("git-close"),
    };
}

function paintGitDetails() {
    const view = gitDetails.view();
    renderGitDetails(document, gitNodes(), {...view, path: shownPath(view.path)},
        gitDetails.formState($("git-message").value));
}

function trackGitDetails(pending) {
    paintGitDetails();
    pending.then(applied => { if (applied) paintGitDetails(); }).catch(report);
}

function showGitDetails(path, trigger) {
    if (!workspace || choosing || mutating || !gitDetails.canClose() || document.querySelector("dialog[open]")) return;
    gitReturnFocus = trigger ?? null;
    menus.close();
    $("git-message").value = "";
    $("git-dialog").showModal();
    trackGitDetails(gitDetails.open(path));
}

async function refreshGitDetails() {
    if (!$("git-dialog").open || choosing || mutating || !gitDetails.canRefresh()) return;
    const pending = gitDetails.refresh();
    paintGitDetails();
    try {
        if (!await pending) return;
        paintGitDetails();
        await reloadTree();
    } catch (error) {
        report(error);
    }
}

$("git-commit-form").addEventListener("submit", event => event.preventDefault());
$("git-message").addEventListener("input", () => paintGitDetails());
$("git-commit").onclick = () => {
    if (!$("git-dialog").open || choosing || mutating || !gitDetails.canClose()) return;
    const message = $("git-message").value;
    const pending = gitDetails.submit(message);
    paintGitDetails();
    pending.then(result => {
        if (!result.apply) return;
        if (result.clearMessage) $("git-message").value = "";
        paintGitDetails();
        if (result.refresh) return refreshGitDetails();
    }).catch(report);
};
$("git-refresh").onclick = () => {
    if (!$("git-dialog").open || choosing || mutating || !gitDetails.canRefresh()) return;
    refreshGitDetails().catch(report);
};
$("git-close").onclick = () => {
    if (!gitDetails.canClose()) return;
    $("git-dialog").close();
};
$("git-dialog").oncancel = event => {
    if (!gitDetails.canClose()) event.preventDefault();
};
$("git-dialog").onclose = () => {
    gitDetails.dismiss();
    const back = gitReturnFocus;
    gitReturnFocus = null;
    if (back?.isConnected) back.focus();
    else if (!setTreeFocus(treeFocusPath, true)) $("files-pane").focus();
};

function showSearch() {
    const dialog = $("search-dialog");
    if (!workspace || choosing || mutating || document.querySelector("dialog[open]")) return;
    const roots = (branches.get("") ?? []).filter(entry => entry.kind === "root").length;
    menus.close();
    $("search-scope").textContent = `${workspace} · ${roots} available ${roots === 1 ? "root" : "roots"} · Saved UTF-8 text`;
    $("search-results").replaceChildren();
    $("search-status").textContent = searching ? "Finishing the previous scan…" : "";
    dialog.showModal();
    $("search-query").select();
}

async function jumpToSearchResult(result) {
    const item = await open(result.path, result.kind);
    if (!item || active !== item) return;
    $("search-dialog").close();
    if (editor) {
        const selection = searchSelection(editor.state.doc, result);
        editor.dispatch({selection, scrollIntoView: true});
        if (selection.head === undefined) status("This match no longer aligns with the open document.");
    }
    focusEditorView();
}

function renderSearchResults(report, query) {
    const results = $("search-results");
    results.replaceChildren(...report.results.map(result => {
        const row = document.createElement("li");
        const match = button("", () => jumpToSearchResult(result)
            .catch(error => { $("search-status").textContent = String(error); }));
        const title = document.createElement("strong");
        title.textContent = `${shownPath(result.path)}:${result.line}`;
        const preview = document.createElement("span");
        preview.textContent = result.preview;
        match.title = workspaceFilePath(result.path, branches.get("") ?? []) ?? title.textContent;
        match.append(title, preview);
        row.append(match);
        return row;
    }));
    const count = report.results.length;
    const matchStatus = !query ? "Index rebuilt" :
        report.more_matches ? `Showing first ${count} matches` :
        count === 0 ? "No matches" : `${count} ${count === 1 ? "match" : "matches"}`;
    const details = [
        matchStatus, `${report.files} ${report.files === 1 ? "file" : "files"} ${query ? "searched" : "indexed"}`,
        `Scanned at ${new Date(report.scanned_at * 1000).toLocaleTimeString()}`,
    ];
    if (report.skipped) details.push(`${report.skipped} skipped`);
    if (report.limited) details.push("Scan limit reached");
    $("search-status").textContent = details.join(" · ");
    (results.firstElementChild?.firstElementChild ?? $("search-query")).focus();
}

$("search-results").addEventListener("keydown", event => {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey || event.isComposing) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const row = event.target.closest("li");
    if (!row) return;
    event.preventDefault();
    const next = event.key === "ArrowDown" ? row.nextElementSibling : row.previousElementSibling;
    next?.firstElementChild.focus();
});

$("search-close").onclick = () => $("search-dialog").close();
$("search-form").onsubmit = async event => {
    event.preventDefault();
    if (searching) return;
    const query = $("search-query").value.trim();
    const rebuild = event.submitter === $("search-rebuild");
    if (!query && !rebuild) {
        $("search-status").textContent = "Enter text to search.";
        return;
    }
    searching = true;
    const epoch = viewEpoch;
    $("search-results").replaceChildren();
    $("search-status").textContent = rebuild ? "Rebuilding index…" : "Searching…";
    $("search-submit").disabled = $("search-rebuild").disabled = true;
    try {
        const report = await invoke("search_workspace", {query, rebuild});
        if (epoch === viewEpoch && $("search-dialog").open) renderSearchResults(report, query);
    } catch (error) {
        if ($("search-dialog").open) $("search-status").textContent = String(error);
    } finally {
        searching = false;
        $("search-submit").disabled = $("search-rebuild").disabled = false;
    }
};

async function removeWorkspaceRoot(path) {
    if (choosing || mutating || !workspace) return;
    const removed = [...documents.values()].filter(item => item.path.startsWith(path + "/"));
    if (removed.some(item => item.saving || hasChanges(item) || item.reviewBusy)) {
        return status("Save or close this folder’s open changes before removing it.");
    }
    mutating = true;
    try {
        workspace = await invoke("remove_workspace_root", {path});
        viewEpoch++;
        for (const item of removed) documents.delete(item.path);
        for (const branch of expanded) {
            if (branch === path || branch.startsWith(path + "/")) expanded.delete(branch);
        }
        if (removed.includes(active)) {
            const remaining = documents.values().next().value;
            if (remaining) display(remaining, false);
            else {
                destroyEditor();
                editor = active = null;
                releaseEditorImage();
                $("editor").textContent = "Select a file.";
            }
        }
        setCreationUndo(null);
        resetConversation(true, workspaceId).catch(report);
        renderTabs();
        renderDetails();
        await reloadTree();
        setTreeFocus(treeFocusPath, true);
        status("");
    } finally { mutating = false; }
}

let importRequest = null;
let importing = false;
let destinationPath = "";
let destinationRequest = 0;

const importCopyFor = {
    docx: {
        heading: "Import DOCX",
        description: "Creates a new folder in the selected destination.",
        choose: "Choose DOCX…",
        empty: "No DOCX selected",
        progress: "Importing DOCX. This can take up to a minute.",
        none: "No comments, tracked changes, or blocked media were reported.",
        pick: "choose_docx",
        run: "import_docx",
        cancel: "cancel_docx_import",
        discard: "discard_docx_selection",
        prefix: "selected-docx-",
    },
    pdf: {
        heading: "Import PDF",
        description: "Creates a new folder with editable Markdown, a copy of the PDF, and an import report.",
        choose: "Choose PDF…",
        empty: "No PDF selected",
        progress: "Importing PDF. This can take up to a minute.",
        none: "No page warnings were reported.",
        pick: "choose_pdf",
        run: "import_pdf",
        cancel: "cancel_pdf_import",
        discard: "discard_pdf_selection",
        prefix: "selected-pdf-",
    },
};

function importCopy(request = importRequest) {
    return importCopyFor[request?.format === "pdf" ? "pdf" : "docx"];
}

function updateImportFields() {
    const copy = importCopy();
    $("import-heading").textContent = copy.heading;
    $("import-description").textContent = copy.description;
    $("import-select-source").textContent = copy.choose;
    $("import-source").textContent = importRequest.label || copy.empty;
    $("import-destination").textContent = importRequest.parent ? shownPath(importRequest.parent) : "No folder selected";
    $("import-submit").disabled = importing || !importRequest.source || !importRequest.parent;
}

function showImport({source = "", parent = folder, format = "docx"} = {}) {
    if (choosing || mutating || importing || !workspace || $("import-dialog").open) return;
    importRequest = {source, parent, format, label: source ? shownPath(source) : ""};
    $("import-name").value = source ? defaultBundleName(source) : "";
    $("import-progress").textContent = "";
    $("import-error").hidden = true;
    $("import-report").hidden = true;
    $("import-losses").replaceChildren();
    $("import-meta").textContent = "";
    $("import-open").hidden = true;
    $("import-submit").hidden = false;
    $("import-name").disabled = false;
    $("import-select-source").disabled = false;
    $("import-select-destination").disabled = false;
    $("import-cancel").textContent = "Cancel";
    updateImportFields();
    $("import-dialog").showModal();
    if (source) $("import-name").select();
    else $("import-select-source").focus();
}

$("import-select-source").onclick = async () => {
    if (choosing || importing || !importRequest) return;
    const request = importRequest;
    choosing = true;
    $("import-error").hidden = true;
    try {
        const picked = await invoke(importCopy(request).pick);
        if (!picked) return;
        if (request !== importRequest || !$("import-dialog").open) {
            await invoke(importCopy(request).discard, {source: picked.source});
            return;
        }
        request.source = picked.source;
        request.label = picked.label;
        $("import-name").value = defaultBundleName(picked.label);
        updateImportFields();
        $("import-name").select();
    } catch (error) {
        $("import-error").textContent = String(error);
        $("import-error").hidden = false;
    } finally { choosing = false; }
};

async function browseImportDestination(path) {
    const request = ++destinationRequest;
    const list = $("import-folder-list");
    const error = $("import-folder-error");
    const confirm = $("import-folder-confirm");
    $("import-folder-location").textContent = path ? shownPath(path) : "Workspace folders";
    $("import-folder-up").disabled = !path;
    confirm.disabled = true;
    list.replaceChildren();
    error.textContent = "";
    destinationPath = path;
    try {
        const entries = await invoke("list_directory", {path});
        if (request !== destinationRequest || !$("import-folder-dialog").open) return;
        for (const entry of entries.filter(entry => entry.kind === (path ? "folder" : "root"))) {
            const child = pathInFolder(path, entry.name);
            const item = document.createElement("li");
            item.append(button(entry.label ?? entry.name, () => browseImportDestination(child)));
            list.append(item);
        }
        confirm.disabled = !path;
    } catch (problem) {
        if (request === destinationRequest) error.textContent = String(problem);
    }
}

$("import-select-destination").onclick = () => {
    if (!importRequest || importing || choosing) return;
    $("import-folder-dialog").showModal();
    browseImportDestination(importRequest.parent).catch(report);
};
$("import-folder-up").onclick = () =>
    browseImportDestination(destinationPath.split("/").slice(0, -1).join("/")).catch(report);
$("import-folder-cancel").onclick = () => $("import-folder-dialog").close();
$("import-folder-confirm").onclick = () => {
    if (!importRequest || !destinationPath) return;
    importRequest.parent = destinationPath;
    updateImportFields();
    $("import-folder-dialog").close();
};

async function openImported(path) {
    const existing = documents.get(path);
    if (existing && hasChanges(existing)) {
        display(existing);
        status("Unsaved edits were kept. The imported Markdown is also on disk.");
        return;
    }
    if (existing) documents.delete(path);
    const parents = ancestorFolders(path);
    folder = parents.at(-1) ?? "";
    for (const parent of parents) expanded.add(parent);
    await reloadTree();
    await open(path, "markdown");
}

$("import-cancel").onclick = async () => {
    if (importing) {
        try { await invoke(importCopy().cancel); }
        catch (error) { $("import-error").hidden = false; $("import-error").textContent = String(error); }
        return;
    }
    $("import-dialog").close();
};
$("import-dialog").onclose = () => {
    const request = importRequest;
    importRequest = null;
    if (request?.source?.startsWith(importCopy(request).prefix)) {
        invoke(importCopy(request).discard, {source: request.source}).catch(report);
    }
};
$("import-dialog").oncancel = event => {
    if (!importing) return;
    event.preventDefault();
    invoke(importCopy().cancel).catch(report);
};
$("import-open").onclick = () => {
    const path = $("import-open").dataset.path;
    if (!path) return;
    $("import-dialog").close();
    openImported(path).catch(report);
};
$("import-form").onsubmit = async event => {
    event.preventDefault();
    if (importing || choosing || !importRequest?.source || !importRequest.parent) return;
    const error = $("import-error");
    let name;
    try { name = importBundleName($("import-name").value); }
    catch (problem) {
        error.textContent = String(problem.message ?? problem);
        error.hidden = false;
        return;
    }
    importing = true;
    mutating = true;
    error.hidden = true;
    const copy = importCopy();
    $("import-progress").textContent = copy.progress;
    $("import-submit").disabled = $("import-name").disabled = true;
    $("import-select-source").disabled = $("import-select-destination").disabled = true;
    let completed = false;
    try {
        const imported = await invoke(copy.run, {
            source: importRequest.source,
            parent: importRequest.parent,
            name,
        });
        completed = true;
        $("import-progress").textContent = imported.warning ?? "Import finished.";
        const notes = imported.warnings ?? imported.losses ?? [];
        $("import-losses").replaceChildren(...notes.map(loss => {
            const item = document.createElement("li");
            item.textContent = loss.detail;
            return item;
        }));
        if (!$("import-losses").childElementCount) {
            const item = document.createElement("li");
            item.textContent = copy.none;
            $("import-losses").append(item);
        }
        $("import-meta").textContent = `${imported.converter}. Source SHA-256 ${imported.source_sha256}.`;
        $("import-report").hidden = false;
        $("import-submit").hidden = true;
        $("import-open").hidden = false;
        $("import-open").dataset.path = imported.markdown_path;
        $("import-cancel").textContent = "Close";
        $("import-open").focus();
        await reloadTree().catch(report);
        status(imported.warning ?? "");
    } catch (problem) {
        error.textContent = String(problem);
        error.hidden = false;
        $("import-progress").textContent = "";
    } finally {
        importing = false;
        mutating = false;
        if (!completed) {
            $("import-name").disabled = false;
            $("import-select-source").disabled = $("import-select-destination").disabled = false;
            updateImportFields();
        }
    }
};

const exportDialog = $("export-dialog");
let exportRequest = null;

function exportStillValid(item, path, base) {
    const openItem = documents.get(path);
    if (openItem) return openItem === item && item.base === base && canReview(item);
    return item.path === path && item.base === base && canReview(item);
}

function askExportFormat(item) {
    const dialog = $("export-format");
    $("export-format-file").textContent = filename(item.path);
    return new Promise(resolve => {
        let settled = false;
        const finish = value => {
            if (settled) return;
            settled = true;
            dialog.close();
            resolve(value);
        };
        $("export-format-docx").onclick = () => finish("docx");
        $("export-format-pdf").onclick = () => finish("pdf");
        $("export-format-cancel").onclick = () => finish(null);
        dialog.oncancel = event => {
            event.preventDefault();
            finish(null);
        };
        dialog.showModal();
        $("export-format-cancel").focus();
    });
}

const manageExportTemplates = createExportTemplatePicker({document, $, invoke});

async function exportEntry(path) {
    if (!exportAvailable || !isMarkdown(path)) return;
    const openItem = documents.get(path);
    if (openItem) return chooseExport(openItem);
    const base = await invoke("read_document", {path});
    const item = {path, kind: "markdown"};
    setBase(item, base);
    return chooseExport(item);
}

async function chooseExport(item = active) {
    if (choosing || mutating || !exportAvailable || !canPreview(item) || document.querySelector("dialog[open]")) return;
    if (!canReview(item)) return status("Save or resolve changes to this Markdown file before exporting.");
    const format = await askExportFormat(item);
    if (!format || document.querySelector("dialog[open]")) return;
    await showExport(format, item);
}

async function showExport(format, item = active) {
    if (choosing || mutating || !canPreview(item) || document.querySelector("dialog[open]")) return;
    if (!canReview(item)) return status("Save or resolve changes to this Markdown file before exporting.");
    const epoch = viewEpoch;
    const {path, base} = item;
    const template = await manageExportTemplates({mode: "export", format, returnFocus: $("file-menu")});
    if (!template || epoch !== viewEpoch || !exportStillValid(item, path, base)) return;
    if (document.querySelector("dialog[open]")) return;
    let destination;
    choosing = true;
    try {
        destination = await invoke("choose_export_destination", {
            source: path,
            base: base.revision,
            format,
            template: template.id,
        });
    } catch (problem) {
        return status(String(problem));
    } finally {
        choosing = false;
    }
    if (!destination) return;
    if (epoch !== viewEpoch || !exportStillValid(item, path, base)) {
        await invoke("cancel_export", {id: destination.id});
        return;
    }

    exportRequest = {...destination, epoch, item, path, base, running: false};
    const title = format.toUpperCase();
    $("export-heading").textContent = `Export ${title}`;
    $("export-destination").textContent = destination.label;
    $("export-template").textContent = `Template: ${template.label}`;
    $("export-message").textContent = destination.overwrite ? "Replace the existing file at this destination?" : "";
    $("export-error").hidden = true;
    $("export-report").hidden = true;
    $("export-cancel").textContent = "Cancel";
    $("export-cancel").disabled = false;
    $("export-overwrite").hidden = !destination.overwrite;
    exportDialog.showModal();
    $("export-cancel").focus();
    if (!destination.overwrite) await runExport(exportRequest);
}

async function runExport(request) {
    if (!request || request.running) return;
    const {id, overwrite, epoch, item, path, base} = request;
    if (epoch !== viewEpoch || !exportStillValid(item, path, base)) {
        exportDialog.close();
        return;
    }
    request.running = true;
    mutating = true;
    $("export-overwrite").hidden = true;
    $("export-message").textContent = "Exporting…";
    try {
        const result = await invoke("export_document", {id, overwrite});
        if (exportRequest !== request || epoch !== viewEpoch) return;
        $("export-message").textContent = "Export complete.";
        const substitutions = result.substitutions.map(detail => {
            const entry = document.createElement("li");
            entry.textContent = detail;
            return entry;
        });
        $("export-substitutions").replaceChildren(...substitutions);
        $("export-substitutions").hidden = !substitutions.length;
        $("export-no-substitutions").hidden = Boolean(substitutions.length);
        $("export-meta").textContent = [result.converter, result.style, result.template].filter(Boolean).join(" · ");
        $("export-report").hidden = false;
        await reloadTree().catch(report);
    } catch (problem) {
        if (exportRequest !== request || epoch !== viewEpoch) return;
        $("export-message").textContent = "";
        $("export-error").textContent = String(problem);
        $("export-error").hidden = false;
    } finally {
        request.running = false;
        mutating = false;
        if (exportRequest === request) {
            $("export-cancel").textContent = "Close";
            $("export-cancel").disabled = false;
            $("export-cancel").focus();
        }
    }
}

async function cancelExport() {
    const request = exportRequest;
    if (!request?.running) {
        exportDialog.close();
        return;
    }
    const cancel = $("export-cancel");
    if (cancel.disabled) return;
    cancel.disabled = true;
    try {
        await invoke("cancel_export", {id: request.id});
    } catch (problem) {
        if (exportRequest !== request || !request.running) return;
        $("export-error").textContent = String(problem);
        $("export-error").hidden = false;
        cancel.disabled = false;
    }
}

$("export-overwrite").onclick = () => runExport(exportRequest).catch(report);
$("export-cancel").onclick = () => cancelExport().catch(report);
exportDialog.oncancel = event => {
    if (!exportRequest?.running) return;
    event.preventDefault();
    cancelExport().catch(report);
};
exportDialog.onclose = () => {
    const request = exportRequest;
    exportRequest = null;
    if (request) invoke("cancel_export", {id: request.id}).catch(report);
};

$("workspace-rename").onclick = () => showEntryDialog({kind: "workspace"});
$("entry-cancel").onclick = () => $("entry-dialog").close();
$("entry-dialog").oncancel = event => { if (mutating) event.preventDefault(); };
$("entry-form").onsubmit = async event => {
    event.preventDefault();
    if (mutating) return;
    const error = $("entry-error");
    const {kind, parent, path} = entryAction;
    const renamingWorkspace = kind === "workspace";
    if (!renamingWorkspace && [...documents.values()].some(item => item.saving)) {
        error.textContent = "Wait for the save to finish.";
        error.hidden = false;
        return;
    }
    mutating = true;
    if (!renamingWorkspace) viewEpoch++;
    $("entry-submit").disabled = $("entry-cancel").disabled = $("entry-name").disabled = true;
    try {
        if (renamingWorkspace) {
            workspace = await invoke("rename_workspace", {name: $("entry-name").value});
            renderWorkspaceName();
            $("entry-dialog").close();
            return;
        }
        let name = $("entry-name").value;
        if (kind === "sheet" && !isSheet(name)) name += ".sheet";
        const warning = await changeEntry(entryAction, name);
        $("entry-dialog").close();
        status(warning ?? "");
        await reloadTree().catch(report);
        setTreeFocus(path ? treeFocusPath ?? parent : parent, true);
        if (kind === "sheet") {
            mutating = false;
            await open(pathInFolder(parent,name),"sheet").catch(report);
        }
    } catch (problem) {
        error.textContent = String(problem);
        error.hidden = false;
    } finally {
        mutating = false;
        $("entry-submit").disabled = $("entry-cancel").disabled = $("entry-name").disabled = false;
        if ($("entry-dialog").open) $("entry-name").focus();
    }
};

function setWorkspace(name, id = "") {
    viewEpoch++;
    closeChangesToolbar();
    workspace = name;
    workspaceId = id == null ? "" : String(id);
    creationReviewId = null;
    if ($("creation-review").open) $("creation-review").close();
    changesetReview = null;
    if ($("changeset-review").open) $("changeset-review").close();
    showChangesetStatus(null);
    if ($("git-dialog").open) $("git-dialog").close();
    if (exportDialog.open) exportDialog.close();
    $("creation-text").textContent = "";
    setCreationUndo(null);
    resetConversation(Boolean(workspace), workspaceId).catch(report);
    $("workspace-layout").hidden = !name;
    $("workspace-home").hidden = Boolean(name);
    lastWorkspaceZone = "editor";
    lastWorkspaceControl = null;
    folder = "";
    treeFocusPath = null;
    expanded.clear();
    branches.clear();
    for (const item of documents.values()) clearPdfReviewSource(item);
    documents.clear();
    closedDocumentScroll.clear();
    closePdfCorrectionDialog();
    active = null;
    $("search-query").value = "";
    $("search-results").replaceChildren();
    destroyEditor();
    editor = null;
    releaseEditorImage();
    markdownUI.position();
    $("editor").textContent = "Select a file.";
    renderTabs();
    renderDetails();
    renderTree();
    if (name) recoverChangeset().catch(report);
}

function renderWorkspaceHome(saved) {
    $("saved-workspaces").replaceChildren(...saved.map(entry => {
        const tile = button("", () => selectWorkspace("open_saved_workspace", {id: entry.id}));
        const title = document.createElement("strong");
        title.textContent = entry.name;
        tile.append(title);
        for (const path of entry.roots) {
            const root = document.createElement("span");
            root.textContent = path;
            tile.append(root);
        }
        return tile;
    }));
    $("saved-workspaces").hidden = saved.length === 0;
}

function dialogResult(dialog) {
    dialog.returnValue = "";
    return new Promise(resolve => {
        dialog.addEventListener("close", () => resolve(dialog.returnValue), {once: true});
        dialog.showModal();
    });
}

async function confirmWorkspaceFolders(result) {
    if (result?.type !== "notice") return result;
    const dialog = $("workspace-ai-notice");
    const suppress = $("workspace-ai-notice-suppress");
    suppress.checked = false;
    $("workspace-ai-notice-paths").replaceChildren(...result.paths.map(path => {
        const row = document.createElement("li");
        row.textContent = path;
        return row;
    }));
    const accepted = await dialogResult(dialog) === "accept";
    return invoke("confirm_workspace_folders", {accepted, suppress: accepted && suppress.checked});
}

async function showWorkspaceAiSettings(returnFocus = $("file-menu")) {
    const show = $("workspace-ai-settings-show");
    const preview = $("settings-preview");
    const saveAll = $("settings-save-all");
    const authorName = $("settings-author-name");
    authorName.value = localStorage.getItem("offish.markdownAuthor") ?? "";
    saveAll.checked = saveAllOnShortcut;
    show.checked = await invoke("workspace_ai_notice");
    await themes.openSettings();
    preview.value = markdownVisible ? "visible" : "wysiwyg";
    previewWidthInput.value = previewWidth;
    const saved = await dialogResult($("workspace-ai-settings")) === "save";
    if (returnFocus?.isConnected) returnFocus.focus();
    if (!saved) return;
    const name = authorName.value.trim();
    localStorage.setItem("offish.markdownAuthor", name);
    markdownAuthor = name || DEFAULT_AUTHOR;
    if (previewWidthInput.valueAsNumber !== previewWidth) {
        previewWidth = previewWidthInput.valueAsNumber;
        localStorage.setItem(previewWidthKey, String(previewWidth));
        applyPreviewWidth();
    }
    themes.saveSettings();
    saveAllOnShortcut = saveAll.checked;
    localStorage.setItem("offish.saveAllOnShortcut", String(saveAllOnShortcut));
    await invoke("workspace_ai_notice", {show: show.checked});
    const visible = preview.value === "visible";
    if (visible === markdownVisible) return;
    await invoke("markdown_preview", {style: visible ? "visible" : "wysiwyg"});
    markdownVisible = visible;
    if (active && canPreview(active) && markdownView(active) !== "source") {
        await setMarkdownMode(active, "preview");
    }
}
$("settings-cancel").onclick = () => $("workspace-ai-settings").close("cancel");

$("settings-export-templates").onclick = event => {
    event.preventDefault();
    event.stopPropagation();
    manageExportTemplates({
        mode: "manage",
        format: "docx",
        returnFocus: $("settings-export-templates"),
    }).catch(report);
};

function applyWorkspaceChrome(state) {
    exportAvailable = Boolean(state?.export_available);
    const close = $("close-offish");
    if (close) close.hidden = !state?.close_button;
}

async function loadWorkspaceState() {
    markdownVisible = (await invoke("markdown_preview").catch(() => "wysiwyg")) === "visible";
    let state = await invoke("workspace_state");
    applyWorkspaceChrome(state);
    if (state.startup_folder_notice) {
        choosing = true;
        try {
            await confirmWorkspaceFolders({type: "notice", paths: state.startup_folder_notice});
            state = await invoke("workspace_state");
            applyWorkspaceChrome(state);
        } finally { choosing = false; }
    }
    const {name, id, saved, warning, open_documents, active_document} = state;
    setWorkspace(name ?? "", id ?? "");
    if (name) {
        await reloadTree();
        await restoreOpenDocuments(open_documents, active_document);
        if (!active && document.activeElement === document.body) await focusFiles();
    } else {
        renderWorkspaceHome(saved);
    }
    if (warning) status(warning);
}

async function selectWorkspace(command, args) {
    if (choosing || mutating || $("trash-empty-dialog").open || [...documents.values()].some(item => item.saving)) return;
    const adding = command === "add_workspace_folders" && Boolean(workspace);
    if (!adding && unsaved() && !window.confirm("Discard your unsaved drafts and leave this workspace?")) return;
    choosing = true;
    try {
        if (command === "close_workspace") {
            await invoke(command);
            await loadWorkspaceState();
            ($("saved-workspaces").querySelector("button") ?? $("create-workspace")).focus();
            return;
        }
        const selected = await confirmWorkspaceFolders(await invoke(command, args));
        if (!selected) return;
        status("");
        const name = selected.name ?? selected;
        if (adding) workspace = name;
        else {
            const state = await invoke("workspace_state");
            applyWorkspaceChrome(state);
            setWorkspace(state.name ?? name, state.id ?? "");
            await reloadTree();
            await restoreOpenDocuments(state.open_documents, state.active_document);
            setTreeFocus(treeFocusPath, true);
            return;
        }
        await reloadTree();
    } finally { choosing = false; }
}

$("create-workspace").onclick = () => selectWorkspace("create_workspace").catch(report);

async function chooseFile() {
    if (choosing || mutating || $("trash-empty-dialog").open || [...documents.values()].some(item => item.saving)) return;
    choosing = true;
    let selected;
    try {
        selected = await confirmWorkspaceFolders(await invoke("choose_file", {preserveWorkspace: unsaved()}));
        if (!selected) return;
        if (selected.switched) {
            const state = await invoke("workspace_state");
            applyWorkspaceChrome(state);
            setWorkspace(state.name ?? selected.workspace, state.id ?? "");
            await reloadTree();
            await restoreOpenDocuments(state.open_documents, state.active_document);
        }
        const parents = ancestorFolders(selected.path);
        folder = parents.at(-1) ?? "";
        for (const parent of parents) expanded.add(parent);
        await reloadTree();
    } finally { choosing = false; }
    if (isDocx(selected.path)) {
        showImport({source: selected.path, parent: selected.path.slice(0, Math.max(0, selected.path.lastIndexOf("/")))});
        return;
    }
    await open(selected.path, isMarkdown(selected.path) ? "markdown" : "reference");
}

async function clipboardAction(action) {
    const view = editor;
    if (!view || (action !== "copy" && view.state.readOnly)) return;
    const state = view.state;
    if (action === "paste") {
        const text = await invoke("clipboard_text");
        if (editor !== view || view.state !== state || !text) return;
        view.dispatch(view.state.replaceSelection(text), {userEvent: "input.paste"});
    } else {
        const {from, to} = state.selection.main;
        if (from === to) return;
        const text = state.sliceDoc(from, to);
        await invoke("copy_text", {text: active?.markdownReview?.clipboardText(text, state) ?? text});
        if (action === "cut" && editor === view && view.state === state) {
            view.dispatch(view.state.replaceSelection(""), {userEvent: "delete.cut"});
        }
    }
    if (editor === view) view.focus();
}

async function pasteMarkdownImage(item, view, file) {
    if (item.review || item.reviewBusy || editedCell(item)) {
        throw new Error("Finish the current review or cell edit before pasting an image.");
    }
    if (view.state.field(pasteTarget)) throw new Error("Wait for the current image to finish pasting.");
    const path = item.path;
    const updateTarget = spec => {
        if (active === item) editor.dispatch(spec);
        else item.editorState = item.editorState.update(spec).state;
    };
    view.dispatch({effects: setPasteTarget.of({range: view.state.selection.main})});
    let reference, warning;
    try {
        const encoded = await readClipboardImage(file);
        if (item.path !== path || documents.get(path) !== item || !item.editorState?.field(pasteTarget)) return;
        [reference, warning] = await invoke("store_markdown_image", {workspaceId, path, encoded});
        if (documents.get(path) !== item || item.path !== path) throw new Error(`Image saved as ${reference}. The document was closed or moved.`);
        const state = item.editorState;
        const target = state?.field(pasteTarget);
        if (!target || item.review || item.reviewBusy || state.readOnly) throw new Error(`Image saved as ${reference}. Paste the link after the current review.`);
        const {from, to} = target.range;
        const changes = state.changes({from, to, insert: `![Pasted image](${reference})`});
        const selection = state.selection.main.eq(target.range) ? {anchor: changes.mapPos(to, 1)} : undefined;
        updateTarget({changes, selection, userEvent: "input.paste", annotations: isolateHistory.of("full"),
            effects: setPasteTarget.of(null)});
        if (state.doc.eq(item.editorState.doc)) throw new Error(`Image saved as ${reference}. The link could not be inserted at the paste location.`);
        if (active !== item) {
            item.text = (item.text.startsWith("\uFEFF") ? "\uFEFF" : "") + item.editorState.sliceDoc();
            renderTabs();
        }
        if (warning) status(warning);
    } finally {
        if (documents.get(item.path) === item && item.editorState?.field(pasteTarget)) {
            updateTarget({effects: setPasteTarget.of(null)});
        }
        if (reference) reloadTree().catch(report);
    }
}

function requestClose() {
    if (choosing || mutating || [...documents.values()].some(item => item.saving)) return status("Wait for the current operation to finish.");
    if (!unsaved() || window.confirm("Discard unsaved drafts and close Offish?")) return invoke("close_offish");
}

$("close-offish").onclick = () => requestClose();

document.addEventListener("keydown", event => {
    if (event.defaultPrevented || !isSaveShortcut(event) || event.isComposing) return;
    event.preventDefault();
    saveRequested(event.shiftKey).catch(report);
});

document.addEventListener("keydown", event => {
    if (event.altKey || event.metaKey || event.isComposing) return;
    if (event.ctrlKey && event.shiftKey && event.key.toLowerCase() === "f" && workspace) {
        if ($("search-dialog").open) {
            event.preventDefault();
            $("search-query").focus();
        } else if (!document.querySelector("dialog[open]")) {
            event.preventDefault();
            showSearch();
        }
        return;
    }
    if (event.shiftKey) return;
    const dialog = event.target.closest?.("dialog[open]");
    if (dialog && !event.ctrlKey && event.target.matches("button") &&
        !event.target.closest("#export-templates-list") &&
        (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
        const buttons = [...dialog.querySelectorAll("button:not(:disabled)")]
            .filter(button => !button.closest("[hidden]"));
        const target = dialogButtonIndex(buttons.indexOf(event.target), buttons.length, event.key);
        if (target === null) return;
        event.preventDefault();
        buttons[target].focus();
    } else if (!dialog && event.ctrlKey && event.key.toLowerCase() === "w" &&
        active && focusZone(event.target) === "editor") {
        event.preventDefault();
        if (!event.repeat) closeTab(active);
    }
}, true);

const menus = floatingMenu($("floating-menu"), report);
function focusZone(element) {
    return element?.closest("[data-focus-zone]")?.dataset.focusZone ?? null;
}

function updatePaneHighlight() {
    const zone = keyboardPaneFocus ? focusZone(document.activeElement) : null;
    for (const element of document.querySelectorAll("[data-focus-zone]")) {
        element.classList.toggle("keyboard-pane-focus", element.dataset.focusZone === zone);
    }
}

document.addEventListener("focusin", event => {
    const zone = focusZone(event.target);
    if (zone && zone !== "menu") {
        lastWorkspaceZone = zone;
        lastWorkspaceControl = event.target;
    }
    updatePaneHighlight();
});
document.addEventListener("pointerdown", () => {
    keyboardPaneFocus = false;
    updatePaneHighlight();
}, true);

function firstDetailsButton() {
    return [...$("details-pane").querySelectorAll("button:not(:disabled)")]
        .find(button => !button.closest("[hidden], [popover]:not(:popover-open)"));
}

function chatPromptReady() {
    const form = $("conversation-form");
    return Boolean(form && !form.hidden && $("conversation-prompt")?.querySelector(".cm-content"));
}

async function focusFiles() {
    if ($("files-pane").hidden) return $("files-pane-toggle").focus();
    const path = active?.path;
    if (!path) {
        if (!setTreeFocus(treeFocusPath, true)) $("files-pane").focus();
        return;
    }
    const row = treeRows().find(row => row.dataset.path === path);
    if (row && !row.firstElementChild.disabled) {
        setTreeFocus(path, true);
        return;
    }
    $("files-pane").focus();
    if (!workspace) return;
    const parents = ancestorFolders(path);
    for (const parent of parents) expanded.add(parent);
    const epoch = viewEpoch;
    await reloadTree();
    // Loading a collapsed folder must not steal focus if the user moved on.
    if (document.activeElement !== $("files-pane") || epoch !== viewEpoch || active?.path !== path) return;
    setTreeFocus(path, true);
}

async function focusWorkspaceZone(zone, previous = null) {
    if (zone === "menu") return $("file-menu").focus();
    if (!workspace) return ($("saved-workspaces").querySelector("button") ?? $("create-workspace")).focus();
    if (zone === "files") {
        if (previous?.isConnected && !previous.closest("[hidden]") && !previous.disabled &&
            previous !== $("files-pane")) return previous.focus();
        return focusFiles();
    }
    if (zone === "editor") return focusEditorView();
    if (zone === "details") {
        const first = firstDetailsButton();
        if (first && previous?.isConnected && !previous.closest("[hidden], [popover]:not(:popover-open)") && !previous.disabled &&
            previous.matches("button, textarea")) return previous.focus();
        return first?.focus();
    }
    const divider = $(zone);
    if (divider?.hidden) $(zone.replace("-divider", "-pane-toggle"))?.focus();
    else divider?.focus();
}

document.addEventListener("keydown", event => {
    if (!event.altKey || event.ctrlKey || event.metaKey || event.isComposing ||
        choosing || mutating || document.querySelector("dialog[open]")) return;
    if (!event.shiftKey && event.key.toLowerCase() === "t" && canPreview(active)) {
        event.preventDefault();
        event.stopPropagation();
        const toggle = $("markdown-track-changes");
        if (!event.repeat && !toggle.disabled) {
            menus.close(true);
            toggle.click();
        }
        return;
    }
    if (!event.shiftKey && event.key.toLowerCase() === "f" && workspace) {
        event.preventDefault();
        event.stopPropagation();
        if (!event.repeat) {
            menus.close();
            panes.toggleFocus();
        }
        return;
    }
    if (!event.shiftKey && event.key.toLowerCase() === "m") {
        const inPrompt = event.target.closest?.("#conversation-prompt");
        const zone = focusZone(event.target.closest?.("#floating-menu") ?
            document.querySelector('button[aria-controls="floating-menu"][aria-expanded="true"]') : event.target);
        if (inPrompt || zone === "editor") {
            event.preventDefault();
            event.stopPropagation();
            if (inPrompt) $("conversation-mode").click();
            else cycleDocumentMode().catch(report);
        }
        return;
    }
    if (!event.shiftKey && event.key.toLowerCase() === "e") {
        const zone = focusZone(event.target);
        if (zone === "editor" && canPreview(active)) {
            event.preventDefault();
            event.stopPropagation();
            chooseExport(active).catch(report);
        }
        return;
    }
    if (event.shiftKey && event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
    const origin = event.target.closest?.("#floating-menu") ?
        document.querySelector('button[aria-controls="floating-menu"][aria-expanded="true"]') : event.target;
    const current = focusZone(origin) ?? lastWorkspaceZone;
    if (!workspace && (event.key === "ArrowLeft" || event.key === "ArrowRight")) return;
    const destination = paneDestination(current, lastWorkspaceZone, event.key, event.shiftKey, panes.hidden);
    if (!destination) {
        if (current !== "menu" && (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
            event.preventDefault();
            event.stopPropagation();
        }
        return;
    }
    event.preventDefault();
    event.stopPropagation();
    const promptReady = destination === "details" && chatPromptReady();
    if (event.repeat || destination === "details" && !promptReady && !firstDetailsButton()) return;
    const previous = current === "menu" && event.key === "ArrowDown" ? lastWorkspaceControl : null;
    keyboardPaneFocus = true;
    menus.close();
    if (detailsEntry(event.key, promptReady) === "prompt") $("conversation-prompt").focus();
    else focusWorkspaceZone(destination, previous).catch(report);
    updatePaneHighlight();
}, true);

$("file-menu").onclick = () => menus.open($("file-menu"), [
    {label: "New file…", run: () => showEntryDialog({kind: "file"}), disabled: !folder},
    {label: "New spreadsheet…", run: () => showEntryDialog({kind: "sheet"}), disabled: !folder},
    {label: "New folder…", run: () => showEntryDialog({kind: "folder"}), disabled: !folder},
    null,
    {label: "Open file…", run: chooseFile},
    ...folderImportActions(Boolean(workspace) && (branches.get("") ?? []).some(entry => entry.kind === "root")).map(action => ({
        label: action.label,
        disabled: action.disabled,
        run: () => showImport({format: action.format}),
    })),
    ...(exportAvailable ? [
        {label: "Export…", run: () => chooseExport(active), disabled: !canPreview(active)},
    ] : []),
    {label: "Open folder…", run: () => selectWorkspace("choose_folder")},
    {label: "Add Folder to Workspace…", run: () => selectWorkspace("add_workspace_folders")},
    {label: "Create Workspace…", run: () => selectWorkspace("create_workspace")},
    {label: "Close Workspace", run: () => selectWorkspace("close_workspace"), disabled: !workspace},
    {label: "Focus mode", shortcut: "Alt+F", checked: panes.focused, run: () => panes.toggleFocus(), disabled: !workspace},
    {label: "Settings", run: () => showWorkspaceAiSettings($("file-menu"))},
    null,
    {label: "Save", run: () => save(), disabled: !active || active.readOnly || active.saving || !hasChanges(active)},
    {label: "Save all", run: () => saveRequested(true), disabled: ![...documents.values()].some(item => !item.readOnly && hasChanges(item))},
    {label: "Close tab", run: () => closeTab(active), disabled: !active},
    {label: "Exit", run: requestClose},
]);
$("edit-menu").onclick = () => {
    const editable = Boolean(editor && !editor.state.readOnly);
    const selection = Boolean(editor && !editor.state.selection.main.empty);
    menus.open($("edit-menu"), [
        {label: "Undo", run: () => { undo(editor); focusEditorView(); }, disabled: !editable || !undoDepth(editor.state)},
        {label: "Redo", run: () => { redo(editor); focusEditorView(); }, disabled: !editable || !redoDepth(editor.state)},
        null,
        {label: "Cut", run: () => clipboardAction("cut"), disabled: !editable || !selection},
        {label: "Copy", run: () => clipboardAction("copy"), disabled: !selection},
        {label: "Paste", run: () => clipboardAction("paste"), disabled: !editable},
        null,
        {label: "Find in File…", shortcut: "Ctrl+F", run: openFileFind, disabled: !canFindInFile()},
        {label: "Find in Workspace…", run: showSearch, disabled: !workspace},
        {label: "Add selection to chat", run: addSelectionToChat, disabled: !selection || !active || !isMarkdown(active.path)},
    ]);
};
for (const menu of [$("file-menu"), $("edit-menu")]) {
    menu.addEventListener("keydown", event => {
        if (event.key === "ArrowDown") {
            event.preventDefault();
            menu.click();
        }
    });
}
const markdownUI = markdownControls({
    toolbar: $("markdown-selection"), review: $("markdown-inline-review"), popup: $("markdown-edit-popup"),
    current: () => ({view: editor, item: active}), parser: previewLanguage.parser, status, author: () => markdownAuthor,
    pendingRanges, resolveAI: (range, accept) => decidePendingAI(active, accept, [range.id]).catch(report),
    findDocuments: query => query ? invoke("find_workspace_names", {query, filesOnly: true}) : listOpenFiles().slice(0, 20),
    documentLink: workspaceDocumentLink,
    openLink: (item, destination) => openPreviewLink(item, destination).catch(report),
});
$("add-to-chat").onclick = () => addSelectionToChat();
$("editor").addEventListener("scroll", markdownUI.position, true);
$("editor").addEventListener("click", event => { if (editor) markdownUI.click(editor, event); });
window.addEventListener("resize", markdownUI.position);
$("keep").onclick = () => {
    if (active?.conflict && window.confirm("Replace the disk version with your draft?")) save(active.conflict).catch(report);
};
$("reload").onclick = async () => {
    const item = active;
    if (!item?.conflict || !window.confirm("Discard your draft and load the disk version?")) return;
    await installReviewVersion(item, item.conflict);
    if (active === item) focusEditorView();
};
$("recover").onclick = () => {
    if (!active?.recovered || hasChanges(active)) return;
    active.text = active.recovered;
    active.editorState = null;
    display(active);
    status("Recovered draft loaded. Review it before saving.");
};
$("discard").onclick = async () => {
    const item = active;
    if (item?.recovered == null || !window.confirm("Discard the saved recovery copy?")) return;
    try {
        await invoke("discard_recovery", {path: item.path, draft: item.recovered});
        item.recovered = null;
        resetConversation.refreshDocument();
        renderDetails();
    } catch (error) { report(error); }
};
window.__TAURI__.event.listen("offish-close-request", () => {
    Promise.resolve().then(requestClose).catch(report);
}).catch(report);
await window.__TAURI__.event.listen("offish-cycle-tab", ({payload}) => cycleTabs(payload)).catch(report);
await window.__TAURI__.event.listen("offish-find-in-file", () => openFileFind().catch(report)).catch(report);

function setCreationUndo(path) {
    creationUndoPath = path;
    $("creation-undo").hidden = !path;
    $("undo-created-file").title = path ? `Move ${shownPath(path)} to Trash if unchanged` : "";
}

function dismissCreationUndoFor(path) {
    if (creationUndoPath && renamedPath(creationUndoPath, path, "") !== creationUndoPath) setCreationUndo(null);
}

$("dismiss-creation-undo").onclick = () => {
    setCreationUndo(null);
    $("conversation-prompt").focus();
};

async function resolveCreation(accept) {
    if (!creationReviewId || mutating) return;
    const id = creationReviewId;
    const dialog = $("creation-review");
    const problem = $("creation-error");
    const epoch = viewEpoch;
    mutating = true;
    $("creation-accept").disabled = $("creation-reject").disabled = true;
    problem.textContent = "";
    let result;
    try {
        result = await invoke("resolve_agent_creation", {id, accept});
    } catch (error) {
        problem.textContent = String(error);
        problem.focus();
        return;
    } finally {
        mutating = false;
        $("creation-accept").disabled = $("creation-reject").disabled = false;
    }
    if (epoch !== viewEpoch) return;
    creationReviewId = null;
    dialog.close();
    $("creation-text").textContent = "";
    if (!result) {
        status("File proposal rejected.");
        $("conversation-prompt").focus();
        return;
    }
    const {path, warning} = result;
    status(warning ?? `Created ${shownPath(path)}.`);
    setCreationUndo(path);
    for (const parent of ancestorFolders(path)) expanded.add(parent);
    await reloadTree().catch(report);
    if (epoch === viewEpoch) await open(path, "markdown").catch(report);
}

$("creation-accept").onclick = () => resolveCreation(true).catch(report);
$("creation-reject").onclick = () => resolveCreation(false).catch(report);
$("creation-review").oncancel = event => {
    event.preventDefault();
    resolveCreation(false).catch(report);
};

function showChangesetStatus(result) {
    changesetStatus = result;
    $("changeset-actions").hidden = !result;
    $("changeset-undo").hidden = !result?.can_undo;
    $("changeset-retry").hidden = !result?.conflict;
    $("changeset-keep").hidden = !result?.conflict;
    $("changeset-status").textContent = result?.conflict ?? "";
}

function changesetBlocked(paths) {
    const roots = branches.get("") ?? [];
    return paths.some(path => reviewTarget(path, fileViews(), roots).blocked);
}

async function recoverChangeset(retrying = false) {
    const epoch = viewEpoch;
    if (retrying && (choosing || mutating || changesetBlocked(changesetStatus.paths))) {
        return status("Save or close open changes before recovering this changeset.");
    }
    const result = await invoke("recover_workspace_changeset", {retry: retrying});
    if (epoch !== viewEpoch) return;
    showChangesetStatus(result);
    if (result?.conflict) status("The workspace has an interrupted changeset.");
    if (retrying && !result?.conflict) await reloadTree();
    return result;
}

function updateChangesetPreview() {
    const file = changesetReview?.files[Number($("changeset-file").value)];
    $("changeset-before-title").textContent = file?.before == null ? "New file" : "Before";
    const before = file?.before?.match(/[^\n]*\n|[^\n]+$/g) ?? [];
    const after = file?.after?.match(/[^\n]*\n|[^\n]+$/g) ?? [];
    let start = 0;
    let end = 0;
    while (start < before.length && start < after.length && before[start] === after[start]) start++;
    while (end < before.length - start && end < after.length - start &&
        before[before.length - 1 - end] === after[after.length - 1 - end]) end++;
    for (const [id, tag, lines] of [["changeset-before", "del", before], ["changeset-after", "ins", after]]) {
        const marked = document.createElement(tag);
        const boundary = lines.length - end;
        marked.textContent = lines.slice(start, boundary).join("");
        $(id).replaceChildren(lines.slice(0, start).join(""), marked, lines.slice(boundary).join(""));
    }
}

function showChangesetReview(group) {
    if (choosing || mutating || document.querySelector("dialog[open]")) {
        throw new Error("Close the open dialog before reviewing this changeset.");
    }
    changesetReview = group;
    $("changeset-file").replaceChildren(...group.files.map((file, index) => {
        const option = document.createElement("option");
        option.value = String(index);
        option.textContent = shownPath(file.path);
        return option;
    }));
    $("changeset-error").textContent = "";
    updateChangesetPreview();
    $("changeset-review").showModal();
}

async function resolveChangeset(accept) {
    if (!changesetReview || mutating || choosing) return;
    const group = changesetReview;
    const paths = group.files.map(file => file.path);
    const problem = $("changeset-error");
    if (accept && changesetBlocked(paths)) {
        problem.textContent = "Save open drafts and finish active file reviews before accepting.";
        return;
    }
    mutating = true;
    $("changeset-accept").disabled = $("changeset-reject").disabled = true;
    let result;
    try {
        result = await invoke("resolve_agent_changeset", {id: group.id, accept});
    } catch (error) {
        problem.textContent = String(error);
        if (accept) {
            const recovery = await recoverChangeset().catch(report);
            if (recovery?.id === group.id && recovery.conflict) {
                changesetReview = null;
                $("changeset-review").close();
                $("changeset-file").replaceChildren();
                updateChangesetPreview();
            }
        }
        return;
    } finally {
        mutating = false;
        $("changeset-accept").disabled = $("changeset-reject").disabled = false;
    }
    changesetReview = null;
    $("changeset-review").close();
    $("changeset-file").replaceChildren();
    updateChangesetPreview();
    if (result) {
        showChangesetStatus(result);
        for (const path of paths) for (const parent of ancestorFolders(path)) expanded.add(parent);
        await reloadTree();
        await refresh();
    }
    status(result ? "Changeset accepted." : "Changeset rejected.");
}

$("changeset-file").onchange = updateChangesetPreview;
$("changeset-accept").onclick = () => resolveChangeset(true).catch(report);
$("changeset-reject").onclick = () => resolveChangeset(false).catch(report);
$("changeset-review").oncancel = event => {
    event.preventDefault();
    resolveChangeset(false).catch(report);
};
$("changeset-retry").onclick = () => recoverChangeset(true).catch(report);
$("changeset-keep").onclick = async () => {
    const result = changesetStatus;
    if (!result?.conflict || choosing || mutating) return;
    if (!window.confirm("Stop recovering this changeset and keep the files as they are?")) return;
    await invoke("keep_interrupted_changeset", {id: result.id});
    showChangesetStatus(null);
    await reloadTree();
    status("Stopped changeset recovery. Current files were kept.");
};
$("changeset-undo").onclick = async () => {
    const result = changesetStatus;
    if (!result?.can_undo || choosing || mutating || changesetBlocked(result.paths)) {
        return status("Save open drafts and finish file reviews before undoing the changeset.");
    }
    if (!window.confirm("Undo all changes in the accepted changeset?")) return;
    mutating = true;
    try {
        await invoke("undo_workspace_changeset", {id: result.id});
        showChangesetStatus(null);
    } catch (error) {
        return report(error);
    } finally {
        mutating = false;
    }
    for (const path of result.created_paths) {
        for (const opened of affectedTabs(path)) await closeTab(documents.get(opened));
    }
    await reloadTree().catch(report);
    await refresh().catch(report);
    status("Changeset undone.");
};
$("undo-created-file").onclick = async () => {
    const path = creationUndoPath;
    if (!path || mutating || choosing) return;
    const item = documents.get(path);
    if (item && (hasChanges(item) || item.saving || item.recovered != null || item.review)) {
        status("Finish any edits or review before undoing file creation.");
        return;
    }
    const wasActive = item && active === item;
    if (item) closeTab(item);
    mutating = true;
    let result;
    try {
        result = await invoke("undo_agent_creation", {path});
    } catch (error) {
        report(error);
    } finally {
        mutating = false;
    }
    if (!result) {
        if (wasActive) await open(path, "markdown").catch(report);
        return;
    }
    setCreationUndo(null);
    status(result.warning ?? `Moved ${shownPath(path)} to Trash.`);
    await reloadTree().catch(report);
    if (!active) $("conversation-prompt").focus();
};

function addSelectionToChat() {
    const item = active, view = editor;
    if (!item || !view || view.state.selection.main.empty || !isMarkdown(item.path)) return false;
    const selection = view.state.selection.main;
    const {from, to} = selection;
    const feedback = (message, action) => {
        status(message);
        markdownUI.chatFeedback(selection, message, action);
        return true;
    };
    if (item.review || item.reviewBusy) return feedback("Finish the document review before attaching a selection.");
    if (item.saving) return feedback("Wait for the save to finish, then add the selection again.");
    const chatId = resetConversation.activeChatId();
    if (chatId === null) return feedback("Open a chat before attaching the selection.");
    if (hasChanges(item)) {
        const doc = view.state.doc;
        return feedback("Save the document to attach this selection.", async () => {
            const current = () => {
                const range = view.state.selection.main;
                return active === item && editor === view && view.state.doc === doc && range.from === from && range.to === to;
            };
            if (!current()) return;
            try {
                await save(item.base, item);
            } catch (error) {
                if (current()) feedback(String(error));
                return;
            }
            if (!current()) return;
            if (hasChanges(item)) {
                if (item.conflict) feedback("Resolve the disk conflict before attaching the selection.");
                else feedback("Save the document, then add the selection again.");
                return;
            }
            if (resetConversation.activeChatId() !== chatId) {
                feedback("Return to the original chat to attach the saved selection.");
                return;
            }
            addSelectionToChat();
        });
    }
    let excerpt;
    try {
        excerpt = sourceExcerpt(item.text, from, to);
    } catch (error) {
        return feedback(error.message);
    }
    if (new TextEncoder().encode(excerpt).length > 48 * 1024) {
        return feedback("This selection exceeds 48 KiB. Select a smaller passage.");
    }
    const prompt = $("conversation-prompt");
    prompt.dismissQuery?.();
    // Release the native Preview selection before the composer adds its widget.
    view.dispatch({selection: {anchor: selection.head}});
    const error = prompt.attachSelection({
        name: filename(item.path), path: item.path, base: item.base.revision,
        editorFrom: from, editorTo: to, excerpt, editorExcerpt: view.state.sliceDoc(from, to),
        label: shownPath(item.path),
    });
    if (error) return feedback(error === "The composer is locked."
        ? "The chat composer is busy or unavailable. Open an available chat and try again."
        : error);
    status("Added the selection to chat.");
    return true;
}

function showSavedPassage(item, selection) {
    // Restore the source DOM before selecting exact bytes across replaced Markdown widgets.
    if (usePreview(item)) configureMarkdownMode(item, "source");
    editor.dispatch({selection, effects: EditorView.scrollIntoView(selection.anchor, {y: "center"})});
    editor.focus();
}

async function revealAttachedSelection(pill) {
    const epoch = viewEpoch;
    const prompt = $("conversation-prompt");
    const current = () => epoch === viewEpoch && prompt.hasSelection(pill.id);
    const stale = message => {
        if (!current()) return;
        status(message);
        prompt.markSelectionStale(pill.id);
    };
    let item = documents.get(pill.path);
    if (!item) {
        try {
            item = await open(pill.path, "markdown");
        } catch (error) {
            stale("The attached file is unavailable. Remove the selection or attach it again.");
            return;
        }
        if (!current()) return;
        if (!item || item.path !== pill.path) {
            stale("The attached file is unavailable. Remove the selection or attach it again.");
            return;
        }
    }
    if (hasChanges(item) || item.base?.revision !== pill.base) {
        stale("The attached selection no longer matches the saved file. Remove it or attach the current revision.");
        return;
    }
    if (active !== item) display(item);
    const view = editor;
    if (!view || view.state.sliceDoc(pill.editorFrom, pill.editorTo) !== pill.editorExcerpt) {
        stale("The attached selection no longer matches the saved file. Remove it or attach the current revision.");
        return;
    }
    showSavedPassage(item, {anchor: pill.editorFrom, head: pill.editorTo});
}

async function revealAttachment(pill) {
    try {
        if (pill.kind === "selection") {
            await revealAttachedSelection(pill);
        } else if (pill.kind === "folder") {
            folder = pill.path;
            for (const parent of ancestorFolders(folder)) expanded.add(parent);
            expanded.add(folder);
            await reloadTree();
            setTreeFocus(folder, true);
        } else {
            await open(pill.path, isMarkdown(pill.path) ? "markdown" : "reference");
        }
    } catch (error) {
        report(error);
    }
}

document.addEventListener("keydown", event => {
    if (event.key === "Escape" && event.target === editor?.contentDOM && citationReturn?.isConnected) {
        event.preventDefault();
        const dialog = citationReturn.closest("dialog");
        if (dialog && !dialog.open) dialog.showModal();
        citationReturn.focus();
        citationReturn = null;
    }
});

const resetConversation = setupConversation({
    async revealCitation({path, evidence}, button) {
        const epoch = viewEpoch;
        try {
            const disk = await invoke("read_document", {path});
            const selection = citationRange(disk, evidence);
            if (epoch !== viewEpoch || !button.isConnected) return;
            const item = documents.get(path) ?? await open(path, isMarkdown(path) ? "markdown" : "reference", false);
            if (epoch !== viewEpoch || !button.isConnected) return;
            if (!item || item.path !== path || item.base.revision !== evidence.revision ||
                hasChanges(item) || item.cellDraft || item.review || item.reviewBusy || item.conflict || item.problem || item.saving || mutating) {
                throw new Error("The cited source has changed or is unavailable.");
            }
            if (active !== item) display(item, false);
            if (!editor || editor.state.doc.toString() !== disk.text.replace(/^\uFEFF/, "").replaceAll("\r\n", "\n")) {
                throw new Error("Open the saved source to view this citation.");
            }
            showSavedPassage(item, selection);
            citationReturn = button;
            status("Showing cited passage. Press Escape to return to the citation.");
        } catch (error) {
            report(error);
            const dialog = button.closest("dialog");
            if (button.isConnected && dialog && !dialog.open) {
                dialog.showModal();
                $("review-status").textContent = String(error);
                button.focus();
            }
        }
    },
    invoke,
    labelForPath: shownPath,
    fullPathFor: path => workspaceFilePath(path, branches.get("") ?? []),
    onEditApproved: dismissCreationUndoFor,
    getFolder: () => folder || null,
    listOpenFiles,
    revealAttachment,
    confirmSelection(attached) {
        if (!attached) return "";
        const item = documents.get(attached.path);
        if (item && (hasChanges(item) || item.base?.revision !== attached.base)) {
            return "The attached selection is stale. Remove it or attach the current revision.";
        }
        return "";
    },
    getActiveDocument() {
        if (!active || !(isMarkdown(active.path) || isSheet(active.path))) return null;
        const {path, base} = active;
        const unavailable = mutating || affectedTabs(path).some(open => {
            const item = documents.get(open);
            return item.text === null || item.readOnly || item.sheetProblem || item.saving || item.problem || item.conflict || item.recovered != null ||
                item.review || item.reviewBusy || hasChanges(item) || item.base.revision !== base.revision;
        });
        return {path, base: unavailable ? null : base.revision};
    },
    getEditTarget(path) {
        const roots = branches.get("") ?? [];
        const views = fileViews();
        if (mutating && (matchingFileViews(path, views, roots).length || affectedTabs(path).length)) return undefined;
        return editTargetSelection(path, views, roots);
    },
    async reviewProposal({kind, id, path, proposal, text, fixture_chat, group, chatId}, {reveal = true} = {}) {
        if (kind === "group") return showChangesetReview(group);
        if (kind === "create") {
            if (choosing || mutating || document.querySelector("dialog[open]")) {
                throw new Error("Close the open dialog before reviewing this proposal.");
            }
            if (documents.has(path)) throw new Error("Close the tab for this path before reviewing the new file.");
            creationReviewId = id;
            $("creation-title").textContent = `Create ${shownPath(path)}`;
            $("creation-title").title = workspaceFilePath(path, branches.get("") ?? []) ?? "";
            $("creation-text").textContent = text;
            $("creation-error").textContent = "";
            $("creation-review").showModal();
            return;
        }
        const epoch = viewEpoch;
        const disk = await invoke("read_document", {path});
        if (epoch !== viewEpoch || disk.revision !== proposal.base_revision) {
            throw new Error("The proposal is stale. Request a new edit against the saved document.");
        }
        const roots = branches.get("") ?? [];
        const savedTarget = "Save the edit target and finish its cell edit or open proposal before reviewing this change.";
        if (reviewTarget(path, fileViews(), roots).blocked) throw new Error(savedTarget);
        if (mutating && (matchingFileViews(path, fileViews(), roots).length || affectedTabs(path).length)) {
            throw new Error("Wait for the file operation to finish before reviewing this proposal.");
        }
        const item = documents.get(path) ?? (reveal ? await open(path, "markdown") : null);
        if (reviewTarget(path, fileViews(), roots).blocked) throw new Error(savedTarget);
        if (epoch !== viewEpoch || choosing || mutating || (reveal && !item) ||
            (item && (item.path !== path || item.base.revision !== proposal.base_revision ||
                !canReview(item) || item.review || item.reviewBusy))) {
            throw new Error("Open the saved revision before reviewing this proposal.");
        }
        if (!proposal.source_reference) return stageDocumentRevision(path, proposal, chatId, item, reveal);
        if (item.kind === "sheet") {
            if (proposal.hunks.length !== 1) throw new Error("Expected one spreadsheet batch.");
            const [hunk] = reviewHunks(item.editorState, item.text, proposal);
            const source = item.text;
            const candidate = source.slice(0,hunk.start) + hunk.edit.replacement + source.slice(hunk.end);
            const summary = await invoke("sheet_review",{source,candidate,path});
            if (epoch !== viewEpoch || documents.get(path) !== item || !canReview(item) ||
                item.base.revision !== proposal.base_revision || item.review || item.reviewBusy) {
                throw new Error("The spreadsheet changed. Review the current revision.");
            }
            item.sheetReview = summary;
        }
        display(item, false);
        clearPdfReviewSource(item);
        item.fixtureReview = fixture_chat === undefined ? null : {operation: proposal.operation_id, chat: fixture_chat};
        item.reviewChat = chatId;
        item.review = proposal;
        if (proposal.source_reference) {
            loadPdfReviewPage(item, chatId, proposal);
        } else {
            updateReviewEditor(item);
        }
        renderTabs();
        renderDetails();
        focusReviewHunk(item);
    },
});

const DEFAULT_PDF_CORRECTION_PROMPT =
    "Correct extraction errors and reading order on this page using the page image. Leave unreadable text unresolved without guessing.";
const pdfCorrectionDialog = $("pdf-correction-dialog");
let pdfDialogState = {item: null, inspection: null, preview: null, previewUrl: null, previewRequest: null, submitting: false};

function clearPdfDialogPreview() {
    pdfDialogState.previewRequest = null;
    pdfDialogState.preview = null;
    if (pdfDialogState.previewUrl) {
        URL.revokeObjectURL(pdfDialogState.previewUrl);
        pdfDialogState.previewUrl = null;
    }
    const image = $("pdf-correction-preview");
    image.removeAttribute("src");
    image.hidden = true;
}

function closePdfCorrectionDialog() {
    clearPdfDialogPreview();
    pdfDialogState.item = null;
    pdfDialogState.inspection = null;
    pdfDialogState.submitting = false;
    if (pdfCorrectionDialog?.open) pdfCorrectionDialog.close();
}

function pdfCorrectionProblem(item, inspection, state) {
    if (!inspection?.valid) {
        return inspection?.error || "This PDF derivative bundle is incomplete or cannot be verified.";
    }
    if (!item || hasChanges(item) || item.cellDraft || item.conflict || item.recovered != null) {
        return "Save or resolve changes to this document before requesting a PDF page correction.";
    }
    if (item.review || item.reviewBusy || hasTrackedAI(item)) {
        return "Finish or dismiss the open proposal before requesting a PDF page correction.";
    }
    if (state.provider !== "codex") {
        return "Select Codex in the chat pane to request a PDF page correction.";
    }
    if (state.fixture) {
        return "Reviewed PDF page correction is unavailable in synthetic fixture mode.";
    }
    if (!state.connected) {
        return "Connect your ChatGPT account in the chat pane before requesting a PDF page correction.";
    }
    if (!state.activeChat) {
        return "Open a chat in the Details pane before requesting a PDF page correction.";
    }
    if (state.busy) {
        return "Finish or cancel the active chat turn first.";
    }
    if (!state.imageSupported) {
        return "The selected Codex model does not support image input. Choose an image-capable Codex model in Model settings and try again.";
    }
    return "";
}

function updatePdfPageNote() {
    const pageNumber = Number($("pdf-correction-page").value);
    const info = pdfDialogState.inspection?.pages?.find(entry => entry.page === pageNumber);
    const note = $("pdf-correction-page-note");
    if (info?.warning) {
        note.textContent = info.warning;
        note.hidden = false;
    } else if (info?.unreadable) {
        note.textContent = "This page was flagged as unreadable during offline extraction.";
        note.hidden = false;
    } else {
        note.textContent = "";
        note.hidden = true;
    }
}

async function renderPdfDialogPreview() {
    clearPdfDialogPreview();
    renderPdfDialogControls();
    const {item, inspection} = pdfDialogState;
    const statusNode = $("pdf-correction-preview-status");
    const page = Number($("pdf-correction-page").value);
    if (!item || !inspection?.valid || !Number.isInteger(page) || page < 1) {
        statusNode.textContent = "";
        return;
    }
    const request = pdfDialogState.previewRequest = {path: item.path, base: item.base.revision, page};
    statusNode.textContent = `Rendering page ${page}…`;
    try {
        const rendered = await invoke("render_pdf_page_preview", request);
        if (pdfDialogState.previewRequest !== request || !pdfCorrectionDialog.open) return;
        if (rendered.base_revision !== request.base || rendered.page !== request.page ||
            rendered.source_path !== inspection.source_path || rendered.source_sha256 !== inspection.source_sha256) {
            throw new Error("The PDF source changed. Reopen the correction dialog to refresh the preview.");
        }
        const url = bytesToBlobUrl(rendered.bytes, rendered.mime || "image/png");
        pdfDialogState.previewUrl = url;
        const image = $("pdf-correction-preview");
        image.src = url;
        image.alt = `Rendered PDF page ${rendered.page} from ${rendered.source_label}`;
        await image.decode();
        if (pdfDialogState.previewRequest !== request || !pdfCorrectionDialog.open) return;
        image.hidden = false;
        pdfDialogState.preview = {...request, sourcePath: rendered.source_path, sourceSha256: rendered.source_sha256};
        statusNode.textContent = `Page ${rendered.page} (${rendered.width} × ${rendered.height} px)`;
    } catch (error) {
        if (pdfDialogState.previewRequest !== request) return;
        clearPdfDialogPreview();
        statusNode.textContent = `Could not render page preview: ${error}`;
    } finally {
        if (pdfCorrectionDialog.open) renderPdfDialogControls();
    }
}

function currentPdfPreview() {
    const {item, preview} = pdfDialogState;
    if (item && preview && active === item && documents.get(preview.path) === item &&
        item.path === preview.path && item.base.revision === preview.base &&
        Number($("pdf-correction-page").value) === preview.page) return preview;
    return null;
}

function renderPdfDialogControls() {
    const {item, inspection, submitting} = pdfDialogState;
    const conv = resetConversation.getPdfCorrectionState();
    const problem = pdfCorrectionProblem(item, inspection, conv);
    const problemNode = $("pdf-correction-problem");
    problemNode.textContent = problem;
    problemNode.hidden = !problem;
    const sourceNode = $("pdf-correction-source");
    sourceNode.textContent = inspection?.source_label
        ? `Preserved PDF: ${inspection.source_label} · Derivative: ${shownPath(item.path)}`
        : `Derivative: ${item ? shownPath(item.path) : ""}`;
    $("pdf-correction-destination").textContent =
        `Only the selected page image and its extracted Markdown body will be sent to ${conv.destination} (Codex · ${conv.modelName}). No other pages or workspace files are included.`;
    $("pdf-correction-page").disabled = !inspection?.valid || submitting;
    $("pdf-correction-prompt").disabled = Boolean(problem) || submitting;
    $("pdf-correction-submit").disabled = Boolean(problem) || submitting || !currentPdfPreview();
    updatePdfPageNote();
}

async function openPdfCorrectionDialog() {
    const item = active;
    if (choosing || mutating || !item || !canPreview(item) || document.querySelector("dialog[open]")) return;
    const inspection = (await loadPdfInspection(item)) ?? item.pdfInspection;
    if (!inspection?.recognized) {
        status("This document is not linked to a preserved PDF import bundle.");
        return;
    }
    await resetConversation.ensureCodexModels().catch(() => {});
    if (active !== item) return;
    pdfDialogState.item = item;
    pdfDialogState.inspection = inspection;
    pdfDialogState.submitting = false;
    $("pdf-correction-error").textContent = "";
    $("pdf-correction-error").hidden = true;
    const select = $("pdf-correction-page");
    const pages = inspection.pages ?? [];
    select.replaceChildren(...pages.map(entry => {
        const option = document.createElement("option");
        option.value = String(entry.page);
        const flag = entry.unreadable ? " · Unreadable" : entry.flagged ? " · Flagged" : "";
        option.textContent = `Page ${entry.page}${flag}`;
        return option;
    }));
    const preferred = pages.find(entry => entry.flagged || entry.unreadable) ?? pages[0];
    if (preferred) select.value = String(preferred.page);
    if (!$("pdf-correction-prompt").value.trim()) {
        $("pdf-correction-prompt").value = DEFAULT_PDF_CORRECTION_PROMPT;
    }
    renderPdfDialogControls();
    pdfCorrectionDialog.showModal();
    if (inspection.valid && preferred) {
        renderPdfDialogPreview().catch(() => {});
    } else {
        $("pdf-correction-preview-status").textContent = "";
    }
}

$("pdf-correct-open").onclick = () => { openPdfCorrectionDialog().catch(report); };
$("pdf-correction-page").onchange = () => {
    updatePdfPageNote();
    renderPdfDialogPreview().catch(() => {});
};
$("pdf-correction-cancel").onclick = () => { closePdfCorrectionDialog(); };
pdfCorrectionDialog.addEventListener("close", () => { clearPdfDialogPreview(); });
$("pdf-correction-form").onsubmit = async event => {
    event.preventDefault();
    const {item, inspection, submitting} = pdfDialogState;
    if (submitting || !item || !inspection?.valid) return;
    const conv = resetConversation.getPdfCorrectionState();
    const problem = pdfCorrectionProblem(item, inspection, conv);
    if (problem) {
        renderPdfDialogControls();
        return;
    }
    const preview = currentPdfPreview();
    if (!preview) {
        renderPdfDialogControls();
        return;
    }
    const prompt = $("pdf-correction-prompt").value.trim();
    if (!prompt) {
        $("pdf-correction-error").textContent = "Enter an instruction for this page.";
        $("pdf-correction-error").hidden = false;
        return;
    }
    $("pdf-correction-error").textContent = "";
    $("pdf-correction-error").hidden = true;
    pdfDialogState.submitting = true;
    renderPdfDialogControls();
    try {
        closePdfCorrectionDialog();
        await resetConversation.requestPdfCorrection({...preview, prompt});
    } catch (error) {
        status(String(error));
    }
};
const panes = setupPanes();
await loadWorkspaceState().catch(report);
async function watch() {
    await refresh().catch(report);
    setTimeout(watch, 1500);
}
setTimeout(watch, 1500);
