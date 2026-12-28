import assert from "node:assert/strict";
import test from "node:test";
import {EditorState} from "@codemirror/state";
import {previewLanguage} from "../markdown-preview.mjs";
import {commentChange, markdownReview, resolveReviewRange, reviewRanges} from "../markdown-review.mjs";
import {tocContents} from "../markdown-toc.mjs";

const parser = previewLanguage.parser;
const date = "2026-01-02T03:04:05.000Z";

test("the contents list follows Markdown headings and excludes code, quotes and metadata", () => {
    const source = "---\ntitle: Ignored\n---\n\n<!-- offish:toc -->\n\n# First **title**\n\n" +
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
    const doc = start.update({changes: commentChange(4, 10, note, "unique", date)}).state.doc;
    const [range] = reviewRanges(doc, parser);
    assert.equal(doc.sliceString(range.contentFrom, range.contentTo), "chosen");
    assert.equal(range.metadata.text, note);
    assert.doesNotMatch(doc.sliceString(range.from, range.contentFrom - 4), /\||-->/);
    const changed = EditorState.create({doc}).update({changes: resolveReviewRange(range, true)});
    assert.equal(changed.newDoc.toString(), start.doc.toString());
    const fenced = EditorState.create({doc: "```\n" + doc + "\n```"});
    assert.deepEqual(reviewRanges(fenced.doc, parser), []);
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

test("tracking a CRLF-spanning edit keeps line separators and remains rejectable", () => {
    const {state, review} = trackedState("First part\r\nSecond part");
    const edit = state.update({changes: {from: 6, to: 17, insert: "new\r\ntext"}, userEvent: "input.paste"}).state;
    const ranges = edit.field(review.field);
    const rejected = edit.update({changes: ranges.flatMap(range => resolveReviewRange(range, false)), userEvent: "input.review"});
    assert.equal(rejected.state.sliceDoc(), state.sliceDoc());
    assert.match(edit.sliceDoc(), /new\r\ntext/);
});
