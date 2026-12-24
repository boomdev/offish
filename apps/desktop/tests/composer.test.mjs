import assert from "node:assert/strict";
import { test } from "node:test";
import { isolateHistory, redo, undo } from "@codemirror/commands";
import { createComposer, editorRange, selectionLabel, sourceExcerpt } from "../composer.mjs";

function composer(items = []) {
    const hooks = {items, index: 0, navigated: false, loading: false, onPicker(key) {
        hooks.navigated = true;
        hooks.index = (hooks.index + (key === "ArrowDown" ? 1 : -1) + hooks.items.length) % hooks.items.length;
    }, onDismiss() { hooks.items = []; }};
    const view = createComposer(hooks);
    return {view, hooks};
}

test("a spaced filename query stays open and Escape dismisses it without submitting", () => {
    const {view} = composer([]);
    view.type("Before ");
    view.type("@my file");
    assert.equal(view.mention().query, "my file");
    assert.equal(view.press("Enter"), "consumed");
    assert.equal(view.text(), "Before @my file");
    assert.equal(view.press("Escape"), "consumed");
    assert.equal(view.mention(), null);
    assert.equal(view.press("Enter"), "submit");
});

test("Space chooses only after the list has been navigated", () => {
    const {view, hooks} = composer([
        {path: "root-0/my file.md", name: "my file.md", directory: false, label: "pilot/my file.md"},
        {path: "root-0/other.md", name: "other.md", directory: false, label: "pilot/other.md"},
    ]);
    view.type("@");
    assert.equal(view.press("ArrowDown"), "consumed");
    assert.equal(hooks.navigated, true);
    assert.equal(view.press(" "), "consumed");
    assert.deepEqual(view.mentions(), [{path: "root-0/other.md", directory: false}]);
    view.type(" after");
    assert.equal(view.text(), " after");
});

test("Escape restores a pill, and a later Escape does not rewrite the draft", () => {
    const {view} = composer([{path: "root-0/brief.md", name: "brief.md", directory: false, label: "pilot/brief.md"}]);
    view.type("@br");
    assert.equal(view.press("Enter"), "consumed");
    assert.equal(view.press("ArrowLeft"), "consumed");
    assert.equal(view.tooltip(), "pilot/brief.md");
    assert.equal(view.press("F2"), "consumed");
    assert.equal(view.text(), "@brief.md");
    view.type("x");
    assert.equal(view.press("Escape"), "consumed");
    assert.equal(view.mentions()[0].path, "root-0/brief.md");
    view.type(" later");
    assert.equal(view.press("Escape"), "ignore");
    assert.equal(view.text(), " later");
    assert.equal(view.mentions()[0].path, "root-0/brief.md");
});

test("arrows enter and leave a pill and Backspace does not split an emoji", () => {
    const {view} = composer([]);
    view.type("😀");
    assert.equal(view.press("Backspace"), "ignore");
    assert.equal(view.text(), "😀");
    view.insertAttachment({kind: "file", name: "brief.md", path: "root-0/brief.md", label: "pilot/brief.md"});
    assert.equal(view.press("ArrowLeft"), "consumed");
    assert.equal(view.tooltip(), "pilot/brief.md");
    assert.equal(view.press("ArrowRight"), "consumed");
    assert.equal(view.tooltip(), "");
    assert.equal(view.mentions().length, 1);
});

test("Enter does not submit while a filename lookup is still loading", () => {
    const {view, hooks} = composer([]);
    view.type("@file");
    hooks.loading = true;
    assert.equal(view.press("Enter"), "consumed");
    assert.equal(view.text(), "@file");
});

test("Escape restores only the edited pill and a dismissed query stays dismissed", () => {
    const {view} = composer([]);
    view.insertAttachment({kind: "file", name: "test.md", path: "root-0/test.md", label: "/pilot/test.md"});
    view.type(" keep me");
    view.dispatch(view.state.update({selection: {anchor: 1}}));
    assert.equal(view.press("ArrowLeft"), "consumed");
    assert.equal(view.press("F2"), "consumed");
    view.dispatch(view.state.update({
        changes: {from: 5, to: 8, insert: ""},
        selection: {anchor: 5},
    }));
    view.type("X");
    view.dispatch(view.state.update({selection: {anchor: 2}}));
    assert.equal(view.press("Enter"), "consumed");
    assert.equal(view.press("Escape"), "consumed");
    assert.equal(view.text(), " keep me");
    assert.equal(view.mentions()[0].path, "root-0/test.md");
    assert.equal(view.tooltip(), "/pilot/test.md");
    view.type(" text");
    assert.equal(view.mention(), null);
    view.clear();
    view.type("\uFFFCp1\uFFFC");
    assert.equal(view.mentions().length, 0);
    assert.equal(view.text(), "\uFFFCp1\uFFFC");
    undo(view);
    assert.equal(view.mentions().length, 0);
});

test("undo and redo keep the attachment identity", () => {
    const {view} = composer([{path: "root-0/brief.md", name: "brief.md", directory: false, label: "pilot/brief.md"}]);
    view.type("@");
    view.press("Enter");
    assert.equal(view.mentions()[0].path, "root-0/brief.md");
    undo(view);
    assert.equal(view.mentions().length, 0);
    redo(view);
    assert.equal(view.mentions()[0].path, "root-0/brief.md");
});

test("the first of several pills can be edited with F2 and restored or replaced", () => {
    const first = {kind: "file", name: "test.md", path: "root-0/test.md"};
    const second = {kind: "file", name: "second.md", path: "root-0/second.md"};
    const replacement = {kind: "file", name: "new.md", path: "root-0/new.md"};
    const {view, hooks} = composer();
    view.insertAttachment(first);
    view.type(" keep me ");
    view.insertAttachment(second);
    view.dispatch(view.state.update({selection: {anchor: 1}}));
    view.press("ArrowLeft");
    view.press("F2");
    view.dispatch(view.state.update({changes: {from: 5, to: 8}, selection: {anchor: 5}}));
    view.press("Escape");
    assert.equal(view.text(), " keep me ");
    assert.deepEqual(view.mentions().map(item => item.path), [first.path, second.path]);
    assert.equal(view.tooltip(), first.path);

    view.press("F2");
    assert.equal(view.mention().query, first.name);
    hooks.items = [replacement];
    assert.equal(view.press("Enter"), "consumed");
    assert.equal(view.mention(), null);
    assert.equal(view.text(), " keep me ");
    assert.deepEqual(view.mentions().map(item => item.path), [replacement.path, second.path]);
});

test("clearing a draft prevents undo from restoring attachments", () => {
    const {view} = composer();
    view.insertAttachment({kind: "file", name: "test.md", path: "root-0/test.md"});
    view.dispatch(view.state.update({annotations: isolateHistory.of("full")}));
    view.clear();
    assert.equal(undo(view), false);
    assert.equal(view.text(), "");
    assert.deepEqual(view.mentions(), []);
});

test("multiple selections and file references retain order and UTF-8 prompt offsets", () => {
    const {view, hooks} = composer([]);
    view.type("Café 😀 ");
    assert.equal(view.insertAttachment({
        kind: "selection", name: "brief.md", path: "root-0/brief.md", base: "rev",
        editorFrom: 0, editorTo: 8, excerpt: "Café 😀\r\n", label: "pilot/brief.md",
    }), "");
    view.type(" and ");
    assert.equal(view.insertAttachment({kind: "selection", name: "other.md", path: "root-1/other.md",
        base: "rev2", editorFrom: 1, editorTo: 2, excerpt: "x"}), "");
    view.insertAttachment({kind: "file", name: "third.md", path: "root-0/third.md"});
    assert.deepEqual(view.requestContent(), {
        prompt: "Café 😀  and ",
        inline: [
            {kind: "selection", at: 11, path: "root-0/brief.md", base: "rev", from: 0, to: 8},
            {kind: "selection", at: 16, path: "root-1/other.md", base: "rev2", from: 1, to: 2},
            {kind: "file", at: 16, path: "root-0/third.md", directory: false},
        ],
    });
    const opened = [];
    hooks.onReveal = pill => opened.push(pill.path);
    view.press("ArrowLeft");
    assert.equal(view.press("Enter"), "consumed");
    assert.deepEqual(opened, ["root-0/third.md"]);
    assert.equal(view.mention(), null);
    const [first, second] = view.selections();
    view.markSelectionStale(second.id);
    assert.equal(view.selections()[0].stale, first.stale);
    assert.equal(view.selections()[1].stale, true);
    assert.match(selectionLabel("Café 😀 and a much longer captured passage"), /…/);
    const source = "\uFEFFCafé 😀\r\nNext";
    assert.equal(sourceExcerpt(source, 0, 8), "Café 😀\r\n");
    assert.deepEqual(editorRange(source, 1, 1 + "Café 😀\r\n".length), {from: 0, to: 8});
});

test("the composer keeps more than six workspace file mentions", () => {
    const {view} = composer();
    for (let i = 0; i < 15; i++) {
        const name = `note-${i}.md`;
        assert.equal(view.insertAttachment({kind: "file", name, path: `root-0/${name}`}), "");
    }
    assert.equal(view.mentions().length, 15);
});
