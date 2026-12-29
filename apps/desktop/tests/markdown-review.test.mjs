import assert from "node:assert/strict";
import test from "node:test";
import {EditorState} from "@codemirror/state";
import {history, undo} from "@codemirror/commands";
import {previewLanguage} from "../markdown-preview.mjs";
import {
    commentChange, commentGroupsIn, editCommentChange, markdownReview, resolveReviewRange, reviewGroupsAt, reviewRanges,
} from "../markdown-review.mjs";
import {tocContents} from "../markdown-toc.mjs";
import {tableExit} from "../markdown-table.mjs";

const parser = previewLanguage.parser;
const date = "2026-01-02T03:04:05.000Z";

test("the contents list follows Markdown headings and excludes code, quotes and metadata", () => {
    const source = "---\ntitle: Ignored\n---\n\n<!-- offish:toc -->\n\n# <u>First</u> **title**\n\n" +
        "> # Quote\n\n```\n# Example\n<!-- offish:toc -->\n```\n\nSubheading\n----------\n\n## Subheading\n";
    const state = EditorState.create({doc: source});
    const {entries, placeholders} = tocContents(state.doc, parser);
    assert.deepEqual(entries.map(({title, depth}) => [title, depth]), [
        ["First title", 1], ["Subheading", 2], ["Subheading", 2],
    ]);
    assert.equal(placeholders.length, 1);
    assert.notEqual(entries[1].from, entries[2].from);
});

test("comments preserve exact Unicode anchors and encode delimiters safely", () => {
    const start = EditorState.create({doc: "A😀 chosen | tail"});
    const note = "check | this --> < &\nnext line";
    const doc = start.update({changes: commentChange(4, 10, note, "unique", date, start, parser)}).state.doc;
    const [range] = reviewRanges(doc, parser);
    assert.equal(doc.sliceString(range.contentFrom, range.contentTo), "chosen");
    assert.equal(range.metadata.text, note);
    assert.doesNotMatch(doc.sliceString(range.from, range.contentFrom - 4), /\||-->/);
    const changed = EditorState.create({doc}).update({changes: resolveReviewRange(range, true)});
    assert.equal(changed.newDoc.toString(), start.doc.toString());
    const fenced = EditorState.create({doc: "```\n" + doc + "\n```"});
    assert.deepEqual(reviewRanges(fenced.doc, parser), []);
});

test("comments on the same visible text group by creation date and can be edited independently", () => {
    let state = EditorState.create({doc: "Before highlighted text after"});
    const add = (from, to, text, id, created) => {
        state = state.update({changes: commentChange(from, to, text, id, created, state, parser)}).state;
    };
    add(7, 23, "Created later", "later", "2026-02-02T03:04:05.000Z");
    const [later] = reviewRanges(state.doc, parser);
    add(later.contentFrom, later.contentTo, "Created earlier", "earlier", date);
    const earlier = reviewRanges(state.doc, parser).find(range => range.metadata.id === "earlier");
    add(earlier.contentFrom + 1, earlier.contentTo, "Shorter anchor", "shorter", date);
    const groups = reviewGroupsAt(reviewRanges(state.doc, parser), state.doc.toString().indexOf("ighlighted") + 1);
    assert.deepEqual(groups.map(group => group.map(range => range.metadata.id)), [["earlier", "later"], ["shorter"]]);
    const corrected = "Edited | body -->";
    state = state.update({changes: editCommentChange(groups[0][0], corrected)}).state;
    const editedRanges = reviewRanges(state.doc, parser);
    const edited = editedRanges.find(range => range.metadata.id === "earlier");
    assert.equal(edited.metadata.text, corrected);
    assert.equal(edited.metadata.date, date);
    assert.equal(edited.metadata.author, "Offish");
    assert.equal(reviewGroupsAt(editedRanges, state.doc.toString().indexOf("ighlighted"))[0].length, 2);
    state = state.update({changes: resolveReviewRange(edited, true, editedRanges)}).state;
    assert.deepEqual(reviewRanges(state.doc, parser).map(range => range.metadata.id), ["later", "shorter"]);
    assert.match(state.sliceDoc(), /ighlighted text/);
});

test("comment selection finds each intersecting anchor once", () => {
    let state = EditorState.create({doc: "Before first and second after"});
    function add(from, to, id) {
        state = state.update({changes: commentChange(from, to, id, id, date, state, parser)}).state;
    }

    add(7, 12, "first");
    const [original] = reviewRanges(state.doc, parser);
    add(original.contentFrom, original.contentTo, "reply");
    const second = state.sliceDoc().indexOf("second");
    add(second, second + 6, "second");
    const ranges = reviewRanges(state.doc, parser);
    const first = ranges.find(range => range.metadata.id === "reply").contentFrom;
    const last = ranges.find(range => range.metadata.id === "second");
    const groups = (from, to) => commentGroupsIn(ranges, {from, to})
        .map(thread => thread.map(range => range.metadata.id));
    assert.deepEqual(groups(first + 1, first + 3), [["first", "reply"]]);
    assert.deepEqual(groups(0, first + 1), [["first", "reply"]]);
    assert.deepEqual(groups(first + 5, last.from), []);
    assert.deepEqual(groups(0, last.contentFrom + 1), [["first", "reply"], ["second"]]);
});

function trackedState(doc) {
    const review = markdownReview(parser, {tracking: () => true, preview: () => false, blocked() {}});
    return {
        review,
        state: EditorState.create({
            doc, extensions: [EditorState.lineSeparator.of("\r\n"), review.extensions],
        }),
    };
}

test("deleting an annotated selection removes its comment group and footers in one undo", () => {
    const review = markdownReview(parser, {tracking: () => false, preview: () => true, blocked: assert.fail});
    const original = EditorState.create({doc: "Keep Remove this please Tail"});
    let annotated = original.update({changes: commentChange(12, 16, "First", "first", date, original, parser)}).state;
    const [range] = reviewRanges(annotated.doc, parser);
    annotated = annotated.update({
        changes: commentChange(range.contentFrom, range.contentTo, "Second", "second", date, annotated, parser),
    }).state;
    const state = EditorState.create({doc: annotated.doc, extensions: [history(), review.extensions]});
    const deleted = state.update({
        changes: {from: state.sliceDoc().indexOf("Remove"), to: state.sliceDoc().indexOf("Tail")}, userEvent: "delete.selection",
    }).state;
    assert.equal(deleted.sliceDoc(), "Keep Tail");
    const editor = {state: deleted, dispatch(tr) { editor.state = tr.state; }};
    assert.ok(undo(editor));
    assert.equal(editor.state.sliceDoc(), state.sliceDoc());
    assert.equal(editor.state.field(review.field).length, 2);
    const all = editor.state.update({
        changes: {from: 0, to: editor.state.doc.length}, userEvent: "delete.selection",
    }).state;
    assert.equal(all.sliceDoc(), "");
});

test("deleting part of an anchor locally preserves the note, while crossing its marker removes it", () => {
    const review = markdownReview(parser, {tracking: () => false, preview: () => true, blocked: assert.fail});
    const original = EditorState.create({doc: "Keep marker tail", extensions: review.extensions});
    const state = original.update({
        changes: commentChange(5, 11, "Note", "note", date, original, parser), userEvent: "input.review",
    }).state;
    const [range] = state.field(review.field);
    const inside = state.update({
        changes: {from: range.contentFrom + 1, to: range.contentFrom + 2}, userEvent: "input.type",
    }).state;
    assert.equal(inside.field(review.field)[0].metadata.text, "Note");
    const across = state.update({changes: {from: 0, to: range.contentFrom + 3}, userEvent: "delete.forward"}).state;
    assert.equal(across.sliceDoc(), "ker tail");
    assert.equal(across.field(review.field).length, 0);
});

test("accepting a tracked deletion removes its comment while rejecting it restores the text and comment", () => {
    const {state: original, review} = trackedState("Keep marker tail");
    const source = original.update({
        changes: commentChange(5, 11, "Note", "note", date, original, parser), userEvent: "input.review",
    }).state;
    const [comment] = source.field(review.field);
    for (const [from, to, result] of [
        [comment.contentFrom, comment.contentTo, "Keep  tail"],
        [0, comment.contentFrom + 3, "ker tail"],
    ]) {
        const proposal = source.update({changes: {from, to}, userEvent: "delete.selection"}).state;
        const ranges = proposal.field(review.field);
        assert.ok(ranges.some(range => range.kind === "comment"));
        const deletion = ranges.find(range => range.kind === "deletion");
        assert.ok(deletion);
        const accepted = proposal.update({changes: resolveReviewRange(deletion, true, ranges), userEvent: "input.review"}).state;
        assert.equal(accepted.sliceDoc(), result);
        const rejected = proposal.update({changes: resolveReviewRange(deletion, false, ranges), userEvent: "input.review"}).state;
        assert.equal(rejected.sliceDoc(), source.sliceDoc());
    }
});

test("tracked replacement retains both texts and independently accepts or rejects each range", () => {
    const {state, review} = trackedState("First 😀 line\r\nTail");
    const edit = state.update({
        changes: {from: 6, to: 8, insert: "example"},
        selection: {anchor: 13}, userEvent: "input",
    }).state;
    const ranges = edit.field(review.field);
    assert.deepEqual(ranges.map(range => [range.kind,
        edit.sliceDoc(range.contentFrom, range.contentTo)]), [["deletion", "😀"], ["insertion", "example"]]);
    assert.equal(edit.selection.main.head, ranges[1].contentTo);
    for (const [accept, expected] of [[true, "First example line\r\nTail"], [false, state.sliceDoc()]]) {
        const changes = ranges.flatMap(range => resolveReviewRange(range, accept));
        assert.equal(edit.update({changes, userEvent: "input.review"}).state.sliceDoc(), expected);
    }
});

test("continued typing inside a proposed insertion does not add nested revisions", () => {
    const {state, review} = trackedState("Start ");
    const insert = (view, from, text) => view.update({
        changes: {from, insert: text}, selection: {anchor: from + text.length}, userEvent: "input.type",
    }).state;
    const first = insert(state, state.doc.length, "A");
    const next = insert(first, first.selection.main.head, "B");
    const ranges = next.field(review.field);
    assert.equal(ranges.length, 1);
    assert.equal(next.sliceDoc(ranges[0].contentFrom, ranges[0].contentTo), "AB");
});

test("the paragraph separator from a table exit leaves new prose tracked", () => {
    const table = "| A |\r\n| --- |\r\n| B |";
    const {state, review} = trackedState(table);
    const exited = state.update(tableExit(state, 3, 1)).state;
    assert.equal(exited.sliceDoc(), table + "\r\n\r\n");
    assert.equal(exited.field(review.field).length, 0);
    const typed = exited.update({
        changes: {from: exited.selection.main.head, insert: "Next paragraph"},
        userEvent: "input.type",
    }).state;
    const [range] = typed.field(review.field);
    assert.equal(typed.sliceDoc(range.contentFrom, range.contentTo), "Next paragraph");
});

test("tracking a CRLF-spanning edit keeps line separators and remains rejectable", () => {
    const {state, review} = trackedState("First part\r\nSecond part");
    const edit = state.update({changes: {from: 6, to: 17, insert: "new\r\ntext"}, userEvent: "input.paste"}).state;
    const ranges = edit.field(review.field);
    const rejected = edit.update({changes: ranges.flatMap(range => resolveReviewRange(range, false)), userEvent: "input.review"});
    assert.equal(rejected.state.sliceDoc(), state.sliceDoc());
    assert.match(edit.sliceDoc(), /new\r\ntext/);
});

test("consecutive Backspaces share one deletion and one footer record", () => {
    const {state, review} = trackedState("First 😀 line");
    const backspace = (before, from, to) => before.update({
        changes: {from, to}, selection: {anchor: from}, userEvent: "delete.backward",
    }).state;
    const at = state.update({selection: {anchor: 9}}).state;
    const first = backspace(at, 8, 9);
    const second = backspace(first, 6, 8);
    const [range] = second.field(review.field);
    assert.equal(second.field(review.field).length, 1);
    assert.equal(second.sliceDoc(range.contentFrom, range.contentTo), "😀 ");
    assert.equal(second.selection.main.head, range.from);
    assert.equal(second.sliceDoc().match(/offish:review-meta/g).length, 1);
    assert.equal(range.metadata.author, "Offish");
    assert.doesNotMatch(second.sliceDoc(range.from, range.contentFrom), /author|date/);
    const rejected = second.update({changes: resolveReviewRange(range, false), userEvent: "input.review"});
    assert.equal(rejected.newDoc.toString(), state.doc.toString());
    const moved = second.update({selection: {anchor: 3}}).state;
    assert.equal(backspace(moved, 2, 3).field(review.field).length, 2);
});

test("erasing a whole unresolved insertion cleans up its footer record", () => {
    const {state, review} = trackedState("Start ");
    const end = state.doc.length;
    const inserted = state.update({changes: {from: end, insert: "x"}, userEvent: "input.type"}).state;
    const [range] = inserted.field(review.field);
    const erased = inserted.update({
        changes: {from: range.contentFrom, to: range.contentTo}, userEvent: "delete.backward",
    }).state;
    assert.equal(erased.sliceDoc(), state.sliceDoc());
});

test("annotations before an unclosed fence retain metadata outside the literal region", () => {
    const start = EditorState.create({doc: "Text here\n\n```\nliteral"});
    const doc = start.update({changes: commentChange(0, 4, "Note", "id", date, start, parser)}).newDoc;
    const [range] = reviewRanges(doc, parser);
    assert.equal(range.metadata.date, date);
    assert.doesNotMatch(doc.toString(), /offish:review-meta/);
});
