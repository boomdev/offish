import {slashInsertion} from "./markdown-slash.mjs";

const formats = {
    bold: ["StrongEmphasis", "EmphasisMark", "**"],
    italic: ["Emphasis", "EmphasisMark", "*"],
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
        return {span, text, destination: /^[a-z][a-z\d+.-]*:/i.test(text) ? text : "mailto:" + text};
    }
    if (url || (paren && state.sliceDoc(paren.from, paren.to) === "(")) {
        const urlSpan = url ? {from: url.from, to: url.to} : {from: paren.to, to: paren.to};
        return {label, url: urlSpan, text, destination: destinationText(state.sliceDoc(urlSpan.from, urlSpan.to))};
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
    return {span, text, destination: destinationText(state.sliceDoc(referenceUrl.from, referenceUrl.to)),
        title: title && state.sliceDoc(title.from, title.to)};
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

export function formatSelection(state, tree, format) {
    const {from, to} = state.selection.main;
    if (surrounding(tree, from, to, node => node.name === formats[format][0])) {
        return formatLine(state, tree, format, from, to);
    }
    const first = state.doc.lineAt(from).number;
    const last = state.doc.lineAt(to).number;
    const changes = [];
    for (let number = first; number <= last; number++) {
        const line = state.doc.line(number);
        const start = Math.max(line.from, from);
        const end = Math.min(line.to, to);
        if (start < end) changes.push(...formatLine(state, tree, format, start, end));
    }
    return changes;
}

function formatLine(state, tree, format, from, to) {
    if (surrounding(tree, from, to, node => ["FencedCode", "CodeBlock", "FrontMatter"].includes(node.name))) return [];
    const [type, marks, delimiter] = formats[format];
    const node = surrounding(tree, from, to, node => node.name === type);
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
        {from: from + leading + text.length, insert: padding + marker},
    ];
}

export function headingChanges(state, tree, level) {
    const {from, to} = state.selection.main;
    const last = state.doc.lineAt(to > from ? to - 1 : to).number;
    const edits = [];
    for (let number = state.doc.lineAt(from).number; number <= last; number++) {
        const line = state.doc.line(number);
        const first = line.from + line.text.match(/^ {0,3}/)[0].length;
        if (surrounding(tree, first, first, node =>
            ["FencedCode", "CodeBlock", "FrontMatter", "Table", "HTMLBlock", "CommentBlock"].includes(node.name))) continue;
        const heading = surrounding(tree, first, first, node => /^(ATX|Setext)Heading/.test(node.name));
        const [open, close] = heading?.getChildren("HeaderMark") ?? [];
        const prefix = "#".repeat(level) + " ";
        if (heading?.name.startsWith("Setext")) {
            const underline = state.doc.lineAt(open.from);
            edits.push({from: first, insert: prefix}, {from: underline.from - 1, to: underline.to});
            number = underline.number;
        } else if (line.text.trim()) {
            edits.push({from: first, to: open ? open.to + state.sliceDoc(open.to, line.to).match(/^[ \t]*/)[0].length : first,
                insert: prefix});
            if (close) edits.push({from: close.from, to: close.to});
        }
    }
    return edits;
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
