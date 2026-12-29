import assert from "node:assert/strict";
import test from "node:test";
import {fitPanes, paneWidth, toggleFocusMode, toggleSidePane} from "../layout.mjs";

test("either divider clamps to the pane minimum and preserves the editor", () => {
    assert.deepEqual(paneWidth(900, "files", 204, 800), {min: 145, max: 414, width: 414});
    assert.deepEqual(paneWidth(900, "details", 190, 100), {min: 165, max: 428, width: 165});
});

test("narrowing the window leaves both panes and the editor usable", () => {
    const {files, details} = fitPanes(700, 390, 350);
    assert.ok(files >= 145 && details >= 165);
    assert.ok(700 - files - details - 2 >= 280);
});

test("collapsed panes release their full width and reserve space for open dividers", () => {
    assert.deepEqual(fitPanes(700, 500, 530, {files: true}, 1), {files: 0, details: 419});
    assert.deepEqual(fitPanes(700, 500, 530, {details: true}, 1), {files: 419, details: 0});
    assert.deepEqual(fitPanes(700, 500, 530, {files: true, details: true}, 0), {files: 0, details: 0});
});

test("focus mode restores the side pane arrangement it replaced", () => {
    const initial = {hidden: {}, beforeFocus: null};
    const filesHidden = toggleSidePane(initial, "files");
    const focused = toggleFocusMode(filesHidden);
    assert.deepEqual(focused.hidden, {files: true, details: true});
    assert.deepEqual(toggleFocusMode(focused), filesHidden);

    const detailsShown = toggleSidePane(focused, "details");
    assert.deepEqual(detailsShown, {hidden: {files: true, details: false}, beforeFocus: null});
    const bothManuallyHidden = toggleSidePane(filesHidden, "details");
    assert.deepEqual(toggleFocusMode(bothManuallyHidden), initial);
});
