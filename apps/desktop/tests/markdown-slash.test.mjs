import test from "node:test";
import assert from "node:assert/strict";
import {EditorState} from "@codemirror/state";
import {matchingSlashCommands, slashCommands, slashInsertion, slashMatch} from "../markdown-slash.mjs";

test("slash commands cover common Markdown structures and Offish TOC", () => {
    assert.deepEqual(slashCommands.filter(command => command.group === "Headings").map(command => command.insert),
        ["# ", "## ", "### ", "#### ", "##### ", "###### "]);
    for (const match of ["bold", "italic", "strike", "code", "link", "table", "bullet", "number", "quote", "fence"]) {
        assert.ok(slashCommands.some(command => command.match === match), `${match} command is available`);
    }
    assert.equal(slashCommands.find(command => command.match === "toc").insert, "<!-- offish:toc -->");
});

test("slash command filtering searches names and aliases", () => {
    assert.deepEqual(matchingSlashCommands("h2").map(command => command.label), ["Heading 2"]);
    assert.deepEqual(matchingSlashCommands("toc").map(command => command.label), ["Table of contents"]);
    assert.deepEqual(matchingSlashCommands("formatting").map(command => command.label),
        ["Bold", "Italic", "Strikethrough", "Inline code"]);
});

test("slash filtering ranks exact and prefix matches before substring matches", () => {
    assert.deepEqual(matchingSlashCommands("code").map(command => command.label), ["Inline code", "Code block"]);
    assert.deepEqual(matchingSlashCommands("table").map(command => command.label), ["Table", "Table of contents"]);
});

test("slash trigger is limited to the current line and empty selection", () => {
    const state = EditorState.create({doc: "Text\n/hea", selection: {anchor: 9}});
    assert.deepEqual(slashMatch(state), {from: 5, to: 9, query: "hea"});
    const spaced = EditorState.create({doc: "Text /link", selection: {anchor: 10}});
    assert.deepEqual(slashMatch(spaced), {from: 5, to: 10, query: "link"});
    const selected = EditorState.create({doc: "/link", selection: {anchor: 1, head: 5}});
    assert.equal(slashMatch(selected), null);
    const embedded = EditorState.create({doc: "path/link", selection: {anchor: 9}});
    assert.equal(slashMatch(embedded), null);
});

test("slash trigger can follow a tracking marker without consuming it", () => {
    const doc = "<!-- offish:track id=1 -->/toc";
    const state = EditorState.create({doc, selection: {anchor: doc.length}});
    const match = slashMatch(state);
    assert.deepEqual(match, {from: doc.indexOf("/"), to: doc.length, query: "toc"});
    const result = slashInsertion(state, slashCommands.find(command => command.match === "toc"), match);
    assert.equal(doc.slice(result.from, result.to), "/toc");
    assert.ok(result.insert.startsWith("\n\n<!-- offish:toc -->\n\n"));
});

test("block commands split mid-line and keep following text in the new block", () => {
    const doc = "intro /h1 heading text";
    const slash = doc.indexOf("/h1");
    const state = EditorState.create({doc, selection: {anchor: slash + 3}});
    const match = slashMatch(state);
    const result = slashInsertion(state, slashCommands[0], match);
    const updated = doc.slice(0, result.from) + result.insert + doc.slice(result.to);
    assert.equal(updated, "intro \n# heading text");
    assert.equal(result.cursor, "intro \n# ".length);
});

test("table and fenced block insertions split both sides of inline text", () => {
    const doc = "before /table after";
    const slash = doc.indexOf("/table");
    const state = EditorState.create({doc, selection: {anchor: slash + 6}});
    const result = slashInsertion(state, slashCommands.find(command => command.match === "table"), slashMatch(state));
    const updated = doc.slice(0, result.from) + result.insert + doc.slice(result.to);
    assert.match(updated, /^before \n\n\| Column 1 \| Column 2 \|/);
    assert.match(updated, /\|  \|  \|\n\n after$/);
});
