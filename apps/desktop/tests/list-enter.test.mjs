import assert from "node:assert/strict";
import test from "node:test";
import {listEnter, listTab} from "../list-enter.mjs";

function apply(text, caret) {
    const edit = listEnter(text, caret);
    if (!edit) return null;
    const next = text.slice(0, edit.from) + edit.insert + text.slice(edit.to);
    return {text: next, caret: edit.caret, edit};
}

test("enter continues dash, star, and plus items", () => {
    for (const bullet of ["-", "*", "+"]) {
        const text = `${bullet} alpha`;
        const result = apply(text, text.length);
        assert.deepEqual(result, {text: `${bullet} alpha\n${bullet} `, caret: text.length + 1 + bullet.length + 1, edit: result.edit});
        assert.equal(result.text[result.caret - 2], bullet);
        assert.equal(result.text[result.caret - 1], " ");
    }
});

test("enter splits item text onto the next sibling", () => {
    const text = "- hello";
    const caret = text.indexOf("l");
    const result = apply(text, caret);
    assert.equal(result.text, "- he\n- llo");
    assert.equal(result.caret, "- he\n- ".length);
});

test("enter after an item keeps its nested block with that item", () => {
    const text = "- alpha\n  more\n- beta";
    const caret = "- alpha".length;
    const result = apply(text, caret);
    assert.equal(result.text, "- alpha\n  more\n- \n- beta");
    assert.equal(result.caret, "- alpha\n  more\n- ".length);
});

test("enter on an empty top-level marker clears that line", () => {
    for (const line of ["- ", "* ", "+ ", "1. "]) {
        const result = apply(`${line}\nnext`, line.length);
        assert.equal(result.text, "\nnext");
        assert.equal(result.caret, 0);
    }
});

test("enter on an empty nested marker outdents one level", () => {
    const text = "- parent\n  - \n- sibling";
    const caret = "- parent\n  - ".length;
    const result = apply(text, caret);
    assert.equal(result.text, "- parent\n- \n- sibling");
    assert.equal(result.caret, "- parent\n- ".length);

    const numbered = "1. parent\n   1. \n2. next";
    const at = "1. parent\n   1. ".length;
    const outdented = apply(numbered, at);
    assert.equal(outdented.text, "1. parent\n2. \n3. next");
    assert.equal(outdented.caret, "1. parent\n2. ".length);
});

test("enter continues a numbered list and renumbers later siblings", () => {
    const text = "1. alpha\n2. beta";
    const result = apply(text, "1. alpha".length);
    assert.equal(result.text, "1. alpha\n2. \n3. beta");
    assert.equal(result.caret, "1. alpha\n2. ".length);

    const nested = "1. alpha\n   - child\n2. beta";
    const afterChild = apply(nested, "1. alpha".length);
    assert.equal(afterChild.text, "1. alpha\n   - child\n2. \n3. beta");
    assert.equal(afterChild.caret, "1. alpha\n   - child\n2. ".length);
});

function applyTab(text, caret) {
    const edit = listTab(text, caret);
    if (!edit) return null;
    return {text: text.slice(0, edit.from) + edit.insert + text.slice(edit.to), caret: edit.caret};
}

test("tab indents an empty list marker one level", () => {
    const top = applyTab("- ", 2);
    assert.equal(top.text, "  - ");
    assert.equal(top.caret, top.text.length);
    const nested = applyTab("  - ", 4);
    assert.equal(nested.text, "    - ");
    assert.equal(nested.caret, nested.text.length);
    assert.equal(listTab("- item", 2), null);
});

test("enter outside a list leaves the text unchanged", () => {
    assert.equal(listEnter("hello", 5), null);
    assert.equal(listEnter("-no-space", 3), null);
});
