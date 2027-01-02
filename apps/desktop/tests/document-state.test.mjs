import assert from "node:assert/strict";
import test from "node:test";
import {canRecoverDraft, createTabOpener, hasChanges, recoverDraft, setBase} from "../document-state.mjs";

const path = "root-0/brief.md";
function markdown(text = "Saved") {
    const item = {path, kind: "markdown"};
    setBase(item, {text, revision: "disk"});
    return item;
}

function fixture() {
    const documents = new Map(), reads = [], opened = [], displayed = [];
    const state = {epoch: 1, available: true};
    const open = createTabOpener({
        documents,
        epoch: () => state.epoch,
        available: () => state.available,
        prepare() {
            const read = Promise.withResolvers();
            reads.push(read);
            return read.promise;
        },
        opened: item => opened.push(item),
        display: (item, focus) => displayed.push({item, focus}),
    });
    return {documents, reads, opened, displayed, state, open};
}

test("duplicate opens share one read and focus the same live draft", async () => {
    const {open, reads, opened, displayed} = fixture();
    const first = open(path, "markdown", false);
    const second = open(path, "markdown", true);
    assert.equal(reads.length, 1);
    const item = markdown();
    reads[0].resolve(item);
    assert.equal(await first, item);
    item.text = "Unsaved";
    assert.equal(await second, item);
    assert.deepEqual(opened, [item]);
    assert.deepEqual(displayed, [{item, focus: true}]);
    assert.equal((await open(path, "markdown", true)).text, "Unsaved");
    assert.equal(reads.length, 1);
});

test("a delayed read cannot replace a tab installed by another operation", async () => {
    const {open, reads, opened, documents} = fixture();
    const pending = open(path, "markdown", true);
    const live = markdown();
    live.text = "In progress";
    documents.set(path, live);
    reads[0].resolve(markdown());
    assert.equal(await pending, live);
    assert.equal(documents.get(path), live);
    assert.deepEqual(opened, []);
});

test("a workspace switch separates same-path reads and preserves the newer request", async () => {
    const {open, reads, state, documents, displayed} = fixture();
    const stale = open(path, "markdown", true);
    state.epoch++;
    const fresh = open(path, "markdown", false);
    reads[0].resolve(markdown("Old workspace"));
    assert.equal(await stale, undefined);
    assert.equal(documents.size, 0);
    const again = open(path, "markdown", false);
    assert.equal(reads.length, 2);
    reads[1].resolve(markdown("Current workspace"));
    assert.equal(await fresh, await again);
    assert.equal(documents.get(path).text, "Current workspace");
    assert.equal(displayed.length, 1);
});

test("failed and cancelled opens release their pending read for retry", async () => {
    const {open, reads, state} = fixture();
    const failed = open(path);
    reads[0].reject(new Error("unavailable"));
    await assert.rejects(failed, /unavailable/);
    const cancelled = open(path);
    state.available = false;
    reads[1].resolve(markdown());
    assert.equal(await cancelled, undefined);
    state.available = true;
    const retry = open(path);
    reads[2].resolve(markdown());
    assert.equal((await retry).text, "Saved");
});

test("recovering empty text keeps the disk revision and marks the draft dirty", () => {
    const item = markdown();
    item.recovered = "";
    item.editorState = {};
    assert.ok(canRecoverDraft(item));
    assert.ok(recoverDraft(item));
    assert.equal(item.text, "");
    assert.equal(item.editorState, null);
    assert.deepEqual(item.base, {text: "Saved", revision: "disk"});
    assert.ok(hasChanges(item));
    assert.equal(canRecoverDraft(item), false);
});

test("recovery leaves live edits, reviews and read-only documents alone", () => {
    for (const change of [{text: "Local"}, {cellDraft: {original: "1", value: "2"}},
        {saving: true}, {review: {}}, {reviewBusy: true}, {readOnly: true},
        {recovered: null}, {recovered: "Saved"}]) {
        const item = {...markdown(), recovered: "Recovery", ...change};
        const before = structuredClone(item);
        assert.equal(recoverDraft(item), false);
        assert.deepEqual(item, before);
    }
});

test("new bases clear review state and respect line endings and future sheets", () => {
    const item = {kind: "sheet", path: "root-0/test.sheet", review: {}, sheetReview: {}, pendingAI: {}};
    setBase(item, {text: "version: 3\ndata:\n"});
    assert.ok(item.readOnly);
    assert.equal(item.sheetMode, "source");
    assert.equal(item.review, null);
    assert.equal(item.pendingAI, null);
    assert.equal(item.sheetReview, null);
    assert.ok(markdown("one\r\ntwo\n").readOnly);
    assert.equal(markdown("one\r\ntwo\r\n").readOnly, false);
});
