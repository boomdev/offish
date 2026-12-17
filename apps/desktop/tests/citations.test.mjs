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
