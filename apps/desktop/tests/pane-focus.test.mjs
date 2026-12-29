import assert from "node:assert/strict";
import test from "node:test";
import {ancestorFolders, detailsEntry, paneDestination, tabCycleIndex} from "../pane-focus.mjs";

test("alt left and right skip resize dividers and land on panes", () => {
    assert.equal(paneDestination("files", "editor", "ArrowRight"), "editor");
    assert.equal(paneDestination("files-divider", "editor", "ArrowRight"), "editor");
    assert.equal(paneDestination("editor", "files", "ArrowRight"), "details");
    assert.equal(paneDestination("details-divider", "editor", "ArrowRight"), "details");
    assert.equal(paneDestination("details", "editor", "ArrowRight"), null);
    assert.equal(paneDestination("details", "editor", "ArrowLeft"), "editor");
    assert.equal(paneDestination("details-divider", "editor", "ArrowLeft"), "editor");
    assert.equal(paneDestination("editor", "details", "ArrowLeft"), "files");
    assert.equal(paneDestination("files-divider", "editor", "ArrowLeft"), "files");
    assert.equal(paneDestination("files", "editor", "ArrowLeft"), null);
});

test("alt shift left and right land on resize dividers", () => {
    assert.equal(paneDestination("files", "editor", "ArrowRight", true), "files-divider");
    assert.equal(paneDestination("files-divider", "editor", "ArrowRight", true), "details-divider");
    assert.equal(paneDestination("editor", "files", "ArrowRight", true), "details-divider");
    assert.equal(paneDestination("details", "editor", "ArrowLeft", true), "details-divider");
    assert.equal(paneDestination("details-divider", "editor", "ArrowLeft", true), "files-divider");
    assert.equal(paneDestination("editor", "details", "ArrowLeft", true), "files-divider");
    assert.equal(paneDestination("files", "editor", "ArrowLeft", true), null);
    assert.equal(paneDestination("details", "editor", "ArrowRight", true), null);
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

test("keyboard navigation skips hidden panes and can still reach their toggles", () => {
    const hidden = {files: true, details: true};
    assert.equal(paneDestination("editor", "editor", "ArrowLeft", false, hidden), null);
    assert.equal(paneDestination("editor", "editor", "ArrowRight", false, hidden), null);
    assert.equal(paneDestination("editor", "editor", "ArrowLeft", true, hidden), "files-divider");
    assert.equal(paneDestination("editor", "editor", "ArrowRight", true, hidden), "details-divider");
    assert.equal(paneDestination("menu", "details", "ArrowDown", false, hidden), "editor");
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
