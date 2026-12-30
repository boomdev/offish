import {language} from "@codemirror/language";
import {
    cursorCharLeft, cursorCharRight, deleteCharBackward, deleteCharForward, selectCharLeft, selectCharRight,
} from "@codemirror/commands";
import {ChangeSet, EditorSelection, EditorState, Prec, StateField} from "@codemirror/state";
import {Decoration, EditorView, ViewPlugin, keymap} from "@codemirror/view";

const markerPattern = /<!-- offish:(comment|insertion|deletion)-(start|end)(?: (\{[^\r\n]*?\}))? -->/g;
const metadataPattern = /^<!-- offish:review-meta (\{[^\r\n]*?\}) -->$/gm;
export const reviewMarkerText = /<!-- offish:(?:(?:comment|insertion|deletion)-(?:start|end)|review-meta)\b/;
const trackChangesMarker = "<!-- offish:track-changes -->";
export const DEFAULT_AUTHOR = "Offish User";

function trackingHeader(doc, parser) {
    const first = doc.sliceString(0, 4) === "---\n" ? parser.parse(doc.toString()).topNode.firstChild : null;
    const from = first?.name === "FrontMatter" ? first.to : 0;
    const insert = from === 0 ? trackChangesMarker + "\n\n" : "\n\n" + trackChangesMarker;
    const to = from + insert.length;
    const present = doc.sliceString(from, to) === insert &&
        (from === 0 || to === doc.length || doc.sliceString(to, to + 1) === "\n");
    return {from, to, insert, present};
}

export function trackChangesEdit(doc, lineBreak, parser, enabled) {
    const {from, to, insert, present} = trackingHeader(doc, parser);
    if (enabled === present) return [];
    return enabled ? {from, insert: insert.replaceAll("\n", lineBreak)} : {from, to};
}

export function markdownStart(source, lineBreak) {
    return source.startsWith(trackChangesMarker + lineBreak + lineBreak) ? trackChangesMarker.length + 2 : 0;
}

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

function mergeSpans(spans, boundaries) {
    const merged = [];
    for (const span of spans.sort((a, b) => a.from - b.from)) {
        const last = merged.at(-1);
        if (last && (span.from < last.to || span.from === last.to && !boundaries?.has(span.from))) {
            last.to = Math.max(last.to, span.to);
        }
        else merged.push({...span});
    }
    return merged;
}

function visibleBoundary(spans, position) {
    let low = 0, high = spans.length;
    while (low < high) {
        const middle = Math.floor((low + high) / 2);
        if (spans[middle].to < position) low = middle + 1;
        else high = middle;
    }
    const span = spans[low];
    return span && span.from <= position ? span.from : position;
}

const markerSpans = range => [
    {from: range.from, to: range.contentFrom}, {from: range.contentTo, to: range.to},
];

function reviewDocument(doc, parser) {
    const source = doc.toString();
    const header = source.includes(trackChangesMarker) ? trackingHeader(doc, parser) : null;
    const tracking = header?.present ? {from: header.from, to: header.to} : null;
    if (!reviewMarkerText.test(source)) return {ranges: [], records: [], tracking};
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
            stack.push({kind, opening: metadata, metadata: {...record?.data, ...metadata}, record, from, contentFrom: from + raw.length});
            open.set(key, stack);
        } else if (stack.length) {
            const start = stack.pop();
            ranges.push({...start, contentTo: from, to: from + raw.length});
        }
    }
    // Adjacent wrapper markers all occupy the same boundary in visible text.
    const spans = mergeSpans(ranges.flatMap(markerSpans));
    for (const range of ranges) {
        if (range.kind !== "comment") continue;
        const from = visibleBoundary(spans, range.contentFrom);
        const to = visibleBoundary(spans, range.contentTo);
        range.commentAnchor = `${from}:${to}`;
    }
    return {ranges: ranges.sort((left, right) => left.from - right.from), records: [...records.values()], tracking};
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

export function commentChange(from, to, text, id, date, state, parser, author = DEFAULT_AUTHOR) {
    const metadata = {id, author, date};
    const footer = canAppendMetadata(state.doc, parser);
    return [
        {from, insert: marker("comment-start", footer ? {id, text} : {...metadata, text})},
        {from: to, insert: marker("comment-end", {id})},
        ...(footer ? [metadataChange(state.doc.length, state.lineBreak, metadata)] : []),
    ];
}

export function editCommentChange(range, text) {
    return {from: range.from, to: range.contentFrom, insert: marker("comment-start", {...range.opening, text})};
}

export const isTrackedAI = range => range.kind !== "comment" && range.metadata.author === "AI" &&
    typeof range.metadata.id === "string" && range.metadata.id.startsWith("ai-");

export function trackedRevisionGroups(ranges) {
    const proposals = new Map();
    for (const range of ranges) {
        if (!isTrackedAI(range)) continue;
        const group = proposals.get(range.metadata.id) ?? [];
        group.push(range);
        proposals.set(range.metadata.id, group);
    }
    const result = [];
    for (const range of ranges) {
        if (range.kind === "comment") continue;
        const members = isTrackedAI(range) ? proposals.get(range.metadata.id) : null;
        if (members?.length === 2 && members[0].kind !== members[1].kind) {
            if (range !== members[0]) continue;
            const insertion = members.find(member => member.kind === "insertion");
            const kind = insertion.contentFrom === insertion.contentTo ? "deletion" : "replacement";
            result.push({...insertion, kind, members, from: members[0].from, to: members[1].to});
        } else result.push(range);
    }
    return result;
}

export function reviewGroupsAt(ranges, position) {
    const atCursor = range => position >= range.contentFrom && position <= range.contentTo;
    const comments = reviewGroups(ranges.filter(range => range.kind === "comment"), atCursor);
    const revisions = trackedRevisionGroups(ranges).filter(range => (range.members ?? [range]).some(atCursor));
    return [...comments, ...revisions.map(range => [range])].sort((a, b) => a[0].from - b[0].from);
}

export function commentGroupsIn(ranges, {from, to}) {
    if (from >= to) return [];
    return reviewGroups(ranges.filter(range => range.kind === "comment"),
        range => overlaps(from, to, range.contentFrom, range.contentTo))
        .filter(group => group.every(range => range.contentFrom < range.contentTo &&
            overlaps(from, to, range.contentFrom, range.contentTo)));
}

function reviewGroups(ranges, matches) {
    const active = new Set(ranges.filter(range => range.kind === "comment" && matches(range))
        .map(range => range.commentAnchor));
    const threads = new Map(), groups = [];
    for (const range of ranges) {
        if (range.kind !== "comment") {
            if (matches(range)) groups.push([range]);
        } else if (active.has(range.commentAnchor)) {
            if (!threads.has(range.commentAnchor)) {
                const group = [];
                threads.set(range.commentAnchor, group);
                groups.push(group);
            }
            threads.get(range.commentAnchor).push(range);
        }
    }
    const date = range => {
        const value = Date.parse(range.metadata.date);
        return Number.isFinite(value) ? value : Infinity;
    };
    for (const group of groups) group.sort((a, b) => date(a) - date(b) || a.from - b.from);
    return groups;
}

export function resolveReviewRange(range, accept, ranges = []) {
    if (range.members) {
        const changes = range.members.map(member => resolveReviewRange(member, accept, ranges));
        if (changes.some(change => !change)) return null;
        return mergeSpans(changes.flat());
    }
    const removesText = range.kind !== "comment" && (range.kind === "insertion") !== accept;
    const removed = new Set([range]);
    if (removesText) {
        const comments = commentsRemovedBy(ranges, [range]);
        for (const other of ranges) {
            if (comments.has(other) || contains(other.from, other.to, range.from, range.to)) removed.add(other);
        }
        if (ranges.some(other => other !== range &&
            !removed.has(other) &&
            (overlaps(range.from, range.to, other.from, other.contentFrom) ||
             overlaps(range.from, range.to, other.contentTo, other.to)))) {
            return null;
        }
        return mergeSpans([
            {from: range.from, to: range.to},
            ...[...comments].flatMap(markerSpans),
            ...orphanedRecords(ranges, removed).map(({from, to}) => ({from, to})),
        ]);
    }
    return [
        ...markerSpans(range),
        ...orphanedRecords(ranges, removed).map(({from, to}) => ({from, to})),
    ];
}

const contains = (from, to, start, end) => from >= start && to <= end;
const overlaps = (from, to, start, end) => from < end && to > start;

function orphanedRecords(ranges, removed) {
    if (!removed.size) return [];
    const used = new Set(ranges.filter(range => !removed.has(range)).map(range => range.record));
    return [...new Set([...removed].map(range => range.record))].filter(record => record && !used.has(record));
}

function commentsRemovedBy(ranges, deletions) {
    if (!deletions.length) return new Set();
    const affectedAnchors = new Set();
    const comments = ranges.filter(range => range.kind === "comment");
    for (const comment of comments) {
        if (deletions.some(({from, to}) =>
            overlaps(from, to, comment.contentFrom, comment.contentTo) &&
            (contains(comment.contentFrom, comment.contentTo, from, to) ||
             markerSpans(comment).some(span => overlaps(from, to, span.from, span.to))))) {
            affectedAnchors.add(comment.commentAnchor);
        }
    }
    return new Set(comments.filter(comment => affectedAnchors.has(comment.commentAnchor)));
}

export function markdownReview(parser, {tracking, preview, blocked, author = () => DEFAULT_AUTHOR}) {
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
    const trackingEnabled = state => Boolean(state.field(document).tracking);
    const metadataSpans = state => {
        const {records, tracking} = state.field(document);
        return tracking ? [tracking, ...records] : records;
    };
    const metadataBlock = Decoration.replace({block: true});
    // The leading directive ends where the first body line's decoration begins.
    const trackingBlock = Decoration.replace({block: true, inclusiveEnd: false});
    const metadata = EditorView.decorations.compute([document, language], state => {
        if (!preview()) return Decoration.none;
        const {records, tracking} = state.field(document);
        const blocks = records.map(({from, to}) => metadataBlock.range(from, to));
        if (tracking) blocks.push(trackingBlock.range(tracking.from, tracking.to));
        return Decoration.set(blocks, true);
    });
    const trackingFilter = Prec.high(EditorState.transactionFilter.of(tr => {
        const state = tr.startState;
        const header = state.field(document).tracking;
        if (!tr.docChanged && tr.selection && preview() && header?.from === 0 &&
            tr.selection.ranges.some(range => range.from < header.to)) {
            const ranges = tr.selection.ranges.map(range => range.from < header.to
                ? EditorSelection.range(Math.max(range.anchor, header.to), Math.max(range.head, header.to))
                : range);
            return [tr, {selection: EditorSelection.create(ranges, tr.selection.mainIndex)}];
        }
        if (!tr.docChanged || (!tr.isUserEvent("input") && !tr.isUserEvent("delete") && !tr.isUserEvent("move")) ||
            tr.isUserEvent("input.review")) return tr;
        const trackingOn = tracking(state);
        const recording = trackingOn && !tr.isUserEvent("input.table-exit");
        const ranges = state.field(field);
        const aiRanges = ranges.filter(isTrackedAI);
        const deletions = [];
        if (tr.isUserEvent("delete") || (tr.isUserEvent("input.type") && !tr.isUserEvent("input.type.compose"))) {
            tr.changes.iterChanges((from, to, _start, _end, inserted) => {
                if (from < to && !inserted.length) deletions.push({from, to});
            });
        }
        const removedComments = commentsRemovedBy(ranges, deletions);
        const protectMarkers = recording || preview() || removedComments.size > 0;
        const keepAdjacentEditsOutside = !trackingOn && tr.isUserEvent("input");
        if (!protectMarkers && !aiRanges.length && (!keepAdjacentEditsOutside || !ranges.length)) return tr;
        const removedRecords = recording ? [] : orphanedRecords(ranges, removedComments);
        const metadata = recording ? {author: author(), date: new Date().toISOString()} : null;
        const sameAuthor = range => range.metadata.author === metadata.author || range.metadata.author === "Offish";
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
        const movedInsertions = [];
        let prohibited = false;
        tr.changes.iterChanges((from, to, start, end, inserted) => {
            const aiInsertion = aiRanges.find(range => range.kind === "insertion" &&
                contains(from, to, range.contentFrom, range.contentTo));
            if (!aiInsertion && keepAdjacentEditsOutside && from === to && inserted.length) {
                const revision = ranges.find(range => range.kind !== "comment" &&
                    (from === range.contentFrom || from === range.contentTo));
                if (revision) {
                    // A caret at the inside edge of a hidden marker still looks adjacent in Preview.
                    const before = from === revision.contentFrom;
                    const destination = tr.changes.mapPos(before ? revision.from : revision.to, before ? 1 : -1);
                    const offset = movedInsertions.reduce((length, move) =>
                        length + (move.destination === destination ? move.end - move.start : 0), 0);
                    movedInsertions.push({start, end, destination, offset});
                    extra.push({from: start, to: end}, {from: destination, insert: inserted});
                    return;
                }
            }
            if (!protectMarkers && !aiRanges.length) return;
            const insertion = recording && ranges.find(range => range.kind === "insertion" &&
                contains(from, to, range.contentFrom, range.contentTo));
            const touchesProtected = ranges.some(range => (protectMarkers || isTrackedAI(range)) && !removedComments.has(range) && (range.kind === "deletion"
                ? overlaps(from, to, range.from, range.to)
                : overlaps(from, to, range.from, range.contentFrom) ||
                    overlaps(from, to, range.contentTo, range.to)));
            const touchesHeader = header && (overlaps(from, to, header.from, header.to) ||
                (from === to && (header.from === 0
                    ? from < header.to
                    : from > header.from && from <= header.to)));
            if (touchesHeader || touchesProtected || records.some(record => !removedRecords.includes(record) &&
                (overlaps(from, to, record.from, record.to) || (from === to && from > record.from && from <= record.to))) ||
                (insertion && insertion !== aiInsertion && !sameAuthor(insertion)) ||
                ((recording || aiRanges.length) && reviewMarkerText.test(inserted.toString()))) {
                prohibited = true;
                return;
            }
            if (aiInsertion || !recording) return;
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
                        range.kind === "deletion" && range.from === to && !isTrackedAI(range) && sameAuthor(range));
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
        if (!recording && removedComments.size) {
            const cleanup = [...[...removedComments].flatMap(markerSpans), ...removedRecords];
            extra.push(...mergeSpans(cleanup.map(({from, to}) =>
                ({from: tr.changes.mapPos(from, 1), to: tr.changes.mapPos(to, -1)}))
                .filter(({from, to}) => from < to)));
        }
        const changes = ChangeSet.of([...extra, ...metadataEdits], tr.newDoc.length, state.lineBreak);
        if (aiRanges.length) {
            const key = range => `${range.kind}:${range.metadata.id}`;
            const remaining = new Set(reviewDocument(changes.apply(tr.newDoc), parser).ranges.filter(isTrackedAI).map(key));
            if (aiRanges.some(range => !remaining.has(key(range)))) {
                blocked("This edit would hide a pending AI change. Resolve that change before changing its Markdown structure.");
                return [];
            }
        }
        if (changes.empty) return tr;
        const map = position => {
            const moved = movedInsertions.find(({start, end}) => position >= start && position <= end);
            return moved
                ? changes.mapPos(moved.destination, -1) + moved.offset + position - moved.start
                : changes.mapPos(position, forwardDeletes.has(position) ? 1 : -1);
        };
        const rangesAfter = tr.newSelection.ranges.map(range => {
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
            const marks = [], hidden = [], editableBoundaries = new Set();
            if (preview()) hidden.push(...metadataSpans(state));
            for (const range of state.field(field)) {
                if (!visibleRanges.some(visible => overlaps(range.from, range.to, visible.from, visible.to))) continue;
                if (preview()) {
                    marks.push(Decoration.replace({}).range(range.from, range.contentFrom));
                    marks.push(Decoration.replace({}).range(range.contentTo, range.to));
                    hidden.push({from: range.from, to: range.contentFrom}, {from: range.contentTo, to: range.to});
                    if (range.kind === "insertion" && isTrackedAI(range) && range.contentFrom === range.contentTo) {
                        editableBoundaries.add(range.contentFrom);
                    }
                }
                if (range.contentFrom < range.contentTo) {
                    marks.push(Decoration.mark({class: "cm-markdown-" + range.kind}).range(range.contentFrom, range.contentTo));
                }
            }
            this.decorations = Decoration.set(marks, true);
            this.atomic = Decoration.set(mergeSpans(hidden, editableBoundaries).map(({from, to}) => Decoration.replace({}).range(from, to)));
        }
    }, {decorations: plugin => plugin.decorations, provide: plugin =>
        EditorView.atomicRanges.of(view => view.plugin(plugin)?.atomic ?? Decoration.none)});
    const moveNearMarker = command => view => {
        if (view.composing || !preview()) return false;
        const {head} = view.state.selection.main;
        let nearby = false;
        view.plugin(previewMarks)?.atomic.between(Math.max(0, head - 1), Math.min(view.state.doc.length, head + 1), () => {
            nearby = true;
            return false;
        });
        return nearby && command(view);
    };
    const markerKeys = Prec.high(keymap.of([
        {key: "ArrowLeft", run: moveNearMarker(cursorCharLeft), shift: moveNearMarker(selectCharLeft)},
        {key: "ArrowRight", run: moveNearMarker(cursorCharRight), shift: moveNearMarker(selectCharRight)},
        {key: "Backspace", run: view => deleteCommentSelection(view, deleteCharBackward)},
        {key: "Delete", run: view => deleteCommentSelection(view, deleteCharForward)},
    ]));
    function deleteCommentSelection(view, command) {
        return !view.composing && !view.state.readOnly &&
            commentsRemovedBy(view.state.field(field), view.state.selection.ranges.filter(range => !range.empty)).size > 0 &&
            command(view);
    }
    const hiddenSpans = state => mergeSpans([
        ...metadataSpans(state), ...state.field(field).flatMap(markerSpans),
    ]);
    const clipboardText = (text, state) => {
        const {from, to} = state.selection.main;
        if (!preview() || from === to || text !== state.sliceDoc(from, to)) return text;
        const markers = mergeSpans(state.field(field).filter(isTrackedAI).flatMap(markerSpans));
        let copied = "", start = from;
        for (const span of markers) {
            if (!overlaps(from, to, span.from, span.to)) continue;
            copied += state.sliceDoc(start, Math.max(start, span.from));
            start = Math.min(to, span.to);
        }
        return copied + state.sliceDoc(start, to);
    };
    return {field, trackingEnabled, hiddenSpans, clipboardText, extensions: [document, field, previousBackspace,
        metadata, trackingFilter, previewMarks, markerKeys, EditorView.clipboardOutputFilter.of(clipboardText)]};
}
