import {test} from "node:test";
import assert from "node:assert/strict";
import {citationRange, paintCitations} from "../conversation.mjs";

test("citation boundaries use UTF-8 bytes and editor units", () => {
    const disk = {revision:"a", text:"😀\r\néabc"};
    const span = {revision:"a", start:6, end:8};
    assert.deepEqual(citationRange(disk,span), {anchor:3,head:4});
    for (const start of [2,5,-1,9]) assert.throws(() => citationRange(disk,{...span,start}));
    assert.throws(() => citationRange({...disk,revision:"moved"},span));
});

test("citations align with the editor after a BOM, CRLF and a long UTF-8 passage", () => {
    const prefix = "\uFEFF# Heading\r\n" + "é".repeat(30000);
    const passage = "Last 😀 clause\uFEFF.\r\n";
    const text = prefix + passage;
    const disk = {revision: "saved", text};
    const bytes = value => new TextEncoder().encode(value).length;
    const span = {revision: disk.revision, start: bytes(prefix), end: bytes(text)};
    const {anchor, head} = citationRange(disk, span);
    const editorText = text.slice(1).replaceAll("\r\n", "\n");
    assert.equal(editorText.slice(anchor, head), passage.replace("\r\n", "\n"));
    assert.equal(head, editorText.length);
    assert.throws(() => citationRange(disk, {...span, start: 0, end: 3}));
});

test("two citations in one file have independent native button targets", t => {
    const old = globalThis.document;
    t.after(() => globalThis.document = old);
    globalThis.document = {createElement(tag) {
        assert.equal(tag,"button");
        return {addEventListener(type,fn){this[type]=fn;}, focus(){this.focused=true;}};
    }};
    const buttons = [];
    const sources = [1,2].map(start => ({path:"a.md",line:1,evidence:{start,cited:true}}));
    paintCitations({append:b=>buttons.push(b)}, {sources}, "Sources", (source,button) => {
        assert.equal(source,sources[1]);
        button.focus();
    });
    buttons[1].click();
    assert.equal(buttons[1].focused,true);
    assert.equal(buttons[0].textContent,"Source 1");
});
