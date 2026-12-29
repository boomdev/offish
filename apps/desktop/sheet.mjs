import {isSaveShortcut} from "./save-shortcut.mjs";
import {literalSearch} from "./file-find.mjs";
import {sheetLinkNamePrompt, sheetStyleTools} from "./sheet-tools.mjs";

export const isSheet = path => /\.sheet$/i.test(path);
export function sheetVersion(source) {
    const versions = /^(?:"version"|version) *: *(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?) *\r?$/gm;
    for (const [, version] of source.matchAll(versions)) return Number(version);
    return null;
}
export function futureSheet(source) {
    const versions = /^(?:"version"|version) *: *(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?) *\r?$/gm;
    for (const [, version] of source.matchAll(versions)) {
        const n = Number(version);
        if (n !== 1 && n !== 2) return true;
    }
    return false;
}
const MAX_COLUMN = 16384, MAX_ROW = 1048576;
const defaultWidth = 114, defaultHeight = 28, gutter = 68;
export function columnName(n) {
    let name = "";
    for (; n > 0; n = Math.floor((n - 1) / 26)) name = String.fromCharCode(65 + (n - 1) % 26) + name;
    return name;
}
export function coordinates(address) {
    const parts = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(address.trim().toUpperCase());
    if (!parts) return null;
    const c = [...parts[1]].reduce((n, ch) => 26 * n + ch.charCodeAt(0) - 64, 0);
    const r = Number(parts[2]);
    return c <= MAX_COLUMN && r <= MAX_ROW ? [c, r] : null;
}
export function rangeLabel(anchor, end) {
    const a = columnName(anchor[0]) + anchor[1], b = columnName(end[0]) + end[1];
    return a === b ? a : `${columnName(Math.min(anchor[0], end[0]))}${Math.min(anchor[1], end[1])}:${columnName(Math.max(anchor[0], end[0]))}${Math.max(anchor[1], end[1])}`;
}
export function normalizeRange(anchor, end) {
    return {
        left: Math.min(anchor[0], end[0]),
        top: Math.min(anchor[1], end[1]),
        right: Math.max(anchor[0], end[0]),
        bottom: Math.max(anchor[1], end[1]),
    };
}
export function parseTsv(text) {
    const rows = [];
    let row = [], field = "", quoted = false;
    for (let i = 0; i < text.length; i++) {
        const ch = text[i];
        if (quoted) {
            if (ch === '"' && text[i + 1] === '"') { field += '"'; i++; }
            else if (ch === '"') quoted = false;
            else field += ch;
        } else if (ch === '"') quoted = true;
        else if (ch === "\t") { row.push(field); field = ""; }
        else if (ch === "\n") { row.push(field); rows.push(row); row = []; field = ""; }
        else if (ch !== "\r") field += ch;
    }
    if (field || row.length) { row.push(field); rows.push(row); }
    return rows;
}
export function fillSeries(values) {
    if (values.length >= 2 && values.every(v => v !== "" && Number.isFinite(Number(v)))) {
        const step = Number(values[1]) - Number(values[0]);
        if (values.every((v, i) => i === 0 || Number(v) - Number(values[i - 1]) === step)) {
            return {kind: "number", start: Number(values[0]), step};
        }
    }
    const iso = /^\d{4}-\d{2}-\d{2}$/;
    if (values.length >= 2 && values.every(v => iso.test(v))) {
        const days = values.map(v => Date.parse(v + "T00:00:00Z") / 86400000);
        const step = days[1] - days[0];
        return {kind: "date", start: days[0], step};
    }
    return {kind: "repeat"};
}
export function formulaTokens(formula) {
    const tokens = [];
    const re = /'(?:[^']|'')+'!\$?[A-Z]{1,3}\$?[1-9]\d{0,6}(?::\$?[A-Z]{1,3}\$?[1-9]\d{0,6})?|\$?[A-Z]{1,3}\$?[1-9]\d{0,6}(?::\$?[A-Z]{1,3}\$?[1-9]\d{0,6})?|[A-Za-z_][A-Za-z0-9_.]*/g;
    for (const match of formula.matchAll(re)) tokens.push({text: match[0], start: match.index, end: match.index + match[0].length});
    return tokens;
}
export function mergeBox(merges, x, y) {
    return merges.find(([l, t, r, b]) => x >= l && x <= r && y >= t && y <= b) ?? null;
}
export function columnIndex(key) {
    if (typeof key === "number") return Number.isInteger(key) && key >= 1 && key <= MAX_COLUMN ? key : 0;
    const text = String(key ?? "").trim();
    if (/^[1-9]\d{0,4}$/.test(text)) {
        const column = Number(text);
        return column <= MAX_COLUMN ? column : 0;
    }
    if (/^[A-Za-z]{1,3}$/.test(text)) {
        const column = [...text.toUpperCase()].reduce((n, ch) => 26 * n + ch.charCodeAt(0) - 64, 0);
        return column <= MAX_COLUMN ? column : 0;
    }
    return 0;
}
export function sparseColumns(widths) {
    const next = {};
    for (const [key, size] of Object.entries(widths ?? {})) {
        const column = columnIndex(key);
        const value = Number(size);
        if (column && Number.isFinite(value)) next[column] = value;
    }
    return next;
}
export function parseNameRange(text) {
    const parts = String(text ?? "").trim().toUpperCase().split(":");
    if (parts.length < 1 || parts.length > 2) return null;
    const start = coordinates(parts[0]);
    const end = coordinates(parts[1] ?? parts[0]);
    return start && end ? rangeLabel(start, end) : null;
}
export function sheetReplyStillBound(guard) {
    return typeof guard !== "function" || Boolean(guard());
}
export function acceptSheetOperationReply({guard, item, current, source, copyOnly = false} = {}) {
    if (!sheetReplyStillBound(guard)) return "canceled";
    if (current !== item || item.text !== source) return "changed";
    if (!copyOnly && (item.review || item.reviewBusy)) return "review";
    return "ok";
}
export function formulaErrorStatus(cell) {
    const files = [...String(cell?.input ?? "").matchAll(/'((?:[^']|'')+)'!/g)].map(match => match[1].replaceAll("''", "'"));
    if (cell?.value === "#REF!" && files.length) {
        return `Formula error · #REF! · ${files.join(", ")} · Paths are relative to the workspace root`;
    }
    return "Formula error · " + (cell?.value ?? "") + " · Press F2 to edit";
}

function ensureNamesDialog() {
    const existing = document.getElementById?.("sheet-names-dialog");
    if (!existing) throw new Error("The named-range dialog is missing.");
    return existing;
}

function element(tag, parent, cls, text = "") {
    const el = document.createElement(tag);
    el.className = cls;
    el.textContent = text;
    parent.append(el);
    return el;
}

export function headerTarget(headerSel, clicked) {
    if (clicked && headerSel && headerSel.axis === clicked.axis) {
        const start = Math.min(headerSel.start, headerSel.end);
        const end = Math.max(headerSel.start, headerSel.end);
        if (clicked.index >= start && clicked.index <= end) return {axis: headerSel.axis, start, end, count: end - start + 1};
    }
    if (clicked) return {axis: clicked.axis, start: clicked.index, end: clicked.index, count: 1};
    return null;
}
export function sheetGrid(parent, item, {commit, cancel, changed, save, history, report, operate, clipboardWrite, clipboardRead, formulaScan}) {
    const panel = element("div", parent, "sheet-panel");
    const bar = element("div", panel, "sheet-bar");
    const name = element("input", bar, "sheet-name");
    name.ariaLabel = "Name box";
    name.spellcheck = false;
    const namesButton = element("button", bar, "sheet-names-button", "Names");
    namesButton.type = "button";
    namesButton.ariaLabel = "Named ranges";
    element("span", bar, "sheet-fx", "ƒx");
    const input = element("textarea", bar, "sheet-input");
    input.rows = 1;
    input.spellcheck = false;
    input.ariaLabel = "Formula or value";
    input.placeholder = "Enter a value or start a formula with =";
    const styleTools = sheetStyleTools(bar, selectedStyles, style => run({type: "style", range: selection(), style}));
    const linkPrompt = sheetLinkNamePrompt(bar);
    const grid = element("div", panel, "sheet-scroll");
    grid.tabIndex = 0;
    grid.setAttribute("role", "grid");
    grid.ariaLabel = "Spreadsheet";
    const canvas = element("div", grid, "sheet-canvas");
    const menu = element("div", panel, "sheet-menu");
    menu.hidden = true;
    menu.setAttribute("role", "menu");
    const foot = element("div", panel, "sheet-foot");
    foot.setAttribute("role", "status");
    let [col, row] = item.sheetSelection ?? [1, 1];
    let anchor = item.sheetAnchor ?? [col, row];
    let cells = new Map(), merges = [], busy = false, calculating = false, readOnly = false;
    let columns = 26, rows = 100, names = [], rowHeights = {}, columnWidths = {};
    let reviewDirect = new Set(), reviewRecalculated = new Set();
    let reviewStyles = new Map();
    let findHighlights = new Set(), currentFind = null;
    let selecting = false, filling = false, fillTarget = null, fillAxis = null, resizing = null, pick = null;
    let headerSel = null, pickDrag = null, scanTicket = 0;
    let lastScan = null;
    let formulaStatus = null, previousStatus = "";
    const address = () => {
        const merge = mergeBox(merges, col, row);
        return merge ? columnName(merge[0]) + merge[1] : columnName(col) + row;
    };
    const value = () => cells.get(address())?.input ?? "";
    const axisBounds = () => {
        if (!headerSel) return null;
        const start = Math.min(headerSel.start, headerSel.end);
        const end = Math.max(headerSel.start, headerSel.end);
        return headerSel.axis === "row"
            ? {left: 1, top: start, right: MAX_COLUMN, bottom: end}
            : {left: start, top: 1, right: end, bottom: MAX_ROW};
    };
    const selection = () => {
        const box = bounds();
        return rangeLabel([box.left, box.top], [box.right, box.bottom]);
    };
    const selectionDisplay = () => {
        const range = selection();
        const merge = mergeBox(merges, col, row);
        const exactMerge = merge && range === rangeLabel(merge.slice(0, 2), merge.slice(2));
        const named = names.find(entry => entry.range === range)
            ?? (exactMerge && names.find(entry => entry.range === address()));
        return named ? `${named.name} (${named.range})` : range;
    };
    const bounds = () => axisBounds() ?? expandMerges(anchor, [col, row]);
    function selectedStyles() {
        const {left, top, right, bottom} = bounds();
        const styles = new Map();
        const bounded = (right - left + 1) * (bottom - top + 1) <= 4096;
        if (bounded) for (let y = top; y <= bottom; y++) {
            for (let x = left; x <= right; x++) {
                const merge = mergeBox(merges, x, y);
                const address = merge ? columnName(merge[0]) + merge[1] : columnName(x) + y;
                styles.set(address, reviewStyles.get(address)?.style ?? cells.get(address)?.style);
            }
        }
        return {styles: [...styles.values()], bounded, editable: bounded && !busy && !calculating && !readOnly && !item.review && !item.reviewBusy};
    }
    const colWidth = x => Number(columnWidths[x] ?? defaultWidth);
    const rowHeight = y => Number(rowHeights[y] ?? defaultHeight);
    const colOffset = x => {
        let left = defaultWidth * (x - 1);
        for (const [key, size] of Object.entries(columnWidths)) {
            const column = columnIndex(key);
            if (column > 0 && column < x) left += Number(size) - defaultWidth;
        }
        return left;
    };
    const rowOffset = y => {
        let top = defaultHeight * (y - 1);
        for (const [key, size] of Object.entries(rowHeights)) {
            const row = Number(key);
            if (row > 0 && row < y) top += Number(size) - defaultHeight;
        }
        return top;
    };
    function hitColumn(offset) {
        let low = 1, high = MAX_COLUMN;
        while (low < high) {
            const mid = Math.ceil((low + high) / 2);
            if (colOffset(mid) <= offset) low = mid;
            else high = mid - 1;
        }
        return low;
    }
    function hitRow(offset) {
        let low = 1, high = MAX_ROW;
        while (low < high) {
            const mid = Math.ceil((low + high) / 2);
            if (rowOffset(mid) <= offset) low = mid;
            else high = mid - 1;
        }
        return low;
    }
    function size() {
        columns = Math.min(MAX_COLUMN, Math.max(columns, col + 5, anchor[0] + 5));
        rows = Math.min(MAX_ROW, Math.max(rows, row + 20, anchor[1] + 20));
        canvas.style.width = (gutter + colOffset(columns + 1)) + "px";
        canvas.style.height = (rowOffset(rows + 1) + defaultHeight) + "px";
        grid.setAttribute("aria-rowcount", rows);
        grid.setAttribute("aria-colcount", columns);
    }
    function expandMerges(nextAnchor, nextEnd) {
        let box = normalizeRange(nextAnchor, nextEnd);
        let changedMerge = true;
        while (changedMerge) {
            changedMerge = false;
            for (const merge of merges) {
                if (box.left <= merge[2] && merge[0] <= box.right && box.top <= merge[3] && merge[1] <= box.bottom) {
                    if (merge[0] < box.left || merge[1] < box.top || merge[2] > box.right || merge[3] > box.bottom) {
                        box = {
                            left: Math.min(box.left, merge[0]),
                            top: Math.min(box.top, merge[1]),
                            right: Math.max(box.right, merge[2]),
                            bottom: Math.max(box.bottom, merge[3]),
                        };
                        changedMerge = true;
                    }
                }
            }
        }
        return box;
    }
    function draw() {
        const {scrollLeft: left, scrollTop: top, clientWidth: w, clientHeight: h} = grid;
        const x0 = hitColumn(left), y0 = hitRow(top);
        const x1 = Math.min(columns, hitColumn(left + w) + 1);
        const y1 = Math.min(rows, hitRow(top + h) + 1);
        const box = bounds();
        const fragment = document.createDocumentFragment();
        function place(host, x, y, role, text, spanX = 1, spanY = 1) {
            const node = element("div", host, role, text);
            node.setAttribute("role", role);
            node.style.left = (x ? gutter + colOffset(x) : left) + "px";
            node.style.top = (y ? rowOffset(y) + defaultHeight : top) + "px";
            node.style.width = (x ? colOffset(x + spanX) - colOffset(x) : gutter) + "px";
            node.style.height = (y ? rowOffset(y + spanY) - rowOffset(y) : defaultHeight) + "px";
            if (spanX > 1 || spanY > 1) node.setAttribute("aria-rowspan", spanY), node.setAttribute("aria-colspan", spanX);
            return node;
        }
        const headers = element("div", fragment, "sheet-row");
        headers.setAttribute("role", "row");
        for (let x = x0; x <= x1; x++) {
            const header = place(headers, x, 0, "columnheader", columnName(x));
            header.dataset.column = x;
            header.classList.toggle("current", x >= box.left && x <= box.right);
            const boundary = gutter + colOffset(x + 1);
            if (boundary >= left + gutter) {
                const grip = element("div", fragment, "sheet-col-resize");
                grip.style.left = Math.max(left + gutter, boundary - 4) + "px";
                grip.style.top = top + "px";
                grip.style.width = Math.min(8, boundary - left - gutter + 4) + "px";
                grip.style.height = defaultHeight + "px";
                grip.dataset.resize = "column";
                grip.dataset.index = x;
            }
        }
        place(headers, 0, 0, "presentation", "");
        const drawn = new Set();
        for (let y = y0; y <= y1; y++) {
            const line = element("div", fragment, "sheet-row");
            line.setAttribute("role", "row");
            line.setAttribute("aria-rowindex", y);
            const rowHead = place(line, 0, y, "rowheader", y);
            rowHead.dataset.row = y;
            rowHead.classList.toggle("current", y >= box.top && y <= box.bottom);
            const boundary = defaultHeight + rowOffset(y + 1);
            if (boundary >= top + defaultHeight) {
                const grip = element("div", fragment, "sheet-row-resize");
                grip.style.left = left + "px";
                grip.style.top = Math.max(top + defaultHeight, boundary - 4) + "px";
                grip.style.width = gutter + "px";
                grip.style.height = Math.min(8, boundary - top - defaultHeight + 4) + "px";
                grip.dataset.resize = "row";
                grip.dataset.index = y;
            }
            for (let x = x0; x <= x1; x++) {
                const merge = mergeBox(merges, x, y);
                const ax = merge ? merge[0] : x, ay = merge ? merge[1] : y;
                const addr = columnName(ax) + ay;
                // Render the full merged rectangle once, even if its anchor is off-screen.
                if (drawn.has(addr)) continue;
                drawn.add(addr);
                const cell = cells.get(addr);
                const proposed = reviewStyles.get(addr);
                const display = proposed?.display ?? cell?.value ?? "";
                const spanX = merge ? merge[2] - merge[0] + 1 : 1;
                const spanY = merge ? merge[3] - merge[1] + 1 : 1;
                const node = place(line, ax, ay, "gridcell", display, spanX, spanY);
                node.dataset.address = addr;
                node.id = "sheet-" + addr;
                if (findHighlights.has(addr)) node.classList.add(addr === currentFind ? "sheet-find-current" : "sheet-find-match");
                node.setAttribute("aria-colindex", ax);
                const selected = ax >= box.left && ax <= box.right && ay >= box.top && ay <= box.bottom;
                node.setAttribute("aria-selected", selected);
                node.ariaLabel = addr + " " + (display || "blank") + (merge ? " merged" : "");
                if (cell) {
                    node.dataset.kind = cell.kind;
                    node.title = cell.input;
                    node.classList.toggle("cell-error", cell.error);
                }
                applyStyle(node, proposed?.style ?? cell?.style);
                if (pick?.dependents?.has(addr)) node.classList.add("dependent");
                if (reviewDirect.has(addr)) node.classList.add("review-direct");
                else if (reviewRecalculated.has(addr)) node.classList.add("review-recalculated");
                if (proposed) node.classList.add("review-styled");
                if (fillTarget && ax >= fillTarget.left && ax <= fillTarget.right && ay >= fillTarget.top && ay <= fillTarget.bottom) {
                    node.classList.add("fill-preview");
                }
            }
        }
        function drawOutline(range, className) {
            const rangeLeft = gutter + colOffset(range.left);
            const rangeTop = defaultHeight + rowOffset(range.top);
            const rangeRight = gutter + colOffset(range.right + 1);
            const rangeBottom = defaultHeight + rowOffset(range.bottom + 1);
            const visibleLeft = Math.max(left, rangeLeft);
            const visibleTop = Math.max(top, rangeTop);
            const visibleRight = Math.min(left + w, rangeRight);
            const visibleBottom = Math.min(top + h, rangeBottom);
            if (visibleRight <= visibleLeft || visibleBottom <= visibleTop) return;
            const outline = element("div", fragment, className);
            outline.setAttribute("aria-hidden", "true");
            outline.style.left = visibleLeft + "px";
            outline.style.top = visibleTop + "px";
            outline.style.width = (visibleRight - visibleLeft) + "px";
            outline.style.height = (visibleBottom - visibleTop) + "px";
            if (visibleLeft !== rangeLeft) outline.style.borderLeftWidth = "0";
            if (visibleTop !== rangeTop) outline.style.borderTopWidth = "0";
            if (visibleRight !== rangeRight) outline.style.borderRightWidth = "0";
            if (visibleBottom !== rangeBottom) outline.style.borderBottomWidth = "0";
            if (visibleRight === rangeRight && visibleBottom === rangeBottom) {
                return {right: rangeRight, bottom: rangeBottom};
            }
        }
        for (const range of pick?.ranges ?? []) {
            if (range.file) continue;
            const singleCell = range.left === range.right && range.top === range.bottom;
            const merge = singleCell ? mergeBox(merges, range.left, range.top) : null;
            const visibleRange = merge
                ? {left: merge[0], top: merge[1], right: merge[2], bottom: merge[3]}
                : range;
            drawOutline(visibleRange, "sheet-reference-outline");
        }
        let cutRange = null;
        if (item.sheetCut && targetUnchanged(item.sheetCut)) {
            const [start, end] = item.sheetCut.range.split(":");
            const a = coordinates(start), b = coordinates(end ?? start);
            if (a && b) {
                cutRange = normalizeRange(a, b);
                drawOutline(cutRange, "sheet-cut-outline");
            }
        }
        const cutCoincident = cutRange && cutRange.left === box.left && cutRange.top === box.top
            && cutRange.right === box.right && cutRange.bottom === box.bottom;
        const corner = drawOutline(box, cutCoincident ? "sheet-selection-outline sheet-selection-under-cut" : "sheet-selection-outline");
        if (!headerSel && corner) {
            const handle = element("div", fragment, "sheet-fill");
            handle.style.left = (corner.right - 5) + "px";
            handle.style.top = (corner.bottom - 5) + "px";
            handle.ariaLabel = "Fill handle";
        }
        canvas.replaceChildren(fragment);
    }
    function applyStyle(node, style) {
        if (!style) return;
        if (/^#[0-9A-Fa-f]{6}$/.test(style.background ?? "")) node.style.background = style.background;
        if (/^#[0-9A-Fa-f]{6}$/.test(style.color ?? "")) node.style.color = style.color;
        if (style.bold) node.style.fontWeight = "700";
        if (style.align === "left" || style.align === "center" || style.align === "right") node.style.textAlign = style.align;
        if (Number(style.fontSize) > 0 && Number(style.fontSize) <= 72) node.style.fontSize = style.fontSize + "pt";
    }
    function select(x, y, focus = true, extend = false) {
        const merge = mergeBox(merges, x, y);
        if (merge && !extend) { x = merge[0]; y = merge[1]; }
        col = Math.max(1, Math.min(MAX_COLUMN, x));
        row = Math.max(1, Math.min(MAX_ROW, y));
        if (!extend) { anchor = [col, row]; headerSel = null; }
        const box = bounds();
        if (!extend && merge && !headerSel) {
            anchor = [box.left, box.top];
            col = box.left;
            row = box.top;
        }
        item.sheetSelection = [col, row];
        item.sheetAnchor = anchor;
        name.title = name.value = selectionDisplay();
        input.value = item.cellDraft?.value ?? value();
        grid.setAttribute("aria-activedescendant", "sheet-" + address());
        grid.ariaLabel = `Spreadsheet selection ${selection()}, active cell ${address()}`;
        foot.textContent = selectionStatus();
        requestScan();
        updateFormulaReferences();
        size();
        if (!headerSel) {
            const left = colOffset(col), top = rowOffset(row);
            grid.scrollLeft = Math.min(left, Math.max(grid.scrollLeft, left + colWidth(col) + gutter - grid.clientWidth));
            grid.scrollTop = Math.min(top, Math.max(grid.scrollTop, top + rowHeight(row) + defaultHeight - grid.clientHeight));
        }
        draw();
        styleTools.refresh();
        if (focus) grid.focus({preventScroll: true});
    }
    function selectionStatus() {
        const merge = mergeBox(merges, col, row);
        const cell = cells.get(address());
        return merge && (merge[0] !== col || merge[1] !== row)
            ? "Merged cell · Edit " + columnName(merge[0]) + merge[1]
            : cell?.error ? formulaErrorStatus(cell)
            : cell?.kind === "formula" ? "Formula · " + cell.input + "  →  " + cell.value
            : "F2 to edit  ·  Enter or Tab to commit  ·  Esc to cancel";
    }
    function resolveName(name) {
        const named = names.find(item => item.name.toLowerCase() === name.toLowerCase());
        if (!named) return null;
        const [start, end] = named.range.split(":");
        const a = coordinates(start), b = coordinates(end ?? start);
        if (!a || !b) return null;
        return {left: Math.min(a[0], b[0]), top: Math.min(a[1], b[1]), right: Math.max(a[0], b[0]), bottom: Math.max(a[1], b[1]), label: named.name};
    }
    function rangeFromRef(ref) {
        if (ref.kind === "name") return resolveName(ref.name);
        if (ref.kind === "linkedName") return {file: ref.file, label: `${ref.file}!${ref.name}`};
        const left = ref.left ?? ref.column, right = ref.right ?? ref.column;
        const top = ref.top ?? ref.row, bottom = ref.bottom ?? ref.row;
        if (!left || !top) return null;
        const label = ref.file
            ? `${ref.file}!${columnName(left)}${top}${left === right && top === bottom ? "" : ":" + columnName(right) + bottom}`
            : (left === right && top === bottom ? columnName(left) + top : `${columnName(left)}${top}:${columnName(right)}${bottom}`);
        return {left, top, right, bottom, file: ref.file ?? null, label};
    }
    function covers(range, x, y) {
        return !range.file && x >= range.left && x <= range.right && y >= range.top && y <= range.bottom;
    }
    function requestScan() {
        const ticket = ++scanTicket;
        const formula = input.value;
        if (!formulaScan || !formula.startsWith("=") || document.activeElement !== input) return;
        if (formula === value() || lastScan?.formula === formula) return;
        const owner = address();
        const source = formula;
        formulaScan(source).then(scan => {
            if (ticket !== scanTicket || owner !== address() || document.activeElement !== input || input.value !== source) return;
            lastScan = {formula, refs: scan.refs};
            updateFormulaReferences();
            draw();
        }).catch(() => {});
    }
    function clearFormulaStatus() {
        if (foot.textContent === formulaStatus) foot.textContent = previousStatus;
        formulaStatus = null;
    }
    function updateFormulaReferences() {
        const formula = input.value;
        if (!formula.startsWith("=") || document.activeElement !== input) {
            clearFormulaStatus();
            pick = null;
            return;
        }
        const refs = formula === value()
            ? cells.get(address())?.refs
            : lastScan?.formula === formula ? lastScan.refs : null;
        const ranges = (refs ?? []).map(rangeFromRef).filter(Boolean);
        const dependents = new Set();
        for (const cell of cells.values()) {
            if (cell.kind !== "formula") continue;
            const refs = (cell.refs ?? []).map(rangeFromRef).filter(Boolean);
            if (refs.some(range => covers(range, col, row))) dependents.add(cell.address);
        }
        pick = {ranges, dependents, owner: address()};
        if (!busy && !calculating && !resizing && !pickDrag) {
            if (foot.textContent !== formulaStatus) previousStatus = foot.textContent;
            formulaStatus = `Precedents: ${ranges.map(range => range.label).join(", ") || "none"} · Dependents: ${[...dependents].join(", ") || "none"}`;
            foot.textContent = formulaStatus;
        }
    }
    function type() {
        linkPrompt.close();
        const draft = item.cellDraft ??= {sheet: true, original: value(), source: item.text, address: address()};
        draft.value = input.value;
        changed();
        requestScan();
        updateFormulaReferences();
        draw();
    }
    function begin(replace) {
        if (busy || calculating || readOnly || item.review || item.reviewBusy) return;
        input.focus();
        if (replace !== undefined) { input.value = replace; type(); }
        input.setSelectionRange(input.value.length, input.value.length);
        requestScan();
        updateFormulaReferences();
    }
    function stepFrom(x, y, dx, dy) {
        const merge = mergeBox(merges, x, y);
        if (merge) {
            if (dx > 0) x = merge[2];
            if (dx < 0) x = merge[0];
            if (dy > 0) y = merge[3];
            if (dy < 0) y = merge[1];
        }
        return [x + dx, y + dy];
    }
    async function move(x, y, extend = false) {
        if (busy || calculating) return;
        busy = true;
        input.readOnly = true;
        try {
            await commit();
            if (panel.isConnected) select(x, y, true, extend);
        } catch (error) {
            report(error);
            foot.textContent = String(error);
            input.focus();
        } finally {
            busy = false;
            input.readOnly = calculating || readOnly;
            styleTools.refresh();
        }
    }
    async function run(operation, guard) {
        if (busy || calculating || readOnly || item.review || item.reviewBusy) return false;
        busy = true;
        const source = item.text;
        const path = item.path;
        const updating = "Updating spreadsheet…";
        const previousStatus = foot.textContent;
        try {
            const committed = await commit();
            if (!panel.isConnected || item.path !== path || item.text !== (committed?.source ?? source)) return false;
            if (guard && !guard()) return false;
            foot.textContent = updating;
            return (await operate(operation, false, guard)) !== undefined;
        } catch (error) {
            report(error);
            foot.textContent = String(error);
            return false;
        } finally {
            if (foot.textContent === updating) foot.textContent = previousStatus;
            busy = false;
            styleTools.refresh();
        }
    }
    function captureTarget() {
        const box = bounds();
        return {
            path: item.path,
            source: item.text,
            revision: item.base?.revision,
            range: selection(),
            origin: columnName(box.left) + box.top,
        };
    }
    function targetUnchanged(target) {
        return item.path === target.path && item.text === target.source && item.base?.revision === target.revision;
    }
    function clipboardMetadata(payload) {
        try {
            return typeof payload?.offish === "string" ? JSON.parse(payload.offish) : null;
        } catch {
            return null;
        }
    }
    let clipboardWork = Promise.resolve();
    function clearCutFeedback() {
        item.sheetCut = null;
        if (String(foot.textContent).startsWith("Cut ")) foot.textContent = selectionStatus();
        draw();
    }
    function copy(cutting = false) {
        const target = captureTarget();
        const current = () => panel.isConnected && targetUnchanged(target);
        const cut = cutting ? target : item.sheetCut;
        if (cutting) {
            item.sheetCut = cut;
            draw();
        }
        const task = clipboardWork.then(async () => {
            try {
                if (!current() || (cutting && item.sheetCut !== cut)) return;
                const payload = await operate({type: "copy", range: target.range}, true);
                if (!payload || !current()) return;
                if (cutting) {
                    if (item.sheetCut !== cut) return;
                    const marker = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`;
                    const offish = JSON.stringify({...clipboardMetadata(payload), sheetCut: marker});
                    await clipboardWrite({...payload, offish});
                    if (item.sheetCut !== cut || !current()) return;
                    cut.marker = marker;
                } else {
                    await clipboardWrite(payload);
                    if (item.sheetCut === cut) item.sheetCut = null;
                    if (!current() || item.sheetCut) return;
                }
                foot.textContent = (cutting ? "Cut " : "Copied ") + target.range;
                draw();
            } catch (error) {
                if (cutting && (item.sheetCut !== cut || !current())) return;
                throw error;
            } finally {
                if (cutting && item.sheetCut === cut && !cut.marker) clearCutFeedback();
            }
        });
        clipboardWork = task.catch(() => {});
        return task;
    }
    async function paste(mode = "all") {
        const target = captureTarget();
        await clipboardWork;
        if (!panel.isConnected || !targetUnchanged(target)) return;
        const payload = await clipboardRead();
        if (!panel.isConnected || !targetUnchanged(target)) return;
        const marker = clipboardMetadata(payload)?.sheetCut;
        const cut = item.sheetCut;
        if (mode === "all" && cut?.marker && marker === cut.marker) {
            if (!targetUnchanged(cut)) throw new Error("The cut cells changed. Cut the selection again.");
            const guard = () => panel.isConnected && targetUnchanged(cut) && item.sheetCut === cut;
            if (await run({type: "move", range: cut.range, origin: target.origin}, guard) && item.sheetCut === cut) clearCutFeedback();
            return;
        }
        await run({type: "paste", origin: target.origin, mode, payload});
    }
    input.oninput = type;
    input.onfocus = () => { requestScan(); updateFormulaReferences(); draw(); };
    input.onblur = () => {
        clearFormulaStatus();
        scanTicket++;
        if (pick) {
            pick = null;
            draw();
        }
    };
    name.onfocus = () => name.select();
    name.onkeydown = e => {
        if (e.key === "Escape") { name.value = selectionDisplay(); grid.focus(); }
        if (e.key !== "Enter") return;
        const typed = name.value.trim();
        const named = names.find(item => [item.name, `${item.name} (${item.range})`]
            .some(label => label.toLowerCase() === typed.toLowerCase()));
        const [start, end] = (named?.range ?? typed).split(":");
        const point = coordinates(start);
        const last = coordinates(end ?? start);
        if (point && last) { anchor = point; move(...last, Boolean(end)); }
        else foot.textContent = "Enter an address from A1 to XFD1048576.";
    };
    namesButton.onclick = () => showNames();
    let namesDialog = null, namesOwner = null, selectedName = null, namesTicket = 0;
    function namesField(id) {
        return namesDialog.querySelector("#" + id);
    }
    function bindNamesDialog() {
        if (namesDialog) return namesDialog;
        namesDialog = ensureNamesDialog();
        namesField("sheet-names-use-selection").onclick = () => {
            namesField("sheet-names-range").value = selection();
            namesField("sheet-names-selection").textContent = selection();
        };
        namesField("sheet-names-cancel").onclick = () => closeNamesDialog();
        namesDialog.oncancel = event => {
            event.preventDefault();
            closeNamesDialog();
        };
        namesField("sheet-names-goto").onclick = () => {
            const named = chosenName();
            if (!named) {
                setNamesError("Choose a named range to go to.");
                return;
            }
            closeNamesDialog();
            name.value = named.range;
            name.onkeydown({key: "Enter"});
        };
        namesField("sheet-names-rename").onclick = async () => {
            const named = chosenName();
            const next = namesField("sheet-names-name").value.trim();
            if (!named) {
                setNamesError("Choose a named range to rename.");
                return;
            }
            const ticket = namesTicket;
            if (await applyNameOperation({type: "nameRename", from: named.name, to: next})) {
                if (ticket !== namesTicket) return;
                selectedName = next;
                namesField("sheet-names-status").textContent = "Renamed to " + next;
                namesField("sheet-names-name").value = next;
            }
        };
        namesField("sheet-names-retarget").onclick = async () => {
            const named = chosenName();
            const range = parseNameRange(namesField("sheet-names-range").value);
            if (!named) {
                setNamesError("Choose a named range to change.");
                return;
            }
            if (!range) {
                setNamesError("Enter an A1 address or rectangle.");
                return;
            }
            const ticket = namesTicket;
            if (await applyNameOperation({type: "nameRetarget", name: named.name, range})) {
                if (ticket !== namesTicket) return;
                namesField("sheet-names-range").value = range;
                namesField("sheet-names-status").textContent = named.name + " now refers to " + range;
            }
        };
        namesDialog.querySelector("#sheet-names-form").onsubmit = async event => {
            event.preventDefault();
            const label = namesField("sheet-names-name").value;
            const range = parseNameRange(namesField("sheet-names-range").value || selection());
            if (!range) {
                setNamesError("Enter an A1 address or rectangle.");
                return;
            }
            const ticket = namesTicket;
            if (await applyNameOperation({type: "nameCreate", name: label.trim(), range})) {
                if (ticket !== namesTicket) return;
                selectedName = label.trim();
                namesField("sheet-names-status").textContent = "Created " + label.trim() + " = " + range;
                renderNamesDialog();
            }
        };
        return namesDialog;
    }
    function setNamesError(message) {
        const error = namesField("sheet-names-error");
        error.hidden = !message;
        error.textContent = message ?? "";
    }
    function renderNamesDialog() {
        const list = namesField("sheet-names-list");
        const empty = namesField("sheet-names-empty");
        list.replaceChildren();
        empty.hidden = names.length > 0;
        for (const item of names) {
            const row = document.createElement("li");
            const button = document.createElement("button");
            button.type = "button";
            button.textContent = item.name + " = " + item.range;
            button.onclick = () => {
                selectedName = item.name;
                namesField("sheet-names-name").value = item.name;
                namesField("sheet-names-range").value = item.range;
                setNamesError("");
            };
            const remove = document.createElement("button");
            remove.type = "button";
            remove.className = "sheet-name-delete";
            remove.textContent = "×";
            remove.ariaLabel = "Delete named range " + item.name;
            remove.disabled = readOnly || Boolean(item.review || item.reviewBusy);
            remove.onclick = async event => {
                event.stopPropagation();
                const ticket = namesTicket;
                if (await applyNameOperation({type: "deleteName", name: item.name}) && ticket === namesTicket) {
                    namesField("sheet-names-status").textContent = "Deleted " + item.name;
                }
            };
            row.append(button, remove);
            list.append(row);
        }
        namesField("sheet-names-selection").textContent = selection();
        const locked = readOnly || item.review || item.reviewBusy;
        namesField("sheet-names-create").disabled = locked;
        namesField("sheet-names-rename").disabled = locked;
        namesField("sheet-names-retarget").disabled = locked;
        namesField("sheet-names-use-selection").disabled = locked;
    }
    function closeNamesDialog() {
        namesTicket++;
        namesOwner = null;
        selectedName = null;
        if (namesDialog?.open) namesDialog.close();
    }
    function namesStillOwned(ticket, path) {
        return ticket === namesTicket && namesOwner === path && item.path === path && panel.isConnected;
    }
    async function applyNameOperation(operation) {
        if (readOnly || item.review || item.reviewBusy) {
            setNamesError("This spreadsheet cannot be edited.");
            return false;
        }
        if (busy || calculating) {
            setNamesError("Wait for the current spreadsheet update to finish.");
            return false;
        }
        const ticket = namesTicket;
        const path = item.path;
        const source = item.text;
        busy = true;
        try {
            const committed = await commit();
            if (!namesStillOwned(ticket, path) || item.text !== (committed?.source ?? source)) return false;
            const view = await operate(operation, false, () => namesStillOwned(ticket, path) && Boolean(namesDialog?.open));
            if (!namesStillOwned(ticket, path)) return false;
            if (!view) return false;
            if (view.names) names = view.names;
            renderNamesDialog();
            name.title = name.value = selectionDisplay();
            return true;
        } catch (error) {
            if (namesStillOwned(ticket, path)) setNamesError(String(error));
            return false;
        } finally {
            busy = false;
            styleTools.refresh();
        }
    }
    function chosenName() {
        const typed = namesField("sheet-names-name").value.trim();
        return names.find(entry => entry.name.toLowerCase() === (selectedName ?? typed).toLowerCase())
            ?? names.find(entry => entry.name.toLowerCase() === typed.toLowerCase())
            ?? null;
    }
    function showNames() {
        bindNamesDialog();
        namesOwner = item.path;
        selectedName = null;
        namesTicket++;
        namesField("sheet-names-name").value = "";
        namesField("sheet-names-range").value = selection();
        namesField("sheet-names-status").textContent = "";
        setNamesError("");
        renderNamesDialog();
        namesDialog.showModal();
        namesField("sheet-names-name").focus();
    }
    grid.onscroll = () => { menu.hidden = true; draw(); };
    const dismissMenu = e => { if (!menu.contains(e.target)) menu.hidden = true; };
    document.addEventListener?.("pointerdown", dismissMenu, true);
    function hitAddress(e) {
        const rect = grid.getBoundingClientRect();
        const x = hitColumn(Math.max(0, e.clientX - rect.left + grid.scrollLeft - gutter));
        const y = hitRow(Math.max(0, e.clientY - rect.top + grid.scrollTop - defaultHeight));
        return [x, y];
    }
    function endDrag() {
        selecting = false;
        filling = false;
        fillAxis = null;
        fillTarget = null;
        pickDrag = null;
        resizing = null;
        document.body.classList.remove("sheet-resizing-column", "sheet-resizing-row");
    }
    grid.onpointerdown = e => {
        if (e.button !== 0) return;
        grid.setPointerCapture?.(e.pointerId);
        if (e.target.dataset.resize) {
            resizing = {axis: e.target.dataset.resize, index: Number(e.target.dataset.index), start: e.target.dataset.resize === "column" ? e.clientX : e.clientY};
            document.body.classList.toggle("sheet-resizing-column", e.target.dataset.resize === "column");
            document.body.classList.toggle("sheet-resizing-row", e.target.dataset.resize === "row");
            e.preventDefault();
            return;
        }
        if (e.target.classList.contains("sheet-fill")) {
            filling = true;
            e.preventDefault();
            return;
        }
        if (e.target.dataset.column) {
            const x = Number(e.target.dataset.column);
            const start = e.shiftKey && headerSel?.axis === "column" ? headerSel.start : x;
            headerSel = {axis: "column", start: Math.min(start, x), end: Math.max(start, x)};
            anchor = [x, row];
            select(x, row, true, true);
            headerSel = {axis: "column", start: Math.min(start, x), end: Math.max(start, x)};
            draw();
            return;
        }
        if (e.target.dataset.row) {
            const y = Number(e.target.dataset.row);
            const start = e.shiftKey && headerSel?.axis === "row" ? headerSel.start : y;
            headerSel = {axis: "row", start: Math.min(start, y), end: Math.max(start, y)};
            anchor = [col, y];
            select(col, y, true, true);
            headerSel = {axis: "row", start: Math.min(start, y), end: Math.max(start, y)};
            draw();
            return;
        }
        const addr = e.target.dataset.address;
        if (!addr) return;
        e.preventDefault();
        const point = coordinates(addr);
        if (document.activeElement === input && input.value.startsWith("=")) {
            if (readOnly || item.review || item.reviewBusy) return;
            pickDrag = {owner: pick?.owner ?? address(), start: addr, caret: input.selectionStart ?? input.value.length, end: input.selectionEnd ?? input.value.length};
            e.preventDefault();
            return;
        }
        if (addr === address() && e.detail >= 2) begin();
        else {
            selecting = true;
            if (headerSel || !e.shiftKey) anchor = point;
            headerSel = null;
            move(...point, e.shiftKey || selecting);
        }
    };
    grid.onpointermove = e => {
        if (!selecting && !filling && !pickDrag && !resizing) return;
        if (!e.target?.dataset?.address) {
            const point = hitAddress(e);
            e = { ...e, target: { dataset: { address: columnName(point[0]) + point[1] } }, clientX: e.clientX, clientY: e.clientY, pointerId: e.pointerId };
        }
        if (resizing) {
            const delta = (resizing.axis === "column" ? e.clientX : e.clientY) - resizing.start;
            foot.textContent = `Resize ${resizing.axis} ${resizing.index}: ${Math.round((resizing.axis === "column" ? colWidth(resizing.index) : rowHeight(resizing.index)) + delta)} px`;
            return;
        }
        const addr = e.target.dataset?.address;
        if (pickDrag && addr) {
            pickDrag.current = addr;
            foot.textContent = "Insert " + rangeLabel(coordinates(pickDrag.start), coordinates(addr));
            return;
        }
        if (filling && addr) {
            const point = coordinates(addr);
            const box = bounds();
            const dx = Math.abs(point[0] - box.right), dy = Math.abs(point[1] - box.bottom);
            fillAxis ??= dx >= dy ? "column" : "row";
            fillTarget = fillAxis === "column"
                ? {left: box.left, top: box.top, right: Math.max(box.right, point[0]), bottom: box.bottom}
                : {left: box.left, top: box.top, right: box.right, bottom: Math.max(box.bottom, point[1])};
            draw();
            return;
        }
        if (!selecting || !addr) return;
        const edge = 24;
        if (e.clientX > grid.getBoundingClientRect().right - edge) grid.scrollLeft += 16;
        if (e.clientY > grid.getBoundingClientRect().bottom - edge) grid.scrollTop += 16;
        select(...coordinates(addr), false, true);
    };
    let finishing = false;
    function cancelGesture() {
        endDrag();
        draw();
    }
    grid.onpointerup = async e => {
        finishing = true;
        try {
        if (resizing) {
            const delta = (resizing.axis === "column" ? e.clientX : e.clientY) - resizing.start;
            const size = (resizing.axis === "column" ? colWidth(resizing.index) : rowHeight(resizing.index)) + delta;
            const op = {type: "resize", axis: resizing.axis, index: resizing.index, size};
            resizing = null;
            document.body.classList.remove("sheet-resizing-column", "sheet-resizing-row");
            await run(op);
            return;
        }
        if (pickDrag) {
            const end = pickDrag.current ?? pickDrag.start;
            const text = rangeLabel(coordinates(pickDrag.start), coordinates(end));
            input.value = input.value.slice(0, pickDrag.caret) + text + input.value.slice(pickDrag.end);
            input.setSelectionRange(pickDrag.caret + text.length, pickDrag.caret + text.length);
            pickDrag = null;
            type();
            input.focus();
            return;
        }
        if (filling) {
            const targetBox = fillTarget;
            filling = false;
            fillAxis = null;
            fillTarget = null;
            if (targetBox) {
                const origin = selection();
                const target = `${columnName(targetBox.left)}${targetBox.top}:${columnName(targetBox.right)}${targetBox.bottom}`;
                await run({type: "fill", origin, target});
            }
            return;
        }
        endDrag();
        } finally {
            finishing = false;
            try {
                grid.releasePointerCapture?.(e.pointerId);
            } catch { /* already released */ }
        }
    };
    grid.onpointercancel = cancelGesture;
    grid.onlostpointercapture = () => {
        if (!finishing && (selecting || filling || pickDrag || resizing)) cancelGesture();
    };
    function insertReference(addr, extend) {
        const start = input.selectionStart ?? input.value.length;
        const end = input.selectionEnd ?? start;
        const text = extend ? selection() : addr;
        input.value = input.value.slice(0, start) + text + input.value.slice(end);
        input.setSelectionRange(start + text.length, start + text.length);
        type();
        input.focus();
    }
    grid.oncontextmenu = e => {
        e.preventDefault();
        const target = e.target?.closest?.(".columnheader,.rowheader,.gridcell") ?? e.target ?? {};
        const clicked = target.dataset?.row ? {axis: "row", index: Number(target.dataset.row)}
            : target.dataset?.column ? {axis: "column", index: Number(target.dataset.column)}
            : null;
        const point = target.dataset?.address && coordinates(target.dataset.address);
        if (point) {
            const box = bounds();
            if (headerSel || point[0] < box.left || point[0] > box.right || point[1] < box.top || point[1] > box.bottom) {
                select(...point, false);
            }
        }
        const axisSel = headerTarget(headerSel, clicked)
            ?? (!e.target && headerSel ? headerTarget(headerSel, {axis: headerSel.axis, index: headerSel.end}) : null);
        if (clicked) {
            headerSel = axisSel;
            if (clicked.axis === "row") { select(col, clicked.index, true, true); }
            else { select(clicked.index, row, true, true); }
        }
        const canEdit = !readOnly && !item.review && !item.reviewBusy;
        const items = [
            ["Paste all", () => paste("all")],
            ["Paste values", () => paste("values")],
            ["Paste formulas", () => paste("formulas")],
            ["Paste format", () => paste("format")],
        ];
        if (canEdit && axisSel) {
            items.push(
                [`Insert ${axisSel.axis}`, () => run({type: "insert", axis: axisSel.axis, index: axisSel.start, count: axisSel.count})],
                [`Delete ${axisSel.axis}`, () => run({type: "delete", axis: axisSel.axis, index: axisSel.start, count: axisSel.count})],
            );
        } else if (canEdit && !headerSel) {
            const {left, top, right, bottom} = bounds();
            const range = selection();
            if (merges.some(([l, t, r, b]) => l <= right && r >= left && t <= bottom && b >= top)) {
                items.push(["Unmerge cells", () => run({type: "unmerge", range})]);
            } else if (left !== right || top !== bottom) {
                items.push(["Merge cells", () => run({type: "merge", range})]);
            }
        }
        menu.replaceChildren();
        let firstButton;
        for (const [label, action] of items) {
            const button = element("button", menu, "sheet-menu-item", label);
            button.type = "button";
            button.disabled = !canEdit;
            firstButton ??= button;
            button.onclick = async () => {
                menu.hidden = true;
                grid.focus({preventScroll: true});
                try {
                    await action();
                } catch (error) {
                    report(error);
                    foot.textContent = String(error);
                }
            };
        }
        const anchorRect = target.getBoundingClientRect?.() ?? grid.getBoundingClientRect();
        const x = e.clientX ?? anchorRect.left;
        const y = e.clientY ?? anchorRect.bottom;
        menu.hidden = false;
        const viewport = document.documentElement ?? panel.getBoundingClientRect();
        const {width, height} = menu.getBoundingClientRect();
        menu.style.left = Math.max(0, Math.min(x, (viewport.clientWidth ?? viewport.width) - width)) + "px";
        menu.style.top = Math.max(0, Math.min(y, (viewport.clientHeight ?? viewport.height) - height)) + "px";
        if (e.clientX === undefined) firstButton?.focus({preventScroll: true});
    };
    panel.onkeydown = e => {
        if (e.isComposing || e.altKey) return;
        const key = e.key;
        if (key === "Escape" && !menu.hidden) {
            e.preventDefault();
            menu.hidden = true;
            grid.focus({preventScroll: true});
            return;
        }
        if (isSaveShortcut(e)) { e.preventDefault(); save(e.shiftKey).catch(report); return; }
        if (busy || e.target === name) return;
        if (e.ctrlKey || e.metaKey) {
            const lower = key.toLowerCase();
            if (e.target !== grid) return;
            if (readOnly || item.review || item.reviewBusy) {
                if (lower === "c") { e.preventDefault(); return copy().catch(error => { report(error); foot.textContent = String(error); }); }
                return;
            }
            if (["z", "y"].includes(lower)) {
                e.preventDefault();
                history(e.shiftKey || lower === "y");
            } else if (lower === "c") { e.preventDefault(); return copy().catch(error => { report(error); foot.textContent = String(error); }); }
            else if (lower === "x") { e.preventDefault(); return copy(true).catch(error => { report(error); foot.textContent = String(error); }); }
            else if (lower === "v") { e.preventDefault(); return paste(e.shiftKey ? "values" : "all").catch(error => { report(error); foot.textContent = String(error); }); }
            return;
        }
        if (key === "Escape" && e.target === grid && item.sheetCut) {
            e.preventDefault();
            clearCutFeedback();
            return;
        }
        if (calculating || (e.target !== grid && e.target !== input)) return;
        const sign = e.shiftKey ? -1 : 1;
        const navigate = (dx, dy, extend = false) => {
            e.preventDefault();
            return move(...stepFrom(col, row, dx, dy), extend);
        };
        if (key === "Escape") { cancel(); select(col, row); pick = null; }
        else if (key === "Enter") return navigate(0, sign);
        else if (key === "Tab") return navigate(sign, 0);
        else if (e.target !== grid) return;
        else if (key === "ArrowRight") return navigate(1, 0, e.shiftKey);
        else if (key === "ArrowLeft") return navigate(-1, 0, e.shiftKey);
        else if (key === "ArrowUp") return navigate(0, -1, e.shiftKey);
        else if (key === "ArrowDown") return navigate(0, 1, e.shiftKey);
        else if (key === "F2") begin();
        else if (key === "Delete" || key === "Backspace") {
            if (readOnly || item.review || item.reviewBusy) return;
            e.preventDefault();
            const {left, top, right, bottom} = bounds();
            if (left !== right || top !== bottom) return run({type: "clear", range: selection()});
            input.value = "";
            type();
            return move(col, row);
        }
        else if (key === "ContextMenu" || (e.shiftKey && key === "F10")) {
            const active = headerSel?.axis === "row" ? grid.querySelector(`[data-row="${row}"]`)
                : headerSel?.axis === "column" ? grid.querySelector(`[data-column="${col}"]`)
                : grid.querySelector(`[data-address="${address()}"]`);
            grid.oncontextmenu({preventDefault() {}, target: active});
        }
        else if ([...key].length === 1) { if (readOnly || item.review || item.reviewBusy) return; begin(key); }
        else return;
        e.preventDefault();
    };
    grid.addEventListener("copy", e => {
        e.preventDefault();
        copy().catch(report);
    });
    grid.addEventListener("paste", e => {
        e.preventDefault();
        paste("all").catch(report);
    });
    const observer = new ResizeObserver(draw);
    observer.observe(grid);
    function pending(value) {
        calculating = value;
        input.readOnly = busy || calculating || readOnly;
        grid.setAttribute("aria-busy", String(value));
        styleTools.refresh();
        if (value) foot.textContent = "Recalculating…";
    }
    return {
        pending,
        update(view, options = {}) {
            pending(false);
            readOnly = Boolean(options.readOnly);
            reviewDirect = new Set(options.review?.direct_addresses ?? []);
            reviewRecalculated = new Set(options.review?.recalculated_addresses ?? []);
            reviewStyles = new Map(Object.entries(options.review?.styles ?? {}));
            input.readOnly = readOnly;
            cells = new Map(view.cells.map(c => [c.address, c]));
            merges = view.merges ?? [];
            names = view.names ?? [];
            rowHeights = view.row_heights ?? {};
            columnWidths = sparseColumns(view.column_widths);
            if (namesDialog?.open) renderNamesDialog();
            for (const cell of view.cells) {
                const point = coordinates(cell.address);
                if (!point) continue;
                columns = Math.max(columns, point[0]);
                rows = Math.max(rows, point[1]);
            }
            for (const [, , lastColumn, lastRow] of merges) {
                columns = Math.max(columns, lastColumn);
                rows = Math.max(rows, lastRow);
            }
            for (const address of [...reviewDirect, ...reviewRecalculated]) {
                const point = coordinates(address);
                if (point) { columns = Math.max(columns, point[0]); rows = Math.max(rows, point[1]); }
            }
            for (const column of Object.keys(columnWidths)) {
                columns = Math.max(columns, Number(column));
            }
            const keepHeader = headerSel;
            select(col, row, false, anchor[0] !== col || anchor[1] !== row || Boolean(keepHeader));
            headerSel = keepHeader;
            if (keepHeader) { draw(); styleTools.refresh(); }
        },
        offerLinkName(offer, actions) {
            styleTools.close();
            linkPrompt.show(offer, actions);
        },
        find(query) {
            if (!query) return [];
            const pattern = literalSearch(query);
            const matches = [];
            for (const address of new Set([...cells.keys(), ...reviewStyles.keys()])) {
                const cell = cells.get(address);
                const display = reviewStyles.get(address)?.display ?? cell?.value ?? "";
                if (String(display).search(pattern) < 0 && (cell?.input ?? "").search(pattern) < 0) continue;
                const point = coordinates(address);
                if (!point) continue;
                const merge = mergeBox(merges, ...point);
                if (merge && (point[0] !== merge[0] || point[1] !== merge[1])) continue;
                matches.push({address, point});
            }
            return matches.sort((a, b) => a.point[1] - b.point[1] || a.point[0] - b.point[0]);
        },
        highlightFind(matches, current, scroll) {
            findHighlights = new Set(matches.map(match => match.address));
            currentFind = current?.address;
            if (current && scroll && !item.cellDraft) select(...current.point, false);
            else draw();
        },
        focus() { grid.focus({preventScroll: true}); },
        destroy() { endDrag(); closeNamesDialog(); linkPrompt.close(); document.removeEventListener?.("pointerdown", dismissMenu, true); observer.disconnect(); panel.remove(); },
        selection,
        address,
    };
}
