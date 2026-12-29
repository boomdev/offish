import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import test from "node:test";
import {syntaxTree} from "@codemirror/language";
import {Compartment, EditorState} from "@codemirror/state";
import {EditorView} from "@codemirror/view";
import {deletePreviewImage, inlineDecorations, markdownPreview, markdownWordCount, previewLanguage} from "../markdown-preview.mjs";
import {
    formatCursor, formatSelection, headingChanges, linkAt, linkChanges, listChanges, previewLinkTarget, selectionFormat, selectionHeading,
    selectionList, tableInsertion, unlinkChanges, workspaceDocumentLink,
} from "../markdown-format.mjs";
import {tableExit, tableStructureChanges} from "../markdown-table.mjs";
import {sourceEditBatch} from "../source-edits.mjs";

const brief = readFileSync(new URL("../../../plans/research/phase-0/fixtures/pilot/brief.md", import.meta.url), "utf8")
    .replace(/\r\n/g, "\n");

test("word count uses document text and skips Markdown metadata and destinations", () => {
    const text = [
        "\uFEFF---", "title: Internal metadata", "---", "",
        "# A **short** heading", "",
        "1. Read [this link](https://example.test/a-destination \"Optional title\").",
        "2. Another [named link][ref]. <!-- Private comment -->",
        "3. ![Picture label](asset-name.png)", "",
        "| First | Second |", "| --- | --- |", "| a cell | `code` |", "",
        "```js", "const fencedCode = true", "```", "",
        "    indented code", "",
        "[ref]: https://example.test/reference",
    ].join("\r\n");
    assert.equal(markdownWordCount(text), 16);
});

test("word count handles punctuation, inline formatting and Unicode words", () => {
    assert.equal(markdownWordCount("  \n ---\n 🙂 _"), 0);
    assert.equal(markdownWordCount("un*break*able"), 1);
    assert.equal(markdownWordCount("One&nbsp;two"), 2);
    assert.equal(markdownWordCount("Café l’été 世界"), 3);
    assert.equal(markdownWordCount("<https://example.test/a-page>"), 1);
});

function decorations(state, load = () => {}, simple = false) {
    const result = [];
    inlineDecorations(state, [{from: 0, to: state.doc.length}], load, simple)
        .between(0, state.doc.length, (from, to, value) => result.push({from, to, spec: value.spec}));
    return result;
}

test("the deletion keys remove only the adjacent image at its Preview boundary", () => {
    const first = "![First](images/first.png)", second = "![Second](images/second.png)";
    const doc = `Before ${first}${second} after`;
    const anchor = "Before ".length + first.length;
    const state = EditorState.create({doc, selection: {anchor}, extensions: previewLanguage});
    for (const [forward, kept, event] of [[false, second, "delete.backward"], [true, first, "delete.forward"]]) {
        const view = {state, dispatch(spec) {
            const transaction = state.update(spec);
            assert.equal(transaction.isUserEvent(event), true);
            assert.equal(transaction.state.sliceDoc(), `Before ${kept} after`);
        }};
        assert.equal(deletePreviewImage(view, forward), true);
    }
    const inside = state.update({selection: {anchor: anchor - 1}}).state;
    assert.equal(deletePreviewImage({state: inside}, false), false);
    assert.equal(deletePreviewImage({state, composing: true}, true), false);
});

test("preview parses closed metadata fences without interpreting their contents as Markdown", () => {
    for (const closer of ["---", "..."]) {
        const doc = "---\n\`\`\`\n" + closer + "\n# Heading\n";
        const state = EditorState.create({doc, extensions: previewLanguage});
        assert.equal(syntaxTree(state).topNode.firstChild.name, "FrontMatter");
        assert.equal(syntaxTree(state).topNode.lastChild.name, "ATXHeading1");
        const at = doc.indexOf(closer, 4);
        const open = state.update({changes: {from: at, to: at + 3}}).state;
        assert.equal(syntaxTree(open).topNode.firstChild.name, "HorizontalRule");
    }
});

test("unordered list markers stay in the source text and ordered markers stay undecorated", () => {
    const doc = "- alpha\n* beta\n+ gamma\n  - nested\n1. ordered\n";
    const listMarks = state => {
        const found = [];
        syntaxTree(state).iterate({enter(node) {
            if (node.name === "ListMark") found.push({from: node.from, to: node.to, text: state.sliceDoc(node.from, node.to)});
        }});
        return found;
    };
    const styled = (state, simple = false) => decorations(state, undefined, simple)
        .filter(({spec}) => spec.class === "cm-preview-list-mark");
    const marked = (decorated, marker) => decorated.some(({from, to, spec}) =>
        from === marker.from && to === marker.to && !("widget" in spec));
    const live = EditorState.create({doc, extensions: markdownPreview(() => {})});
    const marks = listMarks(live);
    assert.deepEqual(marks.map(marker => marker.text), ["-", "*", "+", "-", "1."]);
    assert.equal(live.sliceDoc(), doc);
    const awayFromFirst = styled(live);
    assert.equal(marked(awayFromFirst, marks[0]), false);
    for (const marker of marks.filter(marker => /^[*+-]$/.test(marker.text) && marker.from !== 0)) {
        assert.ok(marked(awayFromFirst, marker));
        assert.equal(doc.slice(marker.from, marker.to), marker.text);
    }
    assert.equal(awayFromFirst.some(marker => marker.from === marks.at(-1).from), false);
    const onNested = live.update({selection: {anchor: doc.indexOf("nested")}}).state;
    const nestedMarks = styled(onNested);
    const nested = marks.find(marker => marker.from === doc.indexOf("  - nested") + 2);
    assert.equal(marked(nestedMarks, nested), false);
    assert.ok(marked(nestedMarks, marks[0]));
    const simple = EditorState.create({doc, extensions: markdownPreview(() => {}, {simple: true})});
    assert.ok(marked(styled(simple, true), marks[0]));
    assert.equal(simple.sliceDoc(), doc);
});

test("the active line keeps its source markers and inactive headings, links and lists have decorations", () => {
    const doc = "# Heading\n\n* **bold** [link](note.md)\n  1. Nested\n";
    const extensions = markdownPreview(() => {});
    const state = EditorState.create({doc, extensions});
    const headingMark = ({from, to, spec}) => from === 0 && to === 2 && !spec.class;
    const initial = decorations(state);
    assert.equal(initial.some(headingMark), false);
    assert.ok(initial.some(({spec}) => spec.class?.includes("cm-preview-heading-1")));
    assert.ok(initial.some(({spec}) => spec.class === "cm-preview-strong"));
    assert.ok(initial.some(({spec}) => spec.class === "cm-preview-link"));
    const moved = state.update({selection: {anchor: doc.indexOf("Nested")}}).state;
    assert.ok(decorations(moved).some(headingMark));
    assert.equal(moved.sliceDoc(), doc);
});

test("Preview keeps link labels formatted while editing", () => {
    const doc = "Before [**first** *italic* ~~strike~~ `code`](one.md) and [second](two.md)";
    const state = EditorState.create({doc, extensions: previewLanguage});
    const active = state.update({selection: {anchor: doc.indexOf("first") + 1}}).state;
    for (const simple of [false, true]) {
        const ranges = [];
        inlineDecorations(active, [{from: 0, to: doc.length}], () => {}, simple, () => {})
            .between(0, doc.length, (from, to, {spec}) => ranges.push({from, to, spec}));
        const hidden = ranges.filter(({from, to, spec}) => from < to && !spec.class).sort((a, b) => a.from - b.from);
        assert.deepEqual(hidden.map(({from, to}) => doc.slice(from, to)),
            ["[", "**", "**", "*", "*", "~~", "~~", "`", "`", "](one.md)", "[", "](two.md)"]);
        for (const className of ["strong", "emphasis", "strikethrough", "code"]) {
            assert.ok(ranges.some(({spec}) => spec.class === "cm-preview-" + className));
        }
        assert.deepEqual(ranges.flatMap(({spec}) => spec.widget ? [spec.widget.destination] : []), ["one.md", "two.md"]);
    }
});

test("inline formatting toggles preserve the selection and report the active formats", () => {
    const parser = previewLanguage.parser;
    const source = "Plain text here";
    for (const [kind, marked] of [
        ["bold", "**text**"], ["italic", "*text*"], ["underline", "<u>text</u>"],
        ["strike", "~~text~~"], ["code", "`text`"],
    ]) {
        const state = EditorState.create({doc: source, selection: {anchor: 6, head: 10}});
        const styled = state.update({changes: formatSelection(state, parser.parse(source), kind)}).state;
        assert.equal(styled.sliceDoc(), source.replace("text", marked));
        assert.equal(styled.sliceDoc(styled.selection.main.from, styled.selection.main.to), "text");
        const tree = parser.parse(styled.sliceDoc());
        assert.equal(selectionFormat(styled, tree, kind), true);
        assert.equal(styled.update({changes: formatSelection(styled, tree, kind)}).state.sliceDoc(), source);
    }
    const mixed = EditorState.create({doc: "**first**\nsecond", selection: {anchor: 2, head: 16}});
    assert.equal(selectionFormat(mixed, parser.parse(mixed.sliceDoc()), "bold"), false);
});

test("underline renders as a span and its shortcut starts a new span at the cursor", () => {
    const state = EditorState.create({doc: "Before ", selection: {anchor: 7}, extensions: previewLanguage});
    const ready = state.update(formatCursor(state, syntaxTree(state), "underline")).state;
    const styled = ready.update(ready.replaceSelection("text")).state;
    assert.equal(styled.sliceDoc(), "Before <u>text</u>");
    assert.ok(decorations(styled, undefined, true).some(({spec}) => spec.class === "cm-preview-underline"));
    const code = EditorState.create({doc: "`<u>text</u>`", selection: {anchor: 4, head: 8}, extensions: previewLanguage});
    assert.equal(selectionFormat(code, syntaxTree(code), "underline"), false);
    assert.deepEqual(formatSelection(code, syntaxTree(code), "underline"), []);
    assert.ok(!decorations(code, undefined, true).some(({spec}) => spec.class === "cm-preview-underline"));
});

test("nested inline formats stay active when the selection includes their delimiters", () => {
    function toggle(state, kind) {
        return state.update({changes: formatSelection(state, syntaxTree(state), kind)}).state;
    }

    for (const [first, second, remaining] of [
        ["bold", "italic", "*word*"], ["italic", "bold", "**word**"],
        ["bold", "underline", "<u>word</u>"], ["underline", "strike", "~~word~~"],
    ]) {
        const plain = EditorState.create({doc: "word", selection: {anchor: 4, head: 0}, extensions: previewLanguage});
        const styled = toggle(toggle(plain, first), second);
        for (const state of [styled, styled.update({selection: {anchor: 0, head: styled.doc.length}}).state]) {
            assert.equal(selectionFormat(state, syntaxTree(state), first), true, state.sliceDoc());
            assert.equal(selectionFormat(state, syntaxTree(state), second), true, state.sliceDoc());
            assert.equal(toggle(state, first).sliceDoc(), remaining);
        }
    }
});

test("table preview yields to source when the caret enters it", () => {
    const state = EditorState.create({doc: brief, extensions: markdownPreview(() => {})});
    const table = syntaxTree(state).topNode.getChild("Table");
    assert.ok(table);
    const ranges = state.facet(EditorView.decorations).filter(value => typeof value !== "function");
    assert.equal(ranges[0].size, 1);
    const inTable = state.update({selection: {anchor: table.from + 2}}).state;
    const restored = inTable.facet(EditorView.decorations).filter(value => typeof value !== "function");
    assert.equal(restored[0].size, 0);
    assert.equal(inTable.sliceDoc(), brief);
});

test("table exits use existing prose and create a writable paragraph at EOF", () => {
    const table = "| A |\r\n| --- |\r\n| B |";
    const extensions = [EditorState.lineSeparator.of("\r\n"), previewLanguage];
    for (const ending of ["", "\r\n", "\r\n\r\n"]) {
        const state = EditorState.create({doc: table + ending, extensions});
        const exited = state.update(tableExit(state, 3, 1)).state;
        assert.equal(exited.sliceDoc(), table + "\r\n\r\n");
        assert.equal(exited.selection.main.head, exited.doc.length);
        assert.equal(syntaxTree(exited).topNode.getChild("Table").to, state.doc.line(3).to);
    }
    const state = EditorState.create({doc: "Above\r\n\r\n" + table + "\r\n\r\nBelow", extensions});
    assert.equal(state.update(tableExit(state, 3, -1)).state.selection.main.head, 0);
    const below = state.update(tableExit(state, 5, 1));
    assert.equal(below.docChanged, false);
    assert.equal(below.state.selection.main.head, state.doc.line(7).from);
});

test("exiting a table before a following table or hidden review footer leaves a place to write", () => {
    const table = "| A |\n| --- |\n| B |";
    const state = EditorState.create({doc: table + "\n\n" + table, extensions: previewLanguage});
    const exited = state.update(tableExit(state, 3, 1)).state;
    assert.equal(exited.sliceDoc(), table + "\n\n\n\n" + table);
    assert.equal(exited.selection.main.head, table.length + 2);
    const footer = EditorState.create({doc: table + '\n\n<!-- offish:review-meta {"id":"test"} -->', extensions: previewLanguage});
    const record = {from: table.length, to: footer.doc.length};
    const beforeFooter = footer.update(tableExit(footer, 3, 1, [{record}])).state;
    assert.equal(beforeFooter.selection.main.head, table.length + 2);
    assert.equal(beforeFooter.sliceDoc(), table + "\n\n" + footer.sliceDoc(table.length));
});

test("Simple mode hides supported markers on the active line and keeps tables rendered", () => {
    const state = EditorState.create({doc: brief, extensions: markdownPreview(() => {}, {simple: true})});
    const heading = syntaxTree(state).topNode.getChild("ATXHeading1");
    const editing = state.update({selection: {anchor: heading.from + 2}}).state;
    assert.ok(decorations(editing, undefined, true)
        .some(({from, to, spec}) => from === heading.from && to === heading.from + 2 && !spec.class));
    const table = syntaxTree(state).topNode.getChild("Table");
    const inTable = state.update({selection: {anchor: table.from + 2}}).state;
    const ranges = inTable.facet(EditorView.decorations).filter(value => typeof value !== "function");
    assert.equal(ranges[0].size, 1);
    assert.equal(inTable.sliceDoc(), brief);
});

test("a Simple table cell opens as a keyboard-editable input with its exact table address", async t => {
    function element(tagName) {
        return {
            tagName: tagName.toUpperCase(), classList: {add() {}}, children: [], dataset: {}, isConnected: true,
            append(child) { child.parentElement = this; this.children.push(child); },
            replaceChildren(child) { this.children = []; this.append(child); },
            insertRow() { const row = element("tr"); this.append(row); return row; },
            addEventListener() {},
            focus() { document.activeElement = this; },
        };
    }
    const original = globalThis.document;
    globalThis.document = {createElement: element};
    t.after(() => { globalThis.document = original; });
    const draft = {value: ""};
    const actions = {
        current: () => null,
        report: assert.fail,
        begin: t.mock.fn(async address => ({...draft, address})),
        change: (draft, value) => { draft.value = value; },
        apply: t.mock.fn(async () => {}),
        cancel: t.mock.fn(draft => draft.onFinish()),
    };
    const doc = brief.replace("| Budget (USD) | 2,500 |", "| Budget (USD) |   |");
    const state = EditorState.create({doc, extensions: markdownPreview(() => {}, {simple: true, actions})});
    const table = syntaxTree(state).topNode.getChild("Table");
    const ranges = state.facet(EditorView.decorations).find(value => typeof value !== "function");
    const widget = ranges.iter().value.spec.widget;
    const view = {dom: {querySelector: t.mock.fn()}};
    const cell = widget.toDOM(view).children[2].children[1];
    const button = cell.children[0];
    await button.onclick();
    assert.deepEqual(actions.begin.mock.calls[0].arguments, [
        {table_from: table.from, table_to: table.to, row: 2, column: 1},
    ]);
    const [input] = cell.children;
    assert.equal(document.activeElement, input);
    assert.equal(input.value, "");
    assert.equal(input.rows, 1);
    input.onkeydown({key: "Enter", shiftKey: true, preventDefault: assert.fail});
    assert.equal(actions.apply.mock.callCount(), 0);
    // The textarea's native input event follows Shift+Enter.
    input.value = "2,600\n\nconfirmed";
    input.oninput();
    assert.equal(input.rows, 3);
    input.onkeydown({key: "Enter", isComposing: true, preventDefault: assert.fail});
    assert.equal(actions.apply.mock.callCount(), 0);
    input.onkeydown({key: "Enter", preventDefault() {}});
    assert.equal(actions.apply.mock.calls[0].arguments[0].value, "2,600\n\nconfirmed");
    input.onkeydown({key: "Escape", preventDefault() {}});
    assert.equal(cell.children[0], button);
    assert.equal(document.activeElement, button);

    const updated = state.update({changes: {from: doc.indexOf("Pilot seats"), insert: "Current "}}).state;
    const newTable = syntaxTree(updated).topNode.getChild("Table");
    const newWidget = updated.facet(EditorView.decorations).find(value => typeof value !== "function")
        .iter().value.spec.widget;
    const newCell = newWidget.toDOM(view).children[2].children[1];
    actions.begin.mock.mockImplementationOnce(async address => {
        button.isConnected = false;
        return {...draft, address: {...address, table_to: newTable.to}};
    });
    view.dom.querySelector.mock.mockImplementation(() => newCell.children[0]);
    await button.onclick();
    assert.deepEqual(view.dom.querySelector.mock.calls[0].arguments, [
        `[data-table-cell="${newTable.from}:${newTable.to}:2:1"]`,
    ]);
    assert.equal(document.activeElement, newCell.children[0]);
    assert.equal(newCell.children[0].tagName, "TEXTAREA");
});

test("table previews display consecutive breaks and preserve literal tags in inline code", t => {
    function element(tagName) {
        return {
            tagName, children: [],
            append(child) { this.children.push(child); },
            insertRow() { const row = element("tr"); this.append(row); return row; },
            addEventListener() {},
        };
    }
    const original = globalThis.document;
    globalThis.document = {createElement: element};
    t.after(() => { globalThis.document = original; });
    const doc = "\n| A | B |\n| --- | --- |\n| first<br><br>third | `<br>` |\n";
    const state = EditorState.create({doc, extensions: markdownPreview(() => {})});
    const ranges = state.facet(EditorView.decorations).find(value => typeof value !== "function");
    const [value, code] = ranges.iter().value.spec.widget.toDOM().children[1].children;
    assert.equal(value.textContent, "first\n\nthird");
    assert.equal(code.textContent, "`<br>`");
    assert.equal(state.sliceDoc(), doc);
});

test("table previews skip the native context menu outside the active cell editor", t => {
    const original = globalThis.document;
    globalThis.document = {createElement() {
        return {
            handlers: {},
            append() {},
            insertRow() { return {append() {}}; },
            addEventListener(name, handler) { this.handlers[name] = handler; },
        };
    }};
    t.after(() => { globalThis.document = original; });
    const state = EditorState.create({doc: brief, extensions: markdownPreview(() => {})});
    const ranges = state.facet(EditorView.decorations).find(value => typeof value !== "function");
    const view = {posAtDOM: () => 4, dispatch: t.mock.fn(), focus: t.mock.fn()};
    const table = ranges.iter().value.spec.widget.toDOM(view);
    const preventDefault = t.mock.fn();
    table.handlers.mousedown({button: 2, preventDefault});
    assert.equal(view.dispatch.mock.callCount(), 0);
    assert.equal(preventDefault.mock.callCount(), 0);
    table.handlers.contextmenu({target: {closest: () => null}, preventDefault});
    assert.equal(preventDefault.mock.callCount(), 1);
    table.handlers.contextmenu({target: {closest: () => ({})}, preventDefault});
    assert.equal(preventDefault.mock.callCount(), 1);
    table.handlers.mousedown({button: 0, preventDefault});
    assert.deepEqual(view.dispatch.mock.calls[0].arguments, [{selection: {anchor: 4}}]);
});

test("the pilot image creates a scoped loader widget and reveals source on its line", () => {
    const state = EditorState.create({doc: brief, extensions: previewLanguage});
    const match = decorations(state).find(({spec}) => spec.widget?.alt === "Pilot timeline");
    assert.equal(match?.spec.widget.path, "assets/timeline.svg");
    const imageLine = state.doc.lineAt(match.from);
    const editing = state.update({selection: {anchor: imageLine.from}}).state;
    assert.ok(!decorations(editing).some(({spec}) => spec.widget?.alt === "Pilot timeline"));
});

test("the image widget creates a Blob from workspace bytes and releases its URL", async t => {
    const createElement = tagName => ({
        tagName, dataset: {}, isConnected: true,
        replaceChildren(...children) { this.children = children; },
    });
    const original = globalThis.document;
    globalThis.document = {createElement};
    t.after(() => { globalThis.document = original; });
    const state = EditorState.create({doc: brief, extensions: previewLanguage});
    const load = t.mock.fn(async () => ({mime: "image/svg+xml", bytes: [60, 115, 118, 103, 47, 62]}));
    const match = decorations(state, load).find(({spec}) => spec.widget?.alt === "Pilot timeline");
    const element = match.spec.widget.toDOM();
    await new Promise(resolve => setImmediate(resolve));
    assert.deepEqual(load.mock.calls[0].arguments, ["assets/timeline.svg"]);
    assert.equal(element.children[0].tagName, "img");
    assert.equal(element.children[0].alt, "Pilot timeline");
    assert.match(element.children[0].src, /^blob:/);
    match.spec.widget.destroy(element);
    assert.equal(element.dataset.imageUrl, undefined);
});

test("source and preview can share the same edited state and selection", () => {
    const mode = new Compartment();
    const extensions = markdownPreview(() => {});
    const state = EditorState.create({doc: brief, extensions: mode.of(extensions)});
    const edited = state.update({changes: {from: brief.indexOf("Pilot launch"), insert: "New "}}).state;
    const source = edited.update({effects: mode.reconfigure([]), selection: {anchor: 18}}).state;
    assert.equal(syntaxTree(source).length, 0);
    const preview = source.update({effects: mode.reconfigure(extensions)}).state;
    assert.equal(preview.doc, edited.doc);
    assert.equal(preview.selection.main.anchor, 18);
    assert.ok(syntaxTree(preview).topNode.getChild("ATXHeading1"));
});

test("save splice uses file byte offsets and keeps BOM, CRLF and adjacent Unicode intact", () => {
    const source = "\uFEFFA😀\r\nZ";
    const updated = "\uFEFFA😁\r\n日本語";
    const batch = sourceEditBatch(source, updated);
    assert.deepEqual(batch, {
        profile: 1,
        edits: [{from: 4, to: 11, expected: "😀\r\nZ", replacement: "😁\r\n日本語"}],
    });
    const original = Buffer.from(source);
    const [{from, to, expected, replacement}] = batch.edits;
    assert.equal(original.subarray(from, to).toString(), expected);
    assert.equal(Buffer.concat([original.subarray(0, from), Buffer.from(replacement), original.subarray(to)]).toString(), updated);
    assert.deepEqual(sourceEditBatch(source, source), {profile: 1, edits: []});
});

test("link edits preserve an inline title and leave shared reference definitions intact", () => {
    const source = '[inline](<one> "Title") and [shared][ref].\n\n[ref]: /two "Shared title"';
    const state = EditorState.create({doc: source});
    const tree = previewLanguage.parser.parse(source);
    const inline = {from: 1, to: 7};
    const updated = state.update({changes: linkChanges(inline, linkAt(tree, state, inline), "inline", "new (draft)")}).state;
    assert.equal(updated.sliceDoc(), source.replace("<one>", "new%20%28draft%29"));
    const from = source.indexOf("shared");
    const shared = {from, to: from + 6};
    const local = state.update({changes: linkChanges(shared, linkAt(tree, state, shared), "shared", "/private")}).state;
    assert.equal(local.sliceDoc(), source.replace('[shared][ref]', '[shared](/private "Shared title")'));
});

test("deleting a link preserves its label markup and shared reference definitions", () => {
    const source = '[**inline**](<one> "Title") and [shared][ref] and <https://example.test/>.\n\n[ref]: /two';
    const state = EditorState.create({doc: source});
    const tree = previewLanguage.parser.parse(source);
    for (const [label, markup, remaining] of [
        ["inline", '[**inline**](<one> "Title")', "**inline**"],
        ["shared", "[shared][ref]", "shared"],
        ["https://example.test/", "<https://example.test/>", "https://example.test/"],
    ]) {
        const from = source.indexOf(label);
        const link = linkAt(tree, state, {from, to: from + label.length});
        assert.equal(state.update({changes: unlinkChanges(link)}).state.sliceDoc(), source.replace(markup, remaining));
    }
});

test("changing a setext heading keeps the following paragraph intact", () => {
    const state = EditorState.create({doc: "Heading\n-------\n\nParagraph.", selection: {anchor: 0, head: 7}});
    const tree = previewLanguage.parser.parse(state.sliceDoc());
    const changes = headingChanges(state, tree, 3);
    assert.equal(state.update({changes}).state.sliceDoc(), "### Heading\n\nParagraph.");
});

test("normal text removes only the heading markers and selection detects heading levels", () => {
    for (const [source, level, expected] of [
        ["## Heading ##\n\nTail", 2, "Heading\n\nTail"],
        ["Heading\n======\n\nTail", 1, "Heading\n\nTail"],
        ["> ## Heading ##\n\nTail", 2, "> Heading\n\nTail"],
    ]) {
        const state = EditorState.create({doc: source, selection: {anchor: source.indexOf("Heading"), head: source.indexOf("Heading") + 7}});
        const tree = previewLanguage.parser.parse(source);
        assert.equal(selectionHeading(state, tree), level);
        assert.equal(state.update({changes: headingChanges(state, tree, 0)}).state.sliceDoc(), expected);
    }
});

test("list formatting converts selected lines and toggles their markers off", () => {
    const state = EditorState.create({doc: "Alpha\nBeta\nTail", selection: {anchor: 0, head: 11}});
    const parse = state => previewLanguage.parser.parse(state.doc.toString());
    const bullets = state.update({changes: listChanges(state, parse(state), "bullet")}).state;
    assert.equal(bullets.sliceDoc(), "- Alpha\n- Beta\nTail");
    assert.equal(selectionList(bullets, parse(bullets)), "bullet");
    const ordered = bullets.update({changes: listChanges(bullets, parse(bullets), "number")}).state;
    assert.equal(ordered.sliceDoc(), "1. Alpha\n2. Beta\nTail");
    assert.equal(ordered.update({changes: listChanges(ordered, parse(ordered), "number")}).state.sliceDoc(), state.sliceDoc());
});

test("numbering continues across list item continuations and restarts for a separate list", () => {
    const source = "- Alpha\n  continued\n\n- Beta\n\nSeparate paragraph\n\n* Gamma\n* Delta";
    const state = EditorState.create({doc: source, selection: {anchor: 0, head: source.length}});
    const tree = previewLanguage.parser.parse(source);
    assert.equal(state.update({changes: listChanges(state, tree, "number")}).state.sliceDoc(),
        "1. Alpha\n  continued\n\n2. Beta\n\n1. Separate paragraph\n\n1. Gamma\n2. Delta");
});

test("workspace links round-trip relative paths, other roots and reserved URL characters", () => {
    const source = "root-1/folder/source.md";
    for (const [path, destination] of [
        ["root-1/Other #1.md", "../Other%20%231.md"],
        ["root-2/notes.md", "/root-2/notes.md"],
    ]) {
        assert.equal(workspaceDocumentLink(source, path), destination);
        assert.deepEqual(previewLinkTarget(source, destination + "#summary"), {path, anchor: "summary"});
    }
    assert.equal(previewLinkTarget(source, "../../outside.md"), null);
    assert.equal(previewLinkTarget(source, "file:///outside.md"), null);
});

test("table structure changes preserve escaped pipes, other alignment and CRLF", () => {
    const source = "| A | B | C |\r\n| :--- | ---: | :---: |\r\n| a\\|b | text | last |\r\n\r\nTail";
    const state = EditorState.create({doc: source, extensions: EditorState.lineSeparator.of("\r\n")});
    const table = previewLanguage.parser.parse(state.doc.toString()).topNode.getChild("Table");
    const changes = tableStructureChanges(state, table, "removeColumn", 1, 2);
    const updated = state.update({changes}).state;
    assert.equal(updated.sliceDoc(), "| A | B |\r\n| :--- | ---: |\r\n| a\\|b | text |\r\n\r\nTail");
    const insertion = tableInsertion(state, {from: state.doc.length, to: state.doc.length}, 2, 1);
    assert.match(insertion.insert, /^\r\n\r\n\| Column 1 \|\r\n\| --- \|\r\n\|  \|$/);
});

test("deleting a column from a table with no outer pipes keeps the remaining column a table", () => {
    const source = "A | B\n--- | ---:\none | two";
    const state = EditorState.create({doc: source, extensions: previewLanguage});
    const table = syntaxTree(state).topNode.getChild("Table");
    const updated = state.update({changes: tableStructureChanges(state, table, "removeColumn", 1, 0)}).state;
    assert.equal(updated.sliceDoc(), "| B|\n| ---:|\n| two|");
    assert.ok(syntaxTree(updated).topNode.getChild("Table"));
});
