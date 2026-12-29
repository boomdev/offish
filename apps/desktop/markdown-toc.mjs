import {EditorState, StateField} from "@codemirror/state";
import {Decoration, EditorView, WidgetType} from "@codemirror/view";

const tocMarker = "<!-- offish:toc -->";

function headingTitle(source, node) {
    let title = "", position = node.from;
    node.cursor().iterate(child => {
        if (!/^(?:HeaderMark|LinkMark|EmphasisMark|UnderlineMark|StrikethroughMark|CodeMark|URL|LinkTitle|Comment)$/.test(child.name)) return;
        title += source.slice(position, child.from);
        position = child.to;
        return false;
    });
    return (title + source.slice(position, node.to)).trim().replace(/\s+/g, " ");
}

export function markdownAnchor(doc, parser, anchor) {
    const source = doc.toString();
    const used = new Set();
    let position;
    parser.parse(source).iterate({enter(node) {
        if (position != null) return false;
        if (!/^(?:ATX|Setext)Heading[1-6]$/.test(node.name)) return true;
        const base = headingTitle(source, node.node).toLowerCase().replace(/[^\p{L}\p{M}\p{N}_ -]/gu, "").replaceAll(" ", "-");
        let id = base;
        for (let suffix = 1; used.has(id); suffix++) id = `${base}-${suffix}`;
        used.add(id);
        if (id === anchor) position = node.from;
        return false;
    }});
    return position;
}

export function tocContents(doc, parser) {
    const source = doc.toString();
    const entries = [], placeholders = [];
    if (!source.includes(tocMarker)) return {entries, placeholders};
    for (let node = parser.parse(source).topNode.firstChild; node; node = node.nextSibling) {
        if (node.name === "CommentBlock" && source.slice(node.from, node.to).trim() === tocMarker) {
            placeholders.push({from: node.from, to: node.to});
            continue;
        }
        const heading = /^(?:ATX|Setext)Heading([1-6])$/.exec(node.name);
        if (!heading) continue;
        const title = headingTitle(source, node);
        if (title) entries.push({title, depth: Number(heading[1]), from: node.from});
    }
    return {entries, placeholders};
}

export function jumpToMarkdown(view, anchor, head = anchor) {
    view.dispatch({selection: {anchor, head}, effects: EditorView.scrollIntoView(anchor, {y: "start"})});
    view.focus();
}

class ContentsWidget extends WidgetType {
    constructor(entries) {
        super();
        this.entries = entries;
    }
    eq(other) {
        return this.entries.length === other.entries.length && this.entries.every((entry, index) => {
            const next = other.entries[index];
            return entry.from === next.from && entry.depth === next.depth && entry.title === next.title;
        });
    }
    toDOM(view) {
        const nav = document.createElement("nav");
        nav.className = "cm-markdown-toc";
        nav.setAttribute("aria-label", "Table of contents");
        const label = document.createElement("strong");
        label.textContent = "Table of contents";
        nav.append(label);
        if (!this.entries.length) {
            const empty = document.createElement("p");
            empty.textContent = "Add headings to populate the table of contents.";
            nav.append(empty);
            return nav;
        }
        const list = document.createElement("ul");
        const baseDepth = this.entries.reduce((depth, entry) => Math.min(depth, entry.depth), 6);
        for (const {title, depth, from} of this.entries) {
            const row = document.createElement("li");
            row.style.paddingInlineStart = (depth - baseDepth) + "em";
            const link = document.createElement("a");
            link.href = "#heading-" + from;
            link.textContent = title;
            link.onclick = event => {
                event.preventDefault();
                jumpToMarkdown(view, from);
            };
            row.append(link);
            list.append(row);
        }
        nav.append(list);
        return nav;
    }
}

export function markdownToc(parser) {
    function decorations(doc) {
        const {entries, placeholders} = tocContents(doc, parser);
        return Decoration.set(placeholders.map(({from, to}) => Decoration.replace({
            block: true, widget: new ContentsWidget(entries),
        }).range(from, to)));
    }
    const field = StateField.define({
        create: state => decorations(state.doc),
        update: (value, tr) => tr.docChanged ? decorations(tr.newDoc) : value,
        provide: field => [
            EditorView.decorations.from(field),
            EditorView.atomicRanges.of(view => view.state.field(field)),
        ],
    });
    return [field];
}
