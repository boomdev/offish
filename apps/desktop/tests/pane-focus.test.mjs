import assert from "node:assert/strict";
import test from "node:test";
import {ancestorFolders, detailsEntry, paneDestination, tabCycleIndex} from "../pane-focus.mjs";

test("horizontal navigation treats both resize dividers as separate stops", () => {
    const order = ["files", "files-divider", "editor", "details-divider", "details"];
    for (let index = 0; index < order.length; index++) {
        assert.equal(paneDestination(order[index], "editor", "ArrowLeft"), order[index - 1] ?? null);
        assert.equal(paneDestination(order[index], "editor", "ArrowRight"), order[index + 1] ?? null);
    }
});

test("alt right into the conversation pane lands in the chat box", () => {
    assert.equal(detailsEntry("ArrowRight", true), "prompt");
    assert.equal(detailsEntry("ArrowRight", false), null);
    assert.equal(detailsEntry("ArrowDown", true), null);
});

test("menu navigation returns to the previous workspace stop", () => {
    assert.equal(paneDestination("details-divider", "editor", "ArrowUp"), "menu");
    assert.equal(paneDestination("menu", "details-divider", "ArrowDown"), "details-divider");
    assert.equal(paneDestination("editor", "details-divider", "ArrowDown"), null);
});

test("revealing an open document expands every containing folder", () => {
    assert.deepEqual(ancestorFolders("Notes/pilot/brief.md"), ["Notes", "Notes/pilot"]);
    assert.deepEqual(ancestorFolders("brief.md"), []);
});

test("tab cycling follows display order and wraps in both directions", () => {
    assert.deepEqual([0, 1, 2].map(index => tabCycleIndex(index, 3, false)), [1, 2, 0]);
    assert.deepEqual([0, 1, 2].map(index => tabCycleIndex(index, 3, true)), [2, 0, 1]);
    assert.equal(tabCycleIndex(-1, 0, false), null);
    assert.equal(tabCycleIndex(0, 1, true), null);
});
