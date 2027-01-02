import {isPng} from "./explorer.mjs";
import {futureSheet} from "./sheet.mjs";

export const dirty = document => document.base.text !== null && document.text !== document.base.text;
export const editedCell = item => item.cellDraft && item.cellDraft.value !== item.cellDraft.original;
export const hasChanges = item => dirty(item) || editedCell(item);

export function setBase(item, base) {
    item.base = base;
    item.text = base.text;
    item.editorState = null;
    item.cellDraft = null;
    item.review = null;
    item.sheetReview = null;
    item.pendingAI = null;
    item.aiRanges = null;
    item.reviewPreimage = null;
    const text = base.text ?? "";
    const unsupported = /\r(?!\n)/.test(text) ||
        (/\r\n/.test(text) && /(?<!\r)\n/.test(text));
    const future = item.kind === "sheet" && futureSheet(text);
    item.sheetProblem = null;
    item.sheetMode = future || unsupported ? "source" : item.sheetMode;
    const editable = item.kind === "markdown" || item.kind === "sheet";
    item.readOnly = !editable || base.text === null || unsupported || future;
    item.problem = future ? "Unsupported spreadsheet version. Source is read-only." :
        isPng(item.path) ? null : editable && unsupported ?
        "Mixed or standalone CR line endings. This file is read only." : base.reason;
}

export function canRecoverDraft(item) {
    return item?.recovered != null && item.text !== item.recovered && !item.readOnly &&
        !item.saving && !item.review && !item.reviewBusy && !hasChanges(item);
}

export function recoverDraft(item) {
    if (!canRecoverDraft(item)) return false;
    item.cellDraft = null;
    item.text = item.recovered;
    item.editorState = null;
    return true;
}

// Share one read and one tab installation per path in the current workspace.
// A late read must never replace a live editor or revive a closed workspace.
export function createTabOpener({documents, epoch, available, prepare, opened, display}) {
    const pending = new Map();
    return async function openTab(path, kind, focus) {
        const existing = documents.get(path);
        if (existing) {
            display(existing, focus);
            return existing;
        }
        const generation = epoch();
        const loading = pending.get(path);
        if (loading?.generation === generation) {
            loading.focus ||= focus;
            return loading.promise;
        }

        const current = () => generation === epoch() && available();
        const request = {generation, focus};
        pending.set(path, request);
        request.promise = (async () => {
            try {
                const item = await prepare(path, kind, current);
                if (!item || !current()) return;
                const tab = documents.get(path) ?? item;
                if (tab === item) {
                    documents.set(path, tab);
                    opened(tab);
                }
                display(tab, request.focus);
                return tab;
            } finally {
                if (pending.get(path) === request) pending.delete(path);
            }
        })();
        return request.promise;
    };
}
