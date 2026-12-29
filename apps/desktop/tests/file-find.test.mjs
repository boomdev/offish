import assert from "node:assert/strict";
import {test} from "node:test";
import {textMatches} from "../file-find.mjs";

test("find matches literal Unicode text at editor offsets", () => {
    assert.deepEqual(textMatches("😀 É.[x] and é.[X]", "é.[x]"), [
        {from: 3, to: 8}, {from: 13, to: 18},
    ]);
    assert.deepEqual(textMatches("Some text", ""), []);
});

test("find skips Markdown review metadata and keeps adjacent visible matches", () => {
    assert.deepEqual(textMatches("hit <!-- hit -->hit", "hit", [{from: 4, to: 16}]), [
        {from: 0, to: 3}, {from: 16, to: 19},
    ]);
});
