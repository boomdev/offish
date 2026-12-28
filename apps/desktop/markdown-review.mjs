import {ChangeSet, EditorSelection, EditorState, Prec, StateField} from "@codemirror/state";
import {Decoration, EditorView, ViewPlugin} from "@codemirror/view";

const markerPattern = /<!-- offish:(comment|insertion|deletion)-(start|end)(?: (\{[^\r\n]*?\}))? -->/g;
export const reviewMarkerText = /<!-- offish:(?:comment|insertion|deletion)-(?:start|end)\b/;

function marker(kind, edge, data) {
    const json = data && JSON.stringify(data).replace(/[<>|-]/g, character =>
        "\\u" + character.charCodeAt(0).toString(16).padStart(4, "0"));
    return `<!-- offish:${kind}-${edge}${json ? " " + json : ""} -->`;
}

export function reviewRanges(doc, parser) {
    const source = doc.toString();
    if (!reviewMarkerText.test(source)) return [];
    const tree = parser.parse(source);
    const open = new Map(), ranges = [];
    for (const match of source.matchAll(markerPattern)) {
        const [raw, kind, edge, json] = match;
        const from = match.index;
        let node = tree.resolveInner(from, 1);
        let literal = false;
        while (node) {
            if (["FencedCode", "CodeBlock", "InlineCode", "FrontMatter"].includes(node.name)) {
                literal = true;
                break;
            }
            node = node.parent;
        }
        if (literal) continue;
        let metadata;
        try {
            metadata = JSON.parse(json ?? "{}");
        } catch { continue; }
        if (!metadata || Array.isArray(metadata) || typeof metadata !== "object") continue;
        if (kind === "comment" && (typeof metadata.id !== "string" ||
            (edge === "start" && typeof metadata.text !== "string"))) continue;
        const key = kind === "comment" ? "comment:" + metadata.id : kind;
        const stack = open.get(key) ?? [];
        if (edge === "start") {
            stack.push({kind, metadata, from, contentFrom: from + raw.length});
            open.set(key, stack);
        } else if (stack.length) {
            const start = stack.pop();
            ranges.push({...start, contentTo: from, to: from + raw.length});
        }
    }
    return ranges.sort((left, right) => left.from - right.from);
}

export function commentChange(from, to, text, id, date) {
    return [
        {from, insert: marker("comment", "start", {id, author: "Offish", date, text})},
        {from: to, insert: marker("comment", "end", {id})},
    ];
}

export function resolveReviewRange(range, accept, ranges = []) {
    if (range.kind !== "comment" && (range.kind === "insertion") !== accept) {
        if (ranges.some(other => other !== range &&
            !contains(other.from, other.to, range.from, range.to) &&
            (overlaps(range.from, range.to, other.from, other.contentFrom) ||
             overlaps(range.from, range.to, other.contentTo, other.to)))) {
            return null;
        }
        return {from: range.from, to: range.to};
    }
    return [
        {from: range.from, to: range.contentFrom},
        {from: range.contentTo, to: range.to},
    ];
}

const contains = (from, to, start, end) => from >= start && to <= end;
const overlaps = (from, to, start, end) => from < end && to > start;

export function markdownReview(parser, {tracking, preview, blocked}) {
    const field = StateField.define({
        create: state => reviewRanges(state.doc, parser),
        update: (value, tr) => tr.docChanged ? reviewRanges(tr.newDoc, parser) : value,
    });
    const trackingFilter = Prec.high(EditorState.transactionFilter.of(tr => {
        if (!tr.docChanged || (!tr.isUserEvent("input") && !tr.isUserEvent("delete") && !tr.isUserEvent("move")) ||
            tr.isUserEvent("input.review")) return tr;
        const recording = tracking();
        if (!recording && !preview()) return tr;
        const state = tr.startState;
        const ranges = state.field(field);
        const metadata = recording ? {author: "Offish", date: new Date().toISOString()} : null;
        const extra = [];
        const forwardDeletes = new Set();
        let prohibited = false;
        tr.changes.iterChanges((from, to, start, end, inserted) => {
            const insertion = recording && ranges.find(range => range.kind === "insertion" &&
                contains(from, to, range.contentFrom, range.contentTo));
            const touchesProtected = ranges.some(range => range.kind === "deletion"
                ? overlaps(from, to, range.from, range.to)
                : overlaps(from, to, range.from, range.contentFrom) ||
                    overlaps(from, to, range.contentTo, range.to));
            if (touchesProtected || (insertion && insertion.metadata.author !== "Offish") ||
                (recording && reviewMarkerText.test(inserted.toString()))) {
                prohibited = true;
                return;
            }
            if (!recording) return;
            // Editing an unresolved insertion changes the proposed text directly.
            if (insertion) {
                if (start === end && from === insertion.contentFrom && to === insertion.contentTo) {
                    extra.push({
                        from: start - (insertion.contentFrom - insertion.from),
                        to: end + (insertion.to - insertion.contentTo),
                    });
                }
                return;
            }
            if (from !== to) {
                const deleted = state.sliceDoc(from, to);
                extra.push({from: start, insert: marker("deletion", "start", metadata) +
                    deleted + marker("deletion", "end")});
                if (start === end && tr.isUserEvent("delete.forward")) forwardDeletes.add(start);
            }
            if (start !== end) {
                extra.push({from: start, insert: marker("insertion", "start", metadata)});
                extra.push({from: end, insert: marker("insertion", "end")});
            }
        });
        if (prohibited) {
            blocked("Resolve the affected comments or changes before editing across their markers.");
            return [];
        }
        if (!extra.length) return tr;
        const changes = ChangeSet.of(extra, tr.newDoc.length, state.lineBreak);
        const rangesAfter = tr.newSelection.ranges.map(range => {
            const map = position => changes.mapPos(position, forwardDeletes.has(position) ? 1 : -1);
            return EditorSelection.range(map(range.anchor), map(range.head));
        });
        return [tr, {
            sequential: true,
            changes,
            selection: EditorSelection.create(rangesAfter, tr.newSelection.mainIndex),
        }];
    }));
    const previewMarks = ViewPlugin.fromClass(class {
        constructor(view) {
            this.view = view;
            this.draw();
        }
        update(update) {
            if (update.docChanged || update.viewportChanged || update.startState.facet(EditorState.readOnly) !== update.state.facet(EditorState.readOnly)
                || update.transactions.some(transaction => transaction.reconfigured)) this.draw();
        }
        draw() {
            const {state, visibleRanges} = this.view;
            const marks = [], hidden = [];
            if (preview()) {
                for (const range of state.field(field)) {
                    if (!visibleRanges.some(visible => overlaps(range.from, range.to, visible.from, visible.to))) continue;
                    marks.push(Decoration.replace({}).range(range.from, range.contentFrom));
                    marks.push(Decoration.replace({}).range(range.contentTo, range.to));
                    hidden.push(...marks.slice(-2));
                    if (range.contentFrom < range.contentTo) {
                        marks.push(Decoration.mark({class: "cm-markdown-" + range.kind}).range(range.contentFrom, range.contentTo));
                    }
                }
            }
            this.decorations = Decoration.set(marks, true);
            this.atomic = Decoration.set(hidden, true);
        }
    }, {decorations: plugin => plugin.decorations, provide: plugin =>
        EditorView.atomicRanges.of(view => view.plugin(plugin)?.atomic ?? Decoration.none)});
    return {field, extensions: [field, trackingFilter, previewMarks]};
}
