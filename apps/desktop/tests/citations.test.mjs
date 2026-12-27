import {test} from "node:test";
import assert from "node:assert/strict";
import {citationRange, paintAnswer} from "../conversation.mjs";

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

test("inline source buttons retain their verified targets and leave code, unknown markers and URLs alone", t => {
    const old = globalThis.document;
    t.after(() => globalThis.document = old);
    function element(tag) {
        return {tag, children: [], setAttribute() {}, addEventListener(type, fn) { this[type] = fn; },
            append(...items) {this.children.push(...items);}, replaceChildren(...items) {this.children = items;}};
    }
    globalThis.document = {createElement: element};
    const sources = [1, 2, 3].map(line => ({path: "root-0/a.md", line, end_line: line + 1,
        evidence: {start: line, cited: line !== 3}}));
    const reply = element("p");
    const opened = [];
    const answer = "When [Source 2], why [Source 1] and [Source 2]. [Source 3] [Source 4] `[Source 1]` [Source 1](url)";
    const remaining = paintAnswer(reply, {sources, answer}, path => path, source => opened.push(source));
    const buttons = reply.children.filter(child => child.tag === "button");
    assert.deepEqual(buttons.map(b => b.textContent), ["a.md:2–3","a.md:1–2","a.md:2–3"]);
    assert.match(buttons[0].title, /root-0\/a.md:2–3/);
    buttons.forEach(b => b.click());
    assert.deepEqual(opened, [sources[1], sources[0], sources[1]]);
    assert.equal(remaining.children.length, 2);
    assert.equal(remaining.children[1].textContent, "root-0/a.md:3–4");
    assert.equal(reply.children.find(n => n.tag === "code").textContent, "[Source 1]");
    assert.equal(paintAnswer(reply, {sources:sources.slice(0, 1), answer:"Claim [Source 1]"}, p => p, () => {}), null);
});
