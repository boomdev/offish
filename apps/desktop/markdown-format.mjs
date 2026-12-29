import {slashInsertion} from "./markdown-slash.mjs";

const formats = {
    bold: ["StrongEmphasis", "EmphasisMark", "**"],
    italic: ["Emphasis", "EmphasisMark", "*"],
    underline: ["Underline", "UnderlineMark", "<u>", "</u>"],
    strike: ["Strikethrough", "StrikethroughMark", "~~"],
    code: ["InlineCode", "CodeMark", "`"],
};

function surrounding(tree, from, to, predicate) {
    for (let node = tree.resolveInner(from, 1); node; node = node.parent) {
        if (to <= node.to && predicate(node)) return node;
    }
}

const referenceKey = label => label.slice(1, -1).trim().replace(/\s+/gu, " ").toUpperCase().toLowerCase();
const destinationText = text => text.replace(/^<(.*)>$/, "$1");

export function linkAt(tree, state, {from, to}) {
    const link = surrounding(tree, from, to, node => node.name === "Link" || node.name === "Autolink");
    const [open, close, paren] = link?.getChildren("LinkMark") ?? [];
    if (!close) return null;
    const url = link.getChild("URL");
    const label = {from: open.to, to: close.from};
    const text = state.sliceDoc(label.from, label.to);
    const span = {from: link.from, to: link.to};
    if (link.name === "Autolink") {
        return {span, label, text, destination: /^[a-z][a-z\d+.-]*:/i.test(text) ? text : "mailto:" + text};
    }
    if (url || (paren && state.sliceDoc(paren.from, paren.to) === "(")) {
        const urlSpan = url ? {from: url.from, to: url.to} : {from: paren.to, to: paren.to};
        return {span, label, url: urlSpan, text, destination: destinationText(state.sliceDoc(urlSpan.from, urlSpan.to))};
    }
    const reference = link.getChild("LinkLabel");
    const name = reference ? state.sliceDoc(reference.from, reference.to) : "[]";
    const key = referenceKey(name === "[]" ? `[${text}]` : name);
    let definition;
    tree.iterate({enter(node) {
        if (definition) return false;
        if (node.name !== "LinkReference") return true;
        const id = node.node.getChild("LinkLabel");
        if (id && referenceKey(state.sliceDoc(id.from, id.to)) === key) definition = node.node;
        return false;
    }});
    const referenceUrl = definition?.getChild("URL");
    if (!referenceUrl) return null;
    const title = definition.getChild("LinkTitle");
    return {span, label, text, destination: destinationText(state.sliceDoc(referenceUrl.from, referenceUrl.to)),
        title: title && state.sliceDoc(title.from, title.to)};
}

export function unlinkChanges({span, label}) {
    return [{from: span.from, to: label.from}, {from: label.to, to: span.to}];
}

export function linkChanges(range, link, text, destination) {
    const url = destination.trim().replace(/[\s<>()\\]/gu,
        character => character === "(" ? "%28" : character === ")" ? "%29" : encodeURIComponent(character));
    const label = text === link?.text ? text : text.replace(/[\\[\]]/g, "\\$&");
    if (link?.url) {
        return [
            ...(label === link.text ? [] : [{...link.label, insert: label}]),
            ...(destination === link.destination ? [] : [{...link.url, insert: url}]),
        ];
    }
    if (link && text === link.text && destination === link.destination) return [];
    const {from, to} = link?.span ?? range;
    const title = link?.title ? " " + link.title : "";
    return [{from, to, insert: `[${label}](${url}${title})`}];
}

const encodePath = parts => parts.map(encodeURIComponent).join("/");

export function workspaceDocumentLink(source, target) {
    const from = source.split("/").slice(0, -1);
    const to = target.split("/");
    if (from[0] !== to[0]) return "/" + encodePath(to);
    while (from.length && to.length > 1 && from[0] === to[0]) {
        from.shift();
        to.shift();
    }
    return "../".repeat(from.length) + encodePath(to);
}

export function previewLinkTarget(source, destination) {
    const value = destination.replace(/\\([!"#$%&'()*+,\-./:;<=>?@[\]\\^_`{|}~])/g, "$1");
    if (/^(?:https?:\/\/|mailto:)/i.test(value)) return {external: value};
    if (/^[a-z][a-z\d+.-]*:|^\/\//i.test(value)) return null;
    const [, pathname, fragment] = /^([^#?]*)(?:\?[^#]*)?(?:#(.*))?$/.exec(value);
    const anchor = fragment && decodeURIComponent(fragment);
    if (!pathname) return anchor ? {path: source, anchor} : null;
    const base = source.split("/");
    const parts = pathname.split("/").filter(Boolean).map(decodeURIComponent);
    const path = pathname.startsWith("/") ? [base[0]] : base.slice(0, -1);
    if (pathname.startsWith("/") && /^root-\d+$/.test(parts[0]) && parts.length > 1) path[0] = parts.shift();
    for (const part of parts) {
        if (part === ".") continue;
        if (part === "..") {
            if (path.length <= 1) return null;
            path.pop();
        } else {
            if (/[\/\\\u0000-\u001f]/.test(part)) return null;
            path.push(part);
        }
    }
    return path.length > 1 ? {path: path.join("/"), anchor} : null;
}

const inlineFormatMarks = new Set(Object.values(formats).map(([, mark]) => mark));

function formatNode(tree, from, to, format) {
    // A rendered selection can include delimiters from any of its nested formats.
    while (from < to) {
        const node = tree.resolveInner(from, 1);
        if (!inlineFormatMarks.has(node.name)) break;
        from = node.to;
    }
    while (from < to) {
        const node = tree.resolveInner(to, -1);
        if (!inlineFormatMarks.has(node.name)) break;
        to = node.from;
    }
    if (from < to) return surrounding(tree, from, to, node => node.name === formats[format][0]);
}
const unformattable = (tree, from, to, format) => surrounding(tree, from, to, node =>
    ["FencedCode", "CodeBlock", "FrontMatter"].includes(node.name) || (format !== "code" && node.name === "InlineCode"));

function inlineSelectionLines(state) {
    const {from, to} = state.selection.main;
    return selectedLines(state).flatMap(line => {
        const start = Math.max(from, line.from);
        const text = state.sliceDoc(start, Math.min(to, line.to));
        if (!text.trim()) return [];
        return [{from: start + text.length - text.trimStart().length, to: start + text.trimEnd().length}];
    });
}

export function selectionFormat(state, tree, format) {
    const {from, to, empty} = state.selection.main;
    if (empty) return false;
    if (formatNode(tree, from, to, format)) return true;
    const lines = inlineSelectionLines(state);
    return lines.length > 0 && lines.every(line => formatNode(tree, line.from, line.to, format));
}

export function formatSelection(state, tree, format) {
    const {from, to} = state.selection.main;
    if (formatNode(tree, from, to, format)) return formatLine(state, tree, format, from, to);
    return inlineSelectionLines(state).flatMap(line => formatLine(state, tree, format, line.from, line.to));
}

export function formatCursor(state, tree, format) {
    const {head, empty} = state.selection.main;
    if (!empty || unformattable(tree, head, head, format)) return null;
    const [, , open, close = open] = formats[format];
    return {changes: {from: head, insert: open + close}, selection: {anchor: head + open.length}};
}

function formatLine(state, tree, format, from, to) {
    if (unformattable(tree, from, to, format)) return [];
    const [, marks, delimiter, closing] = formats[format];
    const node = formatNode(tree, from, to, format);
    if (node) {
        const [open, close] = node.getChildren(marks);
        if (open && close) {
            const padded = format === "code" && state.sliceDoc(open.to, open.to + 1) === " " &&
                state.sliceDoc(close.from - 1, close.from) === " " && /[^ ]/.test(state.sliceDoc(open.to, close.from));
            return [
                {from: open.from, to: open.to + Number(padded)},
                {from: close.from - Number(padded), to: close.to},
            ];
        }
    }
    const selected = state.doc.sliceString(from, to);
    const leading = selected.match(/^\s*/)[0].length;
    const text = selected.trim();
    if (!text) return [];
    let marker = delimiter;
    if (format === "code") {
        const ticks = [...text.matchAll(/`+/g)].map(match => match[0].length);
        marker = "`".repeat(Math.max(0, ...ticks) + 1);
    }
    const padding = format === "code" && (text.startsWith("`") || text.endsWith("`")) ? " " : "";
    return [
        {from: from + leading, insert: marker + padding},
        {from: from + leading + text.length, insert: padding + (closing ?? marker)},
    ];
}

const headingLevel = name => Number(/^(?:ATX|Setext)Heading([1-6])$/.exec(name)?.[1]) || 0;
const opaqueBlock = node => ["FencedCode", "CodeBlock", "FrontMatter", "Table", "HTMLBlock", "CommentBlock"].includes(node.name);

function selectedLines(state) {
    const {from, to} = state.selection.main;
    const first = state.doc.lineAt(from).number;
    const last = state.doc.lineAt(to > from ? to - 1 : to).number;
    return Array.from({length: last - first + 1}, (_, index) => state.doc.line(first + index));
}

function headingOnLine(tree, line) {
    let heading;
    tree.iterate({from: line.from, to: line.to, enter(node) {
        if (heading) return false;
        if (!headingLevel(node.name)) return true;
        heading = node.node;
        return false;
    }});
    return heading;
}

export function selectionHeading(state, tree) {
    const levels = selectedLines(state).map(line => headingLevel(headingOnLine(tree, line)?.name));
    return levels.every(level => level === levels[0]) ? levels[0] : null;
}

export function headingChanges(state, tree, level) {
    const edits = [];
    let through = 0;
    for (const line of selectedLines(state)) {
        if (line.number <= through) continue;
        const first = line.from + line.text.match(/^ {0,3}/)[0].length;
        if (surrounding(tree, first, first, opaqueBlock)) continue;
        const heading = headingOnLine(tree, line);
        if (headingLevel(heading?.name) === level) continue;
        const [open, close] = heading?.getChildren("HeaderMark") ?? [];
        const prefix = level ? "#".repeat(level) + " " : "";
        if (heading?.name.startsWith("Setext")) {
            const underline = state.doc.lineAt(open.from);
            if (prefix) edits.push({from: heading.from, insert: prefix});
            edits.push({from: underline.from - 1, to: underline.to});
            through = underline.number;
        } else if (line.text.trim()) {
            edits.push({from: open?.from ?? first, to: open ? open.to + state.sliceDoc(open.to, line.to).match(/^[ \t]*/)[0].length : first,
                insert: prefix});
            if (close) {
                const padding = state.sliceDoc(open.to, close.from).match(/[ \t]*$/)[0].length;
                edits.push({from: Math.max(edits.at(-1).to, close.from - padding), to: close.to});
            }
        }
    }
    return edits;
}

function listLines(state, tree) {
    const lines = selectedLines(state);
    return lines.flatMap(line => {
        const indent = line.text.match(/^[ \t]*/)[0];
        const from = line.from + indent.length;
        if (from === line.to || surrounding(tree, from, from, opaqueBlock)) return [];
        const item = surrounding(tree, from, from, node => node.name === "ListItem");
        const mark = item?.getChild("ListMark");
        if (mark && mark.from < line.from && mark.from >= lines[0].from) return [];
        const marker = mark?.from === from ? state.sliceDoc(from, mark.to) : "";
        const to = marker ? mark.to + state.sliceDoc(mark.to, line.to).match(/^[ \t]*/)[0].length : from;
        const number = Number.parseInt(marker, 10);
        const kind = marker ? (Number.isNaN(number) ? "bullet" : "number") : null;
        return [{from, to, kind, number, indent, line: line.number, list: marker ? item.parent.from : null}];
    });
}

export function selectionList(state, tree) {
    const lines = listLines(state, tree);
    return lines.every(line => line.kind === lines[0]?.kind) ? lines[0]?.kind : null;
}

export function listChanges(state, tree, kind) {
    const lines = listLines(state, tree);
    if (lines.every(line => line.kind === kind)) return lines.map(({from, to}) => ({from, to}));
    if (kind === "bullet") {
        return lines.filter(line => line.kind !== kind).map(({from, to}) => ({from, to, insert: "- "}));
    }

    const previousByIndent = new Map();
    return lines.flatMap(({from, to, kind: current, number, indent, line, list}) => {
        const previous = previousByIndent.get(indent);
        const continues = previous && (previous.line + 1 === line || (list != null && previous.list === list));
        const next = current === "number" ? number : continues ? previous.number + 1 : 1;
        previousByIndent.set(indent, {line, list, number: next});
        return current === "number" ? [] : [{from, to, insert: `${next}. `}];
    });
}

export function tableInsertion(state, range, rows, columns) {
    const row = cells => "| " + cells.join(" | ") + " |";
    const blank = row(Array(columns).fill(""));
    const insert = [
        row(Array.from({length: columns}, (_, index) => "Column " + (index + 1))),
        row(Array(columns).fill("---")),
        ...Array(rows - 1).fill(blank),
    ].join(state.lineBreak);
    const edit = slashInsertion(state, {insert, cursor: 0, block: "multi"}, range);
    const line = state.doc.lineAt(range.to);
    if (!state.sliceDoc(range.to, line.to).trim() && line.number < state.doc.lines &&
        state.doc.line(line.number + 1).text.trim()) edit.insert += state.lineBreak;
    return edit;
}
