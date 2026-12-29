import {cursorCharLeft, cursorCharRight, selectCharLeft, selectCharRight} from "@codemirror/commands";
import {Language, defineLanguageFacet, languageDataProp, syntaxTree} from "@codemirror/language";
import {Prec, StateField} from "@codemirror/state";
import {Decoration, EditorView, ViewPlugin, WidgetType, keymap} from "@codemirror/view";
import {Strikethrough, Table, parser} from "@lezer/markdown";
import {markdownToc} from "./markdown-toc.mjs";
import {tableStructureChanges} from "./markdown-table.mjs";
import {reviewMarkerText} from "./markdown-review.mjs";
import {linkAt} from "./markdown-format.mjs";
import {icon} from "./icons.mjs";
import {findMatches} from "./file-find.mjs";

const isClosingFence = line => line === "---" || line === "...";
const languageData = defineLanguageFacet();
const underlineDelimiter = {resolve: "Underline", mark: "UnderlineMark"};
const inlineUnderline = {
    defineNodes: ["Underline", "UnderlineMark"],
    parseInline: [{
        name: "Underline",
        before: "HTMLTag",
        parse(context, next, position) {
            if (next !== 60 /* '<' */) return -1;
            if (context.slice(position, position + 3).toLowerCase() === "<u>") {
                return context.addDelimiter(underlineDelimiter, position, position + 3, true, false);
            }
            if (context.slice(position, position + 4).toLowerCase() === "</u>" &&
                context.findOpeningDelimiter(underlineDelimiter) != null) {
                return context.addDelimiter(underlineDelimiter, position, position + 4, false, true);
            }
            return -1;
        },
    }],
};
const markdown = parser.configure([Table, Strikethrough, inlineUnderline,
    {props: [languageDataProp.add(type => type.isTop ? languageData : undefined)]}]);
const frontMatterParser = markdown.configure({
    defineNodes: [{name: "FrontMatter", block: true}],
    parseBlock: [{
        name: "FrontMatter",
        before: "HorizontalRule",
        parse(context, line) {
            if (context.lineStart !== 0 || line.text !== "---") return false;
            while (context.nextLine()) {
                if (!isClosingFence(line.text)) continue;
                const end = context.lineStart + line.text.length;
                context.nextLine();
                context.addElement(context.elt("FrontMatter", 0, end));
                return true;
            }
            context.addElement(context.elt("FrontMatter", 0, context.prevLineEnd()));
            return true;
        },
    }],
});

function hasFrontMatter(input) {
    if (input.length < 7 || input.read(0, 4) !== "---\n") return false;
    if (!input.lineChunks) return /(?:^|\n)(?:---|\.\.\.)(?=\n|$)/.test(input.read(4, input.length));
    for (let offset = 4; offset < input.length;) {
        const line = input.chunk(offset);
        if (isClosingFence(line)) return true;
        if (!line.length) return false;
        offset += line.length;
    }
    return false;
}

export const previewLanguage = new Language(languageData, markdown.configure({
    // An unclosed opening fence remains ordinary Markdown.
    wrap: (parse, input, fragments, ranges) => hasFrontMatter(input) ?
        frontMatterParser.startParse(input, fragments, ranges) : parse,
}), [], "Markdown preview");

const words = new Intl.Segmenter(undefined, {granularity: "word"});
const nonProse = new Set([
    "FrontMatter", "FencedCode", "CodeBlock", "Comment", "CommentBlock", "HTMLTag", "HTMLBlock",
    "ListMark", "LinkReference", "LinkLabel", "LinkTitle", "Entity",
]);

export function markdownWordCount(source) {
    const text = source.replace(/^\uFEFF/, "").replace(/\r\n?/g, "\n");
    const parts = [];
    let end = 0;
    let count = 0;
    previewLanguage.parser.parse(text).iterate({enter(node) {
        if (node.name === "URL" || nonProse.has(node.name) || node.name.endsWith("Mark")) {
            parts.push(text.slice(end, node.from));
            if (node.name === "URL" && node.node.parent?.name === "Autolink") {
                parts.push(" ");
                count++;
            } else if (node.name === "Entity") {
                parts.push(" ");
            }
            end = node.to;
            return false;
        }
    }});
    parts.push(text.slice(end));
    for (const {isWordLike} of words.segment(parts.join(""))) {
        if (isWordLike) count++;
    }
    return count;
}

const selected = (state, from, to) =>
    state.selection.ranges.some(range => range.from <= to && range.to >= from);
const hiddenSyntax = Decoration.replace({});
const linkStyle = "cm-preview-link";
const mark = className => Decoration.mark({class: className});
const lineStyle = className => Decoration.line({class: className});

class PreviewImage extends WidgetType {
    constructor(alt, path, load) {
        super();
        this.alt = alt;
        this.path = path;
        this.load = load;
    }

    eq(other) { return this.alt === other.alt && this.path === other.path; }

    toDOM() {
        const wrapper = document.createElement("span");
        wrapper.className = "cm-preview-image";
        wrapper.textContent = this.alt;
        const fallback = () => { wrapper.textContent = this.alt || "Image unavailable"; };
        Promise.resolve().then(() => this.load(decodeURIComponent(this.path))).then(({mime, bytes}) => {
            if (!wrapper.isConnected) return;
            const image = document.createElement("img");
            image.alt = this.alt;
            image.draggable = false;
            image.onload = () => releaseImage(wrapper);
            image.onerror = () => { releaseImage(wrapper); fallback(); };
            wrapper.dataset.imageUrl = URL.createObjectURL(new Blob([Uint8Array.from(bytes)], {type: mime}));
            image.src = wrapper.dataset.imageUrl;
            wrapper.replaceChildren(image);
        }).catch(fallback);
        return wrapper;
    }

    destroy(wrapper) { releaseImage(wrapper); }
}

function releaseImage(wrapper) {
    if (wrapper.dataset.imageUrl) {
        URL.revokeObjectURL(wrapper.dataset.imageUrl);
        delete wrapper.dataset.imageUrl;
    }
}

function hide(ranges, state, node, consumeSpace = false) {
    const end = consumeSpace && state.sliceDoc(node.to, node.to + 1) === " " ? node.to + 1 : node.to;
    ranges.push(hiddenSyntax.range(node.from, end));
}

class PreviewLink extends WidgetType {
    constructor(destination, open) {
        super();
        Object.assign(this, {destination, open});
    }

    eq(other) {
        return this.destination === other.destination && this.open === other.open;
    }

    toDOM(view) {
        const button = document.createElement("button");
        button.type = "button";
        button.className = "cm-preview-open-link";
        button.tabIndex = -1;
        button.textContent = "↗";
        button.ariaLabel = "Open link";
        button.title = "Open link: " + this.destination;
        button.onmousedown = event => event.preventDefault();
        button.onclick = () => this.open(this.destination);
        button.onkeydown = event => {
            if (event.key !== "Escape") return;
            event.preventDefault();
            view.focus();
        };
        return button;
    }
}

export function inlineDecorations(state, visibleRanges, loadImage, simple = false, openLink) {
    const ranges = [];
    const lines = new Set();
    const renderedLinks = new Set();
    const tree = syntaxTree(state);
    for (const {from, to} of visibleRanges) {
        tree.iterate({from, to, enter(node) {
            const line = state.doc.lineAt(node.from);
            const endLine = state.doc.lineAt(node.to);
            const editing = !simple && selected(state, line.from, endLine.to);
            const heading = /^(?:ATX|Setext)Heading([1-6])$/.exec(node.name);
            const styleLine = name => {
                const key = line.from + ":" + name;
                if (lines.has(key)) return;
                lines.add(key);
                ranges.push(lineStyle(name).range(line.from));
            };
            if (heading) {
                styleLine("cm-preview-heading cm-preview-heading-" + heading[1]);
                return true;
            }
            switch (node.name) {
                case "Table":
                    return false;
                case "FrontMatter": case "CommentBlock": case "Comment": case "HTMLBlock": case "HTMLTag":
                    ranges.push(mark("cm-preview-opaque").range(node.from, node.to));
                    return false;
                case "StrongEmphasis": ranges.push(mark("cm-preview-strong").range(node.from, node.to)); break;
                case "Emphasis": ranges.push(mark("cm-preview-emphasis").range(node.from, node.to)); break;
                case "Underline": ranges.push(mark("cm-preview-underline").range(node.from, node.to)); break;
                case "Strikethrough": ranges.push(mark("cm-preview-strikethrough").range(node.from, node.to)); break;
                case "InlineCode": ranges.push(mark("cm-preview-code").range(node.from, node.to)); break;
                case "Link": case "Autolink": {
                    const link = linkAt(tree, state, {from: node.from, to: node.from});
                    if (!link) break;
                    renderedLinks.add(node.from);
                    ranges.push(mark(linkStyle).range(node.from, node.to));
                    ranges.push(hiddenSyntax.range(node.from, link.label.from));
                    ranges.push(hiddenSyntax.range(link.label.to, node.to));
                    if (openLink && link.destination) ranges.push(Decoration.widget({
                        widget: new PreviewLink(link.destination, openLink), side: 1,
                    }).range(node.to));
                    break;
                }
                case "QuoteMark":
                    styleLine("cm-preview-quote");
                    if (!editing) hide(ranges, state, node);
                    return false;
                case "HeaderMark":
                    if (!editing) hide(ranges, state, node, true);
                    return false;
                case "EmphasisMark": case "UnderlineMark": case "StrikethroughMark": case "CodeMark":
                    if (!editing || insideRenderedLink(node.node, renderedLinks)) hide(ranges, state, node);
                    return false;
                case "ListMark":
                    if (!editing && /^[*+-]$/.test(state.sliceDoc(node.from, node.to))) {
                        ranges.push(mark("cm-preview-list-mark").range(node.from, node.to));
                    }
                    return false;
                case "Image": {
                    const url = node.node.getChild("URL");
                    const [open, close] = node.node.getChildren("LinkMark");
                    if ((!editing || insideRenderedLink(node.node, renderedLinks)) && url && open && close) {
                        const alt = state.sliceDoc(open.to, close.from);
                        const path = state.sliceDoc(url.from, url.to).replace(/^<(.*)>$/, "$1");
                        const widget = new PreviewImage(alt, path, loadImage);
                        ranges.push(Decoration.replace({widget}).range(node.from, node.to));
                    }
                    return false;
                }
            }
            return true;
        }});
    }
    return Decoration.set(ranges, true);
}

function insideRenderedLink(node, renderedLinks) {
    for (let parent = node.parent; parent; parent = parent.parent) {
        if (parent.name === "Link") return renderedLinks.has(parent.from);
    }
    return false;
}

function inlineAtomicRanges(decorations) {
    const hidden = [];
    for (let cursor = decorations.iter(); cursor.value; cursor.next()) {
        if (cursor.value !== hiddenSyntax && !(cursor.value.spec.widget instanceof PreviewImage)) continue;
        const previous = hidden.at(-1);
        if (previous && cursor.from <= previous.to) {
            hidden[hidden.length - 1] = hiddenSyntax.range(previous.from, Math.max(previous.to, cursor.to));
        } else {
            hidden.push(hiddenSyntax.range(cursor.from, cursor.to));
        }
    }
    return Decoration.set(hidden);
}

export function deletePreviewImage(view, forward) {
    const {state} = view;
    const {main, ranges} = state.selection;
    if (view.composing || state.readOnly || ranges.length !== 1 || !main.empty) return false;
    const caret = main.head;
    let node = syntaxTree(state).resolveInner(caret, forward ? 1 : -1);
    while (node && node.name !== "Image") node = node.parent;
    if (!node?.getChild("URL") || caret !== (forward ? node.from : node.to)) return false;
    view.dispatch({
        changes: {from: node.from, to: node.to},
        selection: {anchor: node.from},
        scrollIntoView: true,
        userEvent: forward ? "delete.forward" : "delete.backward",
    });
    return true;
}

class PreviewTable extends WidgetType {
    constructor(rows, from, to, actions, structure, match = null) {
        super();
        this.rows = rows;
        this.from = from;
        this.to = to;
        this.actions = actions;
        this.structure = structure;
        this.match = match;
    }

    eq(other) {
        return this.actions === other.actions && this.structure === other.structure &&
            this.match?.from === other.match?.from && this.match?.to === other.match?.to &&
            (!(this.actions || this.structure) || this.from === other.from && this.to === other.to) &&
            JSON.stringify(this.rows) === JSON.stringify(other.rows);
    }

    toDOM(view) {
        const table = document.createElement("table");
        table.className = "cm-preview-table";
        if (this.actions) {
            table.classList.add("cm-editable-table");
            table.dataset.tableStart = this.from;
        }
        for (const [index, cells] of this.rows.entries()) {
            const row = table.insertRow();
            for (const [column, {text, from, to}] of cells.entries()) {
                const cell = document.createElement(index === 0 ? "th" : "td");
                if (this.match && this.match.from < to && from < this.match.to) cell.classList.add("file-find-cell");
                if (index === 0) cell.scope = "col";
                if (this.actions) {
                    editableCell(cell, text, {
                        table_from: this.from, table_to: this.to, row: index, column,
                    }, this.actions, view);
                } else {
                    cell.textContent = text;
                }
                row.append(cell);
            }
        }
        table.addEventListener("contextmenu", event => {
            if (!event.target.closest?.("textarea")) event.preventDefault();
        });
        if (!this.actions) table.addEventListener("mousedown", event => {
            if (event.button !== 0) return;
            event.preventDefault();
            const anchor = view.posAtDOM(table);
            view.dispatch({selection: {anchor}});
            view.focus();
        });
        if (!this.structure) return table;
        const wrapper = document.createElement("div");
        wrapper.className = "cm-table-wrapper";
        const controls = document.createElement("div");
        controls.className = "cm-table-controls";
        controls.hidden = true;
        let targetCell;
        const buttons = new Map();
        const rowControls = document.createElement("div");
        const columnControls = document.createElement("div");
        rowControls.className = "cm-table-row-controls";
        columnControls.className = "cm-table-column-controls";
        controls.append(rowControls, columnControls);
        for (const [operation, label] of [
            ["addRow", "Insert row below"], ["removeRow", "Delete row"],
            ["addColumn", "Insert column after"], ["removeColumn", "Delete column"],
        ]) {
            const button = document.createElement("button");
            button.type = "button";
            button.className = "icon-button";
            button.append(icon(operation.startsWith("add") ? "plus" : "trash-simple"));
            button.onmousedown = event => event.preventDefault();
            button.onclick = () => {
                if (!targetCell || !wrapper.isConnected) return;
                this.structure(view, this.from, this.to, operation,
                    targetCell.parentElement.rowIndex, targetCell.cellIndex);
            };
            buttons.set(operation, {button, label});
            (operation.endsWith("Row") ? rowControls : columnControls).append(button);
        }
        function positionControls() {
            if (!targetCell) return;
            const cell = targetCell.getBoundingClientRect();
            const host = wrapper.getBoundingClientRect();
            const viewport = view.scrollDOM.getBoundingClientRect();
            const rowLeft = Math.max(viewport.left, Math.min(host.right, viewport.right - rowControls.offsetWidth));
            const columnCenter = cell.left + (cell.width - columnControls.offsetWidth) / 2;
            const columnLeft = Math.max(viewport.left, Math.min(columnCenter, viewport.right - columnControls.offsetWidth));
            rowControls.style.left = `${rowLeft - host.left}px`;
            rowControls.style.top = `${cell.top - host.top + (cell.height - rowControls.offsetHeight) / 2}px`;
            columnControls.style.left = `${columnLeft - host.left}px`;
            columnControls.style.top = `${host.height}px`;
        }
        table.addEventListener("focusin", event => {
            targetCell = event.target.closest("td, th");
            if (!targetCell) return;
            controls.hidden = false;
            for (const [operation, {button, label}] of buttons) {
                const row = operation.endsWith("Row");
                const index = row ? targetCell.parentElement.rowIndex : targetCell.cellIndex;
                button.disabled = row ? operation === "removeRow" && table.rows.length < 2 :
                    index >= table.rows[0].cells.length || (operation === "removeColumn" && table.rows[0].cells.length < 2);
                button.title = button.ariaLabel = `${label} (${row ? "row" : "column"} ${index + 1})`;
            }
            positionControls();
        });
        table.addEventListener("input", positionControls);
        wrapper.addEventListener("focusout", () => queueMicrotask(() => {
            if (!wrapper.contains(document.activeElement)) {
                controls.hidden = true;
                targetCell = null;
            }
        }));
        wrapper.append(table, controls);
        return wrapper;
    }

    ignoreEvent() { return Boolean(this.actions || this.structure); }
}

const cellKey = ({table_from, table_to, row, column}) => `${table_from}:${table_to}:${row}:${column}`;
const cellLabel = ({row, column}) => `Row ${row + 1}, column ${column + 1}`;

function moveCell(cell, event, actions, address, input) {
    if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
    const row = cell.parentElement;
    let target, direction, edge;
    if (event.key === "ArrowLeft" || event.key === "ArrowRight") {
        const left = event.key === "ArrowLeft";
        if (input && (input.selectionStart !== input.selectionEnd ||
            input.selectionStart !== (left ? 0 : input.value.length))) return false;
        direction = left ? -1 : 1;
        target = row.cells[cell.cellIndex + direction];
        const rows = cell.closest("table").rows;
        edge = row.rowIndex === (left ? 0 : rows.length - 1);
    } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
        const up = event.key === "ArrowUp";
        if (input && (input.selectionStart !== input.selectionEnd ||
            (up ? input.value.slice(0, input.selectionStart) : input.value.slice(input.selectionEnd)).includes("\n"))) return false;
        direction = up ? -1 : 1;
        const next = cell.closest("table").rows[row.rowIndex + direction];
        if (next) target = next.cells[Math.min(cell.cellIndex, next.cells.length - 1)];
        edge = !next;
    } else return false;
    const button = target?.querySelector("button[data-table-cell]");
    if (!button && (!edge || !actions.leave)) return false;
    event.preventDefault();
    if (button) button.click();
    else actions.leave(address, direction).catch(actions.report);
    return true;
}

function showCellInput(cell, button, draft, actions, focus) {
    const input = document.createElement("textarea");
    input.dataset.tableCell = button.dataset.tableCell;
    input.ariaLabel = cellLabel(draft.address);
    input.title = "Edit cell Markdown. Shift+Enter for a line break. Enter to apply. Escape to cancel.";
    input.value = draft.value;
    input.cols = 12;
    const fitRows = () => { input.rows = Math.min(8, input.value.split("\n").length); };
    fitRows();
    draft.focus = () => { if (input.isConnected) input.focus(); };
    draft.onFinish = () => {
        if (!input.isConnected) return;
        const focused = document.activeElement === input;
        cell.replaceChildren(button);
        if (focused) button.focus();
    };
    input.oninput = () => {
        fitRows();
        actions.change(draft, input.value);
    };
    input.onkeydown = event => {
        if (event.isComposing) return;
        if (moveCell(cell, event, actions, draft.address, input)) return;
        if (event.key === "Escape") {
            event.preventDefault();
            actions.cancel(draft);
        } else if (event.key === "Tab" && !event.altKey && !event.ctrlKey && !event.metaKey) {
            event.preventDefault();
            const start = input.selectionStart ?? 0;
            const end = input.selectionEnd ?? start;
            if (event.shiftKey) {
                const before = input.value.slice(Math.max(0, start - 2), start);
                const remove = before.endsWith("  ") ? 2 : before.endsWith(" ") ? 1 : 0;
                if (!remove) return;
                input.value = input.value.slice(0, start - remove) + input.value.slice(start);
                input.selectionStart = input.selectionEnd = start - remove;
            } else {
                input.value = input.value.slice(0, start) + "  " + input.value.slice(end);
                input.selectionStart = input.selectionEnd = start + 2;
            }
            fitRows();
            actions.change(draft, input.value);
        } else if (event.key === "Enter" && !event.shiftKey) {
            event.preventDefault();
            actions.apply(draft).catch(actions.report);
        } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "s") {
            event.preventDefault();
            actions.save().catch(actions.report);
        }
    };
    cell.replaceChildren(input);
    if (focus) input.focus();
}

function editableCell(cell, text, address, actions, view) {
    const button = document.createElement("button");
    button.type = "button";
    button.dataset.tableCell = cellKey(address);
    button.textContent = text;
    button.ariaLabel = `${cellLabel(address)}: ${text.replaceAll("\n", " ") || "Empty"}`;
    cell.onclick = event => {
        if (event.target === cell && button.isConnected) button.click();
    };
    button.onkeydown = event => { if (!event.isComposing) moveCell(cell, event, actions, address); };
    button.onclick = async () => {
        try {
            const draft = await actions.begin(address);
            if (!draft) return;
            // Applying the last edit can replace the table widget and shift its address.
            const key = cellKey(draft.address);
            const target = button.isConnected && button.dataset.tableCell === key ? button :
                view.dom.querySelector(`[data-table-cell="${key}"]`);
            if (target?.tagName === "BUTTON") showCellInput(target.parentElement, target, draft, actions, true);
            else if (target) target.focus();
            else actions.cancel(draft);
        } catch (error) { actions.report(error); }
    };
    const draft = actions.current(address);
    if (draft) showCellInput(cell, button, draft, actions, false);
    else cell.append(button);
}

function displayCell(state, cell) {
    const lines = [];
    let from = cell.from;
    for (const tag of cell.getChildren("HTMLTag")) {
        if (state.sliceDoc(tag.from, tag.to) !== "<br>") continue;
        lines.push(state.sliceDoc(from, tag.from));
        from = tag.to;
    }
    lines.push(state.sliceDoc(from, cell.to));
    lines[0] = lines[0].trimStart();
    lines[lines.length - 1] = lines.at(-1).trimEnd();
    return lines.join("\n");
}

function parsedTables(state, actions, structure, revisions) {
    const tables = [];
    syntaxTree(state).iterate({enter(node) {
        if (node.name !== "Table") return !["Paragraph", "FrontMatter", "HTMLBlock", "CommentBlock"].includes(node.name);
        // Keep annotated cells in the editor so their inline review ranges stay visible.
        if (reviewMarkerText.test(state.sliceDoc(node.from, node.to)) ||
            revisions.some(range => range.from <= node.to && range.to >= node.from)) return false;
        const rows = [];
        for (let row = node.node.firstChild; row; row = row.nextSibling) {
            if (row.name !== "TableHeader" && row.name !== "TableRow") continue;
            // Lezer omits empty TableCell nodes. The parsed separators retain
            // their positions and distinguish structural pipes from escapes.
            const cells = [];
            const parsed = row.getChildren("TableCell");
            let nextCell = 0;
            let from = row.from;
            const addCell = to => {
                const node = parsed[nextCell];
                if (node && node.from >= from && node.to <= to) {
                    cells.push({text: displayCell(state, node), from: node.from, to: node.to});
                    nextCell++;
                } else {
                    cells.push({text: state.sliceDoc(from, to).trim(), from, to});
                }
            };
            for (const pipe of row.getChildren("TableDelimiter")) {
                if (pipe.from !== row.from) addCell(pipe.from);
                from = pipe.to;
            }
            if (from < row.to && (from === row.from || state.sliceDoc(from, row.to).trim())) addCell(row.to);
            const columns = rows[0]?.length ?? cells.length;
            rows.push(Array.from({length: columns}, (_, index) => cells[index] ?? {text: ""}));
        }
        tables.push(Decoration.replace({block: true, widget: new PreviewTable(rows, node.from, node.to, actions, structure)}).range(node.from, node.to));
        return false;
    }});
    return tables;
}

function tablePreview(simple, actions, structure, revisions) {
    function tableState(state, tables = parsedTables(state, actions, structure, revisions(state))) {
        const visible = simple || actions ? tables : tables.filter(({from, to}) => !selected(state, from, to));
        const found = state.field(findMatches, false);
        const match = found?.matches[found.index];
        const decorations = match ? visible.map(range => {
            if (match.from >= range.to || match.to <= range.from) return range;
            const {rows, from, to} = range.value.widget;
            const widget = new PreviewTable(rows, from, to, actions, structure, match);
            return Decoration.replace({block: true, widget}).range(from, to);
        }) : visible;
        return {tables, decorations: Decoration.set(decorations, true)};
    }
    const field = StateField.define({
        create: tableState,
        update(value, transaction) {
            const treeChanged = syntaxTree(transaction.startState) !== syntaxTree(transaction.state);
            if (!transaction.docChanged && !treeChanged) {
                const searchChanged = transaction.startState.field(findMatches, false) !== transaction.state.field(findMatches, false);
                return searchChanged || (!simple && !actions && transaction.selection) ? tableState(transaction.state, value.tables) : value;
            }
            return tableState(transaction.state);
        },
        provide: field => EditorView.decorations.from(field, value => value.decorations),
    });
    const enter = (view, direction, horizontal = false) => {
        const {empty, head} = view.state.selection.main;
        if (!empty || view.composing) return false;
        const line = view.state.doc.lineAt(head);
        const candidate = line.number + direction;
        const next = candidate > 0 && candidate <= view.state.doc.lines ? view.state.doc.line(candidate) : line;
        const range = view.state.field(field).tables.find(({from, to}) => horizontal ?
            head === (direction > 0 ? from : to) :
            (head >= from && head <= to) || (next.from <= to && next.to >= from));
        if (!range) return false;
        const table = view.dom.querySelector(`[data-table-start="${range.from}"]`);
        if (!table) return false;
        const rowIndex = head < range.from ? 0 : head > range.to ? table.rows.length - 1 :
            Math.min(table.rows.length - 1, Math.max(0, line.number - view.state.doc.lineAt(range.from).number - 1));
        const row = table.rows[rowIndex];
        const x = view.coordsAtPos(head)?.left;
        const cell = horizontal ? row.cells[direction > 0 ? 0 : row.cells.length - 1] :
            [...row.cells].find(cell => x == null || x < cell.getBoundingClientRect().right) ?? row.cells[row.cells.length - 1];
        const button = cell?.querySelector("button[data-table-cell]");
        if (!button) return false;
        button.click();
        return true;
    };
    return [field, actions ? Prec.high(keymap.of([
        {key: "ArrowUp", run: view => enter(view, -1)},
        {key: "ArrowDown", run: view => enter(view, 1)},
        {key: "ArrowLeft", run: view => enter(view, -1, true)},
        {key: "ArrowRight", run: view => enter(view, 1, true)},
    ])) : []];
}

export function markdownPreview(loadImage, {simple = false, actions, structure, openLink, revisions = () => []} = {}) {
    const inline = ViewPlugin.fromClass(class {
        constructor(view) { this.draw(view); }
        draw(view) {
            this.decorations = inlineDecorations(view.state, view.visibleRanges, loadImage, simple, openLink);
            this.atomic = inlineAtomicRanges(this.decorations);
        }
        update(update) {
            if (update.docChanged || update.selectionSet || update.viewportChanged ||
                syntaxTree(update.startState) !== syntaxTree(update.state)) {
                this.draw(update.view);
            }
        }
    }, {decorations: plugin => plugin.decorations});
    // CodeMirror's cursor commands can cross inline replacements without relying on DOM caret positions.
    const move = command => view => !view.composing && command(view);
    return [previewLanguage, EditorView.editorAttributes.of({class: "cm-markdown-preview"}),
        inline, tablePreview(simple, actions, structure, revisions), markdownToc(previewLanguage.parser),
        EditorView.atomicRanges.of(view => view.plugin(inline)?.atomic ?? Decoration.none),
        Prec.high(keymap.of([
            {key: "ArrowLeft", run: move(cursorCharLeft), shift: move(selectCharLeft)},
            {key: "ArrowRight", run: move(cursorCharRight), shift: move(selectCharRight)},
            {key: "Backspace", run: view => deletePreviewImage(view, false)},
            {key: "Delete", run: view => deletePreviewImage(view, true)},
        ]))];
}
