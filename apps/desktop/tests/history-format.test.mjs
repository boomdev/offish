import assert from "node:assert/strict";
import test from "node:test";
import {formatParts} from "../history-format.mjs";

test("chat history keeps newlines and emphasis without treating links as file pills", () => {
    assert.deepEqual(formatParts("Line one\nLine two"), [
        {type: "text", text: "Line one"},
        {type: "break"},
        {type: "text", text: "Line two"},
    ]);
    assert.deepEqual(formatParts("See **bold** and *italic* `code`."), [
        {type: "text", text: "See "},
        {type: "strong", text: "bold"},
        {type: "text", text: " and "},
        {type: "em", text: "italic"},
        {type: "text", text: " "},
        {type: "code", text: "code"},
        {type: "text", text: "."},
    ]);
    assert.deepEqual(formatParts("Read [the note](https://example.test/a)."), [
        {type: "text", text: "Read [the note](https://example.test/a)."},
    ]);
});

test("saved file and selection citations render as pills", () => {
    assert.deepEqual(formatParts("Use [Notes/brief.md] and [Notes/brief.md/] at [Notes/brief.md l12]."), [
        {type: "text", text: "Use "},
        {type: "pill", text: "Notes/brief.md"},
        {type: "text", text: " and "},
        {type: "pill", text: "Notes/brief.md/"},
        {type: "text", text: " at "},
        {type: "pill", text: "Notes/brief.md · 12"},
        {type: "text", text: "."},
    ]);
    assert.deepEqual(formatParts("Keep [note] and `[Notes/brief.md]`."), [
        {type: "text", text: "Keep [note] and "},
        {type: "code", text: "[Notes/brief.md]"},
        {type: "text", text: "."},
    ]);
});

test("fenced code keeps its newlines", () => {
    assert.deepEqual(formatParts("Before\n```\nalpha\nbeta\n```\nAfter"), [
        {type: "text", text: "Before"},
        {type: "break"},
        {type: "codeblock", text: "alpha\nbeta"},
        {type: "break"},
        {type: "text", text: "After"},
    ]);
});
