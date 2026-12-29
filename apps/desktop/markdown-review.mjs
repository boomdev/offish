import {language} from "@codemirror/language";
import {ChangeSet, EditorSelection, EditorState, Prec, StateField} from "@codemirror/state";
import {Decoration, EditorView, ViewPlugin} from "@codemirror/view";

const markerPattern = /<!-- offish:(comment|insertion|deletion)-(start|end)(?: (\{[^\r\n]*?\}))? -->/g;
const metadataPattern = /^<!-- offish:review-meta (\{[^\r\n]*?\}) -->$/gm;
export const reviewMarkerText = /<!-- offish:(?:(?:comment|insertion|deletion)-(?:start|end)|review-meta)\b/;

function marker(name, data) {
    const json = data && JSON.stringify(data).replace(/--|[<>|]/g, character =>
        character === "--" ? "\\u002d\\u002d" : "\\u" + character.charCodeAt(0).toString(16).padStart(4, "0"));
    return `<!-- offish:${name}${json ? " " + json : ""} -->`;
}

function payload(json) {
    try {
        const data = JSON.parse(json ?? "{}");
        if (data && !Array.isArray(data) && typeof data === "object") return data;
    } catch { /* Leave malformed markers in source. */ }
}

function reviewDocument(doc, parser) {
    const source = doc.toString();
    if (!reviewMarkerText.test(source)) return {ranges: [], records: []};
    const tree = parser.parse(source);
    const isLiteral = from => {
        for (let node = tree.resolveInner(from, 1); node; node = node.parent) {
            if (["FencedCode", "CodeBlock", "InlineCode", "FrontMatter"].includes(node.name)) return true;
        }
        return false;
    };
    const records = new Map();
    for (const match of source.matchAll(metadataPattern)) {
        const data = payload(match[1]);
        if (typeof data?.id !== "string" || isLiteral(match.index)) continue;
        const from = match.index;
        const to = from + match[0].length;
        records.set(data.id, {data, from: source.slice(from - 2, from) === "\n\n" ? from - 2 : from, to});
    }
    const open = new Map(), ranges = [];
    for (const match of source.matchAll(markerPattern)) {
        const [raw, kind, edge, json] = match;
        const from = match.index;
        if (isLiteral(from)) continue;
        const metadata = payload(json);
        if (!metadata) continue;
        if (kind === "comment" && (typeof metadata.id !== "string" ||
            (edge === "start" && typeof metadata.text !== "string"))) continue;
        const key = kind === "comment" ? "comment:" + metadata.id : kind;
        const stack = open.get(key) ?? [];
        if (edge === "start") {
            const record = records.get(metadata.id);
            stack.push({kind, metadata: {...record?.data, ...metadata}, record, from, contentFrom: from + raw.length});
            open.set(key, stack);
        } else if (stack.length) {
            const start = stack.pop();
            ranges.push({...start, contentTo: from, to: from + raw.length});
        }
    }
    return {ranges: ranges.sort((left, right) => left.from - right.from), records: [...records.values()]};
}

export function reviewRanges(doc, parser) {
    return reviewDocument(doc, parser).ranges;
}

function metadataChange(end, newline, data) {
    return {from: end, insert: newline + newline + marker("review-meta", data)};
}

function canAppendMetadata(doc, parser) {
    const source = doc.toString() + "\n\n";
    const probe = marker("review-meta", {id: "probe"});
    return parser.parse(source + probe).resolveInner(source.length, 1).name === "CommentBlock";
}

export function commentChange(from, to, text, id, date, state, parser) {
    const metadata = {id, author: "Offish", date};
    const footer = canAppendMetadata(state.doc, parser);
    return [
        {from, insert: marker("comment-start", footer ? {id, text} : {...metadata, text})},
        {from: to, insert: marker("comment-end", {id})},
        ...(footer ? [metadataChange(state.doc.length, state.lineBreak, metadata)] : []),
    ];
}

export function resolveReviewRange(range, accept, ranges = []) {
    const removesText = range.kind !== "comment" && (range.kind === "insertion") !== accept;
    const removed = removesText ? ranges.filter(other => other !== range &&
        contains(other.from, other.to, range.from, range.to)) : [];
    const records = new Set([range, ...removed].map(other => other.record).filter(Boolean));
    const cleanup = [...records].filter(record => !ranges.some(other => other.record === record &&
        other !== range && !removed.includes(other))).map(({from, to}) => ({from, to}));
    if (removesText) {
        if (ranges.some(other => other !== range &&
            !contains(other.from, other.to, range.from, range.to) &&
            (overlaps(range.from, range.to, other.from, other.contentFrom) ||
             overlaps(range.from, range.to, other.contentTo, other.to)))) {
            return null;
        }
        return [{from: range.from, to: range.to}, ...cleanup];
    }
    return [
        {from: range.from, to: range.contentFrom},
        {from: range.contentTo, to: range.to},
        ...cleanup,
    ];
}

const contains = (from, to, start, end) => from >= start && to <= end;
const overlaps = (from, to, start, end) => from < end && to > start;

export function markdownReview(parser, {tracking, preview, blocked}) {
    const document = StateField.define({
        create: state => reviewDocument(state.doc, parser),
        update: (value, tr) => tr.docChanged ? reviewDocument(tr.newDoc, parser) : value,
    });
    const field = StateField.define({
        create: state => state.field(document).ranges,
        update: (value, tr) => tr.docChanged ? tr.state.field(document).ranges : value,
    });
    const previousBackspace = StateField.define({
        create: () => false,
        update(value, tr) {
            if (tr.reconfigured) return false;
            if (!tr.docChanged && !tr.selection) return value;
            return tr.docChanged && tr.isUserEvent("delete.backward") && tr.startState.selection.main.empty;
        },
    });
    const footer = EditorView.decorations.compute([document, language], state => preview()
        ? Decoration.set(state.field(document).records.map(({from, to}) => Decoration.replace({block: true}).range(from, to)), true)
        : Decoration.none);
    const trackingFilter = Prec.high(EditorState.transactionFilter.of(tr => {
        if (!tr.docChanged || (!tr.isUserEvent("input") && !tr.isUserEvent("delete") && !tr.isUserEvent("move")) ||
            tr.isUserEvent("input.review")) return tr;
        const recording = tracking() && !tr.isUserEvent("input.table-exit");
        if (!recording && !preview()) return tr;
        const state = tr.startState;
        const ranges = state.field(field);
        const metadata = recording ? {author: "Offish", date: new Date().toISOString()} : null;
        const extra = [], metadataEdits = [];
        const {records} = state.field(document);
        let appendMetadata;
        const addMarker = kind => {
            appendMetadata ??= canAppendMetadata(tr.newDoc, parser);
            if (!appendMetadata) return marker(kind + "-start", metadata);
            const id = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`;
            metadataEdits.push(metadataChange(tr.newDoc.length, state.lineBreak, {id, ...metadata}));
            return marker(kind + "-start", {id});
        };
        const forwardDeletes = new Set();
        let prohibited = false;
        tr.changes.iterChanges((from, to, start, end, inserted) => {
            const insertion = recording && ranges.find(range => range.kind === "insertion" &&
                contains(from, to, range.contentFrom, range.contentTo));
            const touchesProtected = ranges.some(range => range.kind === "deletion"
                ? overlaps(from, to, range.from, range.to)
                : overlaps(from, to, range.from, range.contentFrom) ||
                    overlaps(from, to, range.contentTo, range.to));
            if (touchesProtected || records.some(record => overlaps(from, to, record.from, record.to) ||
                (from === to && from > record.from && from <= record.to)) || (insertion && insertion.metadata.author !== "Offish") ||
                (recording && reviewMarkerText.test(inserted.toString()))) {
                prohibited = true;
                return;
            }
            if (!recording) return;
            // Editing an unresolved insertion changes the proposed text directly.
            if (insertion) {
                if (start === end && from === insertion.contentFrom && to === insertion.contentTo) {
                    if (insertion.record) {
                        const {from, to} = insertion.record;
                        metadataEdits.push({from: tr.changes.mapPos(from, 1), to: tr.changes.mapPos(to, 1)});
                    }
                    extra.push({
                        from: start - (insertion.contentFrom - insertion.from),
                        to: end + (insertion.to - insertion.contentTo),
                    });
                }
                return;
            }
            if (from !== to) {
                const deleted = state.sliceDoc(from, to);
                const adjacent = start === end && tr.isUserEvent("delete.backward") &&
                    state.field(previousBackspace) && state.selection.main.empty && ranges.find(range =>
                        range.kind === "deletion" && range.from === to && range.metadata.author === "Offish");
                if (adjacent) {
                    const opening = state.sliceDoc(adjacent.from, adjacent.contentFrom);
                    extra.push({from: start, to: start + opening.length, insert: opening + deleted});
                } else {
                    extra.push({from: start, insert: addMarker("deletion") + deleted + marker("deletion-end")});
                }
                if (start === end && tr.isUserEvent("delete.forward")) forwardDeletes.add(start);
            }
            if (start !== end) {
                extra.push({from: start, insert: addMarker("insertion")});
                extra.push({from: end, insert: marker("insertion-end")});
            }
        });
        if (prohibited) {
            blocked("Resolve the affected comments or changes before editing across their markers.");
            return [];
        }
        if (!extra.length) return tr;
        const changes = ChangeSet.of([...extra, ...metadataEdits], tr.newDoc.length, state.lineBreak);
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
            if (preview()) hidden.push(...state.field(document).records.map(({from, to}) => Decoration.replace({}).range(from, to)));
            for (const range of state.field(field)) {
                if (!visibleRanges.some(visible => overlaps(range.from, range.to, visible.from, visible.to))) continue;
                if (preview()) {
                    marks.push(Decoration.replace({}).range(range.from, range.contentFrom));
                    marks.push(Decoration.replace({}).range(range.contentTo, range.to));
                    hidden.push(...marks.slice(-2));
                }
                if (range.contentFrom < range.contentTo) {
                    marks.push(Decoration.mark({class: "cm-markdown-" + range.kind}).range(range.contentFrom, range.contentTo));
                }
            }
            this.decorations = Decoration.set(marks, true);
            this.atomic = Decoration.set(hidden, true);
        }
    }, {decorations: plugin => plugin.decorations, provide: plugin =>
        EditorView.atomicRanges.of(view => view.plugin(plugin)?.atomic ?? Decoration.none)});
    return {field, extensions: [document, field, previousBackspace, footer, trackingFilter, previewMarks]};
}
