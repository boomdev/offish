import {test} from "node:test";
import assert from "node:assert/strict";
import {coordinates, columnName, futureSheet, isSheet, rangeLabel, normalizeRange, parseTsv, fillSeries, formulaTokens, mergeBox, sheetVersion, headerTarget, sheetGrid, columnIndex, sparseColumns, parseNameRange, formulaErrorStatus, acceptSheetOperationReply} from "../sheet.mjs";

test("grid navigation uses sparse A1 coordinates including the last row and column",()=>{
    for (const i of [1,26,27,52,702,703,16384]) {
        assert.deepEqual(coordinates(columnName(i)+"1048576"),[i,1048576]);
    }
    assert.deepEqual(coordinates(" b5 "),[2,5]);
    assert.deepEqual(coordinates("XFD1"),[16384,1]);
    for (const invalid of ["R-1","A0","XFE1","1B","A01","B1048577","A1:C3"]) {
        assert.equal(coordinates(invalid),null);
    }
});

test("future versions open in Source even with unfamiliar sections",()=>{
    assert.ok(isSheet("root-0/users/BUDGET.SHEET"));
    assert.ok(!isSheet("sheet.md"));
    assert.ok(!futureSheet('other: field\r\n"version": 2\r\n'));
    assert.ok(!futureSheet("version: 2e0"));
    assert.ok(futureSheet("version: 3"));
    assert.ok(!futureSheet("version: 1e0"));
    assert.ok(!futureSheet("version: 1\ndata:\n  A2: version"));
});

test("range anchors keep one rectangle in every drag direction",()=>{
    assert.equal(rangeLabel([2,5],[4,7]), "B5:D7");
    assert.equal(rangeLabel([4,7],[2,5]), "B5:D7");
    assert.deepEqual(normalizeRange([4,7],[2,5]), {left:2, top:5, right:4, bottom:7});
});

test("clipboard parsing keeps quoted tabs and blank cells",()=>{
    assert.deepEqual(parseTsv("a\tb\n\"c\td\"\t"), [["a","b"],["c\td",""]]);
});

test("fill continues arithmetic series and repeats other seeds",()=>{
    assert.deepEqual(fillSeries(["1","2"]), {kind:"number", start:1, step:1});
    assert.equal(fillSeries(["Desk"]).kind, "repeat");
});

test("formula tokens include mixed references at the caret",()=>{
    const tokens = formulaTokens("=SUM($B$2:C6)+Qty");
    assert.ok(tokens.some(token => token.text === "$B$2:C6"));
    assert.ok(tokens.some(token => token.text === "Qty"));
});

test("parsed sheet versions accept quoted and scientific spellings",()=>{
    assert.equal(sheetVersion('version: 1\n'), 1);
    assert.equal(sheetVersion('"version": 2\n'), 2);
    assert.equal(sheetVersion("version: 2e0\n"), 2);
});

test("right-clicking a header uses that axis unless it is already in the span",()=>{
    assert.deepEqual(headerTarget(null, {axis:"row", index:5}), {axis:"row", start:5, end:5, count:1});
    assert.deepEqual(headerTarget({axis:"row", start:4, end:6}, {axis:"row", index:5}), {axis:"row", start:4, end:6, count:3});
    assert.deepEqual(headerTarget({axis:"row", start:5, end:5}, {axis:"column", index:3}), {axis:"column", start:3, end:3, count:1});
});

test("visible merge geometry covers every spanned coordinate",()=>{
    const merges = [[1,1,4,1],[1,5,1,7]];
    assert.deepEqual(mergeBox(merges, 3, 1), [1,1,4,1]);
    assert.equal(mergeBox(merges, 2, 2), null);
});

function sheetDom() {
    const nodes = [];
    function element(tag = "div") {
        const node = {
            tag, children: [], dataset: {}, style: {}, className: "", textContent: "", hidden: false,
            classList: {
                values: new Set(),
                owner: null,
                names() {
                    return new Set([...(this.owner?.className ?? "").split(/\s+/).filter(Boolean), ...this.values]);
                },
                add(...names) { names.forEach(name => this.values.add(name)); },
                remove(...names) { names.forEach(name => this.values.delete(name)); },
                toggle(name, force) {
                    if (force === undefined) force = !this.names().has(name);
                    if (force) this.values.add(name); else this.values.delete(name);
                    return force;
                },
                contains(name) { return this.names().has(name); },
            },
            append(...items) {
                for (const item of items) {
                    if (item?.tag === "fragment") this.append(...item.children);
                    else { this.children.push(item); item.parent = this; }
                }
            },
            replaceChildren(...items) { this.children = []; this.append(...items); },
            setAttribute(name, value) { this[name] = value; },
            getAttribute(name) { return this[name]; },
            addEventListener(name, handler) { this["on" + name] = handler; },
            focus() { document.activeElement = this; },
            getBoundingClientRect() {
                if (this.className === "sheet-menu") return {width: 160, height: 140};
                return {left: 0, top: 0, right: 800, bottom: 600, width: 800, height: 600};
            },
            setPointerCapture() {},
            releasePointerCapture() {},
            querySelector(selector) {
                const id = /^#(.+)$/.exec(selector);
                if (id) return find(this, node => node.id === id[1]);
                const data = /^\[data-([a-z]+)="([^"]+)"\]$/.exec(selector);
                if (data) return find(this, node => String(node.dataset?.[data[1]] ?? "") === data[2]);
                return null;
            },
            showModal() { this.open = true; },
            close() { this.open = false; },
            contains() { return true; },
            remove() { this.removed = true; this.isConnected = false; },
            isConnected: true,
            scrollLeft: 0, scrollTop: 0, clientWidth: 800, clientHeight: 600,
            value: "", selectionStart: 0, selectionEnd: 0,
            setSelectionRange(start, end) { this.selectionStart = start; this.selectionEnd = end; },
        };
        node.classList.owner = node;
        nodes.push(node);
        return node;
    }
    const document = {
        activeElement: null,
        body: element("body"),
        createElement: tag => element(tag),
        createElementNS: (_namespace, tag) => element(tag),
        createDocumentFragment: () => element("fragment"),
        getElementById(id) { return find(this.body, node => node.id === id); },
    };
    return {document, nodes, element};
}

async function withGrid(run, options = {}) {
    const previous = {
        document: globalThis.document,
        ResizeObserver: globalThis.ResizeObserver,
    };
    const {document} = sheetDom();
    globalThis.document = document;
    globalThis.ResizeObserver = class { observe() {} disconnect() {} };
    const parent = document.createElement("div");
    const operations = [];
    const item = {text: "version: 1\n", path: "book.sheet", sheetSelection: [1, 1], sheetAnchor: [1, 1]};
    const grid = sheetGrid(parent, item, {
        commit: async () => {},
        cancel() {},
        changed() {},
        save: async () => {},
        history() {},
        report() {},
        operate: options.operate ?? (async operation => { operations.push(operation); return operation.type === "copy" ? {text: "42"} : null; }),
        clipboardWrite: options.clipboardWrite ?? (async () => {}),
        clipboardRead: options.clipboardRead ?? (async () => ({text: "9"})),
        formulaScan: options.formulaScan ?? (async formula => ({refs: formula.includes("A1:C10") ? [{kind: "range", left: 1, top: 1, right: 3, bottom: 10}] : formula.includes("Qty") ? [{kind: "name", name: "Qty"}] : []})),
    });
    grid.update({
        cells: options.cells ?? [
            {address: "A1", input: "1", value: "1", kind: "number"},
            {address: "A2", input: "2", value: "2", kind: "number"},
            {address: "B2", input: "3", value: "3", kind: "number"},
            {address: "D9", input: "=SUM(A1:C10)", value: "3", kind: "formula", refs: [{kind: "range", left: 1, top: 1, right: 3, bottom: 10}]},
        ],
        names: options.names ?? [{name: "Qty", range: "B5"}],
        merges: options.merges ?? [],
        column_widths: options.column_widths,
        row_heights: options.row_heights,
    });
    try {
        await run({grid, parent, operations, item, document});
    } finally {
        grid.destroy();
        globalThis.document = previous.document;
        globalThis.ResizeObserver = previous.ResizeObserver;
    }
}

function find(node, match) {
    if (match(node)) return node;
    for (const child of node.children ?? []) {
        const found = find(child, match);
        if (found) return found;
    }
    return null;
}

test("the style tool remains enabled after extending a mixed selection", async () => {
    await withGrid(async ({parent, operations}) => {
        const panel = parent.children[0];
        const grid = find(panel, node => node.className === "sheet-scroll");
        find(panel, node => node.className.includes("sheet-style-toggle")).onclick();
        const bold = find(panel, node => node.className === "sheet-style-bold");
        assert.equal(bold.getAttribute("aria-pressed"), "true");
        await panel.onkeydown({key: "ArrowDown", shiftKey: true, target: grid, preventDefault() {}});
        assert.equal(bold.getAttribute("aria-pressed"), "mixed");
        assert.equal(bold.disabled, false);
        await bold.onclick();
        assert.deepEqual(operations, [{type: "style", range: "A1:A2", style: {bold: true}}]);
    }, {cells: [{address: "A1", input: "1", value: "1", style: {bold: true}}]});
});

test("sheetGrid commits a released fill once and ignores cancel or lost capture", async () => {
    await withGrid(async ({parent, operations}) => {
        const panel = parent.children[0];
        const scroll = panel.children.find(node => node.className === "sheet-scroll");
        const fill = find(scroll, node => node.className === "sheet-fill");
        const cell = find(scroll, node => node.dataset?.address === "A3") ?? {dataset: {address: "A3"}};
        scroll.onpointerdown({button: 0, pointerId: 1, target: fill, preventDefault() {}});
        scroll.onpointermove({pointerId: 1, target: cell, clientX: 80, clientY: 90});
        await scroll.onpointerup({pointerId: 1, clientX: 80, clientY: 90});
        assert.equal(operations.filter(item => item.type === "fill").length, 1);
        operations.length = 0;
        scroll.onpointerdown({button: 0, pointerId: 2, target: fill, preventDefault() {}});
        scroll.onpointermove({pointerId: 2, target: cell, clientX: 80, clientY: 90});
        scroll.onpointercancel({pointerId: 2});
        await scroll.onpointerup({pointerId: 2, clientX: 80, clientY: 90});
        assert.equal(operations.filter(item => item.type === "fill").length, 0);
        scroll.onpointerdown({button: 0, pointerId: 3, target: fill, preventDefault() {}});
        scroll.onpointermove({pointerId: 3, target: cell, clientX: 80, clientY: 90});
        scroll.onlostpointercapture({pointerId: 3});
        await scroll.onpointerup({pointerId: 3, clientX: 80, clientY: 90});
        assert.equal(operations.filter(item => item.type === "fill").length, 0);
        const grip = find(scroll, node => node.className === "sheet-col-resize" && node.dataset.resize === "column");
        scroll.onpointerdown({button: 0, pointerId: 4, target: grip, clientX: 100, preventDefault() {}});
        scroll.onpointercancel({pointerId: 4, clientX: 140});
        await scroll.onpointerup({pointerId: 4, clientX: 140});
        assert.equal(operations.filter(item => item.type === "resize").length, 0);
        const input = panel.children[0].children.find(node => node.className === "sheet-input");
        document.activeElement = input;
        input.value = "=";
        input.selectionStart = 1;
        input.selectionEnd = 1;
        const a2 = find(scroll, node => node.dataset?.address === "A2");
        scroll.onpointerdown({button: 0, pointerId: 5, target: a2, preventDefault() {}, detail: 1});
        scroll.onpointercancel({pointerId: 5});
        await scroll.onpointerup({pointerId: 5});
        assert.equal(input.value, "=");
    });
});

test("sheetGrid keeps the clicked row header without jumping to the far edge", async () => {
    await withGrid(async ({parent, grid}) => {
        const panel = parent.children[0];
        const scroll = panel.children.find(node => node.className === "sheet-scroll");
        const before = scroll.scrollLeft;
        const header = find(scroll, node => node.dataset?.row === "5") ?? {dataset: {row: "5"}, classList: {contains() { return false; }}};
        scroll.onpointerdown({button: 0, pointerId: 1, target: header, preventDefault() {}, shiftKey: false});
        assert.equal(grid.selection(), "A5:XFD5");
        assert.equal(scroll.scrollLeft, before);
        const outline = find(scroll, node => node.className === "sheet-selection-outline");
        assert.ok(parseFloat(outline.style.width) <= scroll.clientWidth);
        assert.equal(outline.style.borderRightWidth, "0");
        assert.equal(find(scroll, node => node.className === "sheet-fill"), null);
        const menuEvent = {preventDefault() {}, offsetX: 40, offsetY: 40};
        scroll.oncontextmenu(menuEvent);
        const menu = panel.children.find(node => node.className === "sheet-menu");
        assert.ok(menu.children.some(node => node.textContent === "Delete row"));
    });
});

test("sheetGrid context menus follow the pointer and offer range merge actions", async () => {
    await withGrid(async ({parent, grid, operations}) => {
        const panel = parent.children[0];
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const menu = find(panel, node => node.className === "sheet-menu");
        function pointerDown(target) {
            scroll.onpointerdown({button: 0, pointerId: 1, target, preventDefault() {}, shiftKey: false});
        }
        pointerDown(find(scroll, node => Number(node.dataset?.row) === 1));
        await scroll.onpointerup({pointerId: 1});
        pointerDown(find(scroll, node => node.dataset?.address === "A1"));
        await Promise.resolve();
        await Promise.resolve();
        scroll.onpointermove({target: find(scroll, node => node.dataset?.address === "B1")});
        await scroll.onpointerup({pointerId: 1});
        function openMenu(address, clientX, clientY) {
            scroll.oncontextmenu({
                target: find(scroll, node => node.dataset?.address === address),
                clientX, clientY, offsetX: 2, offsetY: 3, preventDefault() {},
            });
        }
        openMenu("B1", 210, 160);
        assert.equal(grid.selection(), "A1:B1");
        assert.equal(menu.style.left, "210px");
        assert.equal(menu.style.top, "160px");
        await find(menu, node => node.textContent === "Merge cells").onclick();
        assert.deepEqual(operations.at(-1), {type: "merge", range: "A1:B1"});
        grid.update({cells: [], merges: [[1, 1, 2, 1]]});
        assert.equal(grid.address(), "A1");
        openMenu("A1", 780, 590);
        assert.equal(menu.style.left, "640px");
        assert.equal(menu.style.top, "460px");
        await find(menu, node => node.textContent === "Unmerge cells").onclick();
        assert.deepEqual(operations.at(-1), {type: "unmerge", range: "A1:B1"});
        openMenu("A2", 140, 180);
        assert.equal(grid.selection(), "A2");
        assert.ok(!find(menu, node => node.textContent === "Merge cells"));
    });
});

test("sheetGrid shows formula references in the bottom status bar only while editing", async () => {
    await withGrid(async ({parent, document}) => {
        const panel = parent.children[0];
        const input = panel.children[0].children.find(node => node.className === "sheet-input");
        const foot = find(panel, node => node.className === "sheet-foot");
        document.activeElement = input;
        input.value = "=SUM(A1:C10)";
        input.onfocus();
        await Promise.resolve();
        await Promise.resolve();
        assert.match(foot.textContent, /Precedents: A1:C10 · Dependents: D9/);
        assert.equal(find(panel, node => node.className === "sheet-legend"), null);
        assert.doesNotMatch(foot.textContent, /A1, A2, A3/);
        input.value = "=";
        input.oninput();
        await Promise.resolve();
        assert.match(foot.textContent, /Precedents: none/);
        document.activeElement = null;
        input.onblur();
        assert.match(foot.textContent, /^F2 to edit/);
    });
});

test("sheetGrid outlines each formula reference and clips off-screen edges", async () => {
    await withGrid(async ({parent, document}) => {
        const panel = parent.children[0];
        const input = find(panel, node => node.className === "sheet-input");
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const outlines = () => scroll.children[0].children.filter(node => node.className === "sheet-reference-outline");
        input.focus();
        input.onfocus();
        await Promise.resolve();
        assert.equal(outlines().length, 2);
        const [range, single] = outlines();
        const cell = find(scroll, node => node.dataset?.address === "A1");
        assert.equal(range.style.left, cell.style.left);
        assert.equal(range.style.top, cell.style.top);
        assert.equal(parseFloat(range.style.width), 3 * parseFloat(cell.style.width));
        assert.equal(parseFloat(range.style.height), 10 * parseFloat(cell.style.height));
        assert.equal(single.style.width, cell.style.width);
        assert.equal(single.style.height, cell.style.height);
        scroll.scrollTop = 90;
        scroll.onscroll();
        assert.equal(outlines().length, 1);
        assert.equal(outlines()[0].style.top, "90px");
        assert.equal(outlines()[0].style.borderTopWidth, "0");
        assert.equal(outlines()[0].style.borderBottomWidth, undefined);
        document.activeElement = scroll;
        input.onblur();
        assert.equal(outlines().length, 0);
    }, {
        cells: [{
            address: "A1", input: "=SUM(A1:C10)+E1", value: "", kind: "formula",
            refs: [
                {kind: "range", left: 1, top: 1, right: 3, bottom: 10},
                {kind: "cell", column: 5, row: 1},
                {kind: "cell", column: 2, row: 2, file: "rates.sheet"},
            ],
        }],
        formulaScan: () => assert.fail("saved references are already available"),
    });
});

test("sheetGrid ignores out-of-order formula scans and labels a large range", async () => {
    const previous = {document: globalThis.document, ResizeObserver: globalThis.ResizeObserver};
    const {document} = sheetDom();
    globalThis.document = document;
    globalThis.ResizeObserver = class { observe() {} disconnect() {} };
    const parent = document.createElement("div");
    let resolveFirst;
    const first = new Promise(resolve => { resolveFirst = resolve; });
    const item = {text: "version: 1\n", path: "book.sheet"};
    const grid = sheetGrid(parent, item, {
        commit: async () => {}, cancel() {}, changed() {}, save: async () => {}, history() {}, report() {},
        operate: async () => null, clipboardWrite: async () => {}, clipboardRead: async () => ({text: ""}),
        formulaScan: formula => formula.includes("Z90") ? first.then(() => ({refs: [{kind: "cell", column: 1, row: 1}]})) : Promise.resolve({refs: [{kind: "range", left: 1, top: 1, right: 3, bottom: 10}]}),
    });
    grid.update({cells: [{address: "A1", input: "1", value: "1", kind: "number"}], merges: [], names: []});
    const panel = parent.children[0];
    const input = panel.children[0].children.find(node => node.className === "sheet-input");
    const foot = find(panel, node => node.className === "sheet-foot");
    const scroll = panel.children.find(node => node.className === "sheet-scroll");
    try {
        document.activeElement = input;
        input.value = "=Z90";
        input.onfocus();
        input.value = "=SUM(A1:C10)";
        input.oninput();
        await Promise.resolve();
        resolveFirst();
        await first;
        await Promise.resolve();
        assert.match(foot.textContent, /A1:C10/);
        assert.doesNotMatch(foot.textContent, /Z90|A1,/);
        scroll.scrollTop = 2000;
        scroll.onscroll();
        assert.match(foot.textContent, /A1:C10/);
    } finally {
        grid.destroy();
        globalThis.document = previous.document;
        globalThis.ResizeObserver = previous.ResizeObserver;
    }
});

test("sheetGrid keeps delayed paste on the captured target and ignores source changes", async () => {
    let release;
    await withGrid(async ({parent, operations, item}) => {
        const panel = parent.children[0];
        const scroll = panel.children.find(node => node.className === "sheet-scroll");
        const paste = panel.onkeydown({ctrlKey: true, key: "v", target: scroll, preventDefault() {}, altKey: false, isComposing: false});
        await panel.onkeydown({key: "ArrowRight", target: scroll, preventDefault() {}, shiftKey: false, altKey: false, isComposing: false});
        release({text: "9"});
        await paste;
        assert.equal(operations.find(entry => entry.type === "paste")?.origin, "A1");
        operations.length = 0;
        const blocked = panel.onkeydown({ctrlKey: true, key: "v", target: scroll, preventDefault() {}, altKey: false, isComposing: false});
        item.path = "other.sheet";
        release({text: "8"});
        await blocked;
        assert.equal(operations.filter(entry => entry.type === "paste").length, 0);
        item.path = "book.sheet";
        const edited = panel.onkeydown({ctrlKey: true, key: "v", target: scroll, preventDefault() {}, altKey: false, isComposing: false});
        item.text = "version: 1\ndata:\n  A1: 9\n";
        release({text: "7"});
        await edited;
        assert.equal(operations.filter(entry => entry.type === "paste").length, 0);
    }, {
        clipboardRead: () => new Promise(resolve => { release = resolve; }),
    });
});

test("sheetGrid arrows leave a merge and keep expanded copy bounds", async () => {
    await withGrid(async ({grid, parent, operations}) => {
        const panel = parent.children[0];
        const scroll = panel.children.find(node => node.className === "sheet-scroll");
        const b2 = find(scroll, node => node.dataset?.address === "B2") ?? {dataset: {address: "B2"}, classList: {contains() { return false; }}};
        scroll.onpointerdown({button: 0, pointerId: 1, target: b2, preventDefault() {}, detail: 1, shiftKey: false});
        await Promise.resolve();
        await Promise.resolve();
        assert.equal(grid.address(), "B2");
        assert.equal(grid.selection(), "B2:D2");
        await panel.onkeydown({key: "ArrowRight", target: scroll, preventDefault() {}, shiftKey: false, altKey: false, isComposing: false});
        assert.equal(grid.address(), "E2");
        await panel.onkeydown({key: "ArrowLeft", target: scroll, preventDefault() {}, shiftKey: false, altKey: false, isComposing: false});
        assert.equal(grid.address(), "B2");
        await panel.onkeydown({key: "ArrowDown", target: scroll, preventDefault() {}, shiftKey: true, altKey: false, isComposing: false});
        assert.equal(grid.selection(), "B2:D3");
        await panel.onkeydown({key: "ArrowUp", target: scroll, preventDefault() {}, shiftKey: true, altKey: false, isComposing: false});
        assert.equal(grid.selection(), "B2:D2");
        await panel.onkeydown({key: "Delete", target: scroll, preventDefault() {}, altKey: false, isComposing: false});
        assert.equal(operations.find(item => item.type === "clear")?.range, "B2:D2");
        await panel.onkeydown({ctrlKey: true, key: "c", target: scroll, preventDefault() {}, altKey: false, isComposing: false});
        assert.equal(operations.find(item => item.type === "copy")?.range, "B2:D2");
    }, {merges: [[2, 2, 4, 2]], cells: [{address: "B2", input: "Title", value: "Title", kind: "text"}]});
});

test("sheetGrid moves beyond the budget title merge", async () => {
    await withGrid(async ({grid, parent, operations}) => {
        const panel = parent.children[0];
        const scroll = panel.children.find(node => node.className === "sheet-scroll");
        async function command(key, shiftKey = false) {
            let prevented = false;
            const result = panel.onkeydown({key, target: scroll, shiftKey, preventDefault() { prevented = true; }});
            assert.ok(prevented, `${key} must cancel the browser default synchronously`);
            await result;
        }
        assert.equal(grid.selection(), "A1:D1");
        await command("ArrowRight", true);
        assert.equal(grid.selection(), "A1:E1");
        const outline = find(scroll, node => node.className === "sheet-selection-outline");
        const first = find(scroll, node => node.dataset?.address === "A1");
        const last = find(scroll, node => node.dataset?.address === "E1");
        assert.equal(outline.style.left, first.style.left);
        assert.equal(outline.style.top, first.style.top);
        assert.equal(parseFloat(outline.style.left) + parseFloat(outline.style.width),
            parseFloat(last.style.left) + parseFloat(last.style.width));
        assert.equal(outline.style.height, last.style.height);
        assert.equal(first["aria-selected"], true);
        assert.equal(last["aria-selected"], true);
        await command("Delete");
        assert.deepEqual(operations.at(-1), {type: "clear", range: "A1:E1"});
        await command("ArrowLeft");
        assert.equal(grid.address(), "A1");
        await command("ArrowRight");
        assert.equal(grid.address(), "E1");
        await command("Tab", true);
        assert.equal(grid.address(), "A1");
        await command("Enter");
        assert.equal(grid.address(), "A2");
        const input = find(panel, node => node.className === "sheet-input");
        panel.onkeydown({key: "ArrowLeft", target: input, preventDefault() { assert.fail("formula caret navigation must stay native"); }});
        const names = find(panel, node => node.className === "sheet-names-button");
        panel.onkeydown({key: "Enter", target: names, preventDefault() { assert.fail("button activation must stay native"); }});
        assert.equal(grid.address(), "A2");
    }, {merges: [[1, 1, 4, 1]], cells: [{address: "A1", input: "Budget", value: "Budget", kind: "text"}]});
});

test("serialized column width keys keep sparse lookup and cumulative offsets", () => {
    assert.equal(columnIndex("2"), 2);
    assert.equal(columnIndex(2), 2);
    assert.equal(columnIndex("B"), 2);
    assert.equal(columnIndex("AA"), 27);
    assert.deepEqual(sparseColumns({"2": 200, "3": 80, AA: 160}), {2: 200, 3: 80, 27: 160});
    assert.equal(parseNameRange("b5:c7"), "B5:C7");
    assert.equal(parseNameRange("B5"), "B5");
    assert.equal(parseNameRange("nope"), null);
    assert.match(formulaErrorStatus({input: "=F15+'ToDo/test.sheet'!B5", value: "#REF!"}), /ToDo\/test\.sheet/);
    assert.match(formulaErrorStatus({input: "=F15+'ToDo/test.sheet'!B5", value: "#REF!"}), /workspace root/);
});

test("Preview applies persisted column widths to headers, cells and later offsets", async () => {
    await withGrid(async ({parent, grid}) => {
        const panel = parent.children[0];
        const headerB = find(panel, node => node.dataset?.column === 2);
        const headerC = find(panel, node => node.dataset?.column === 3);
        const headerD = find(panel, node => node.dataset?.column === 4);
        const cellB = find(panel, node => node.dataset?.address === "B2");
        const merge = find(panel, node => node.dataset?.address === "B3");
        assert.equal(headerB.style.width, "200px");
        assert.equal(headerC.style.width, "80px");
        assert.equal(cellB.style.width, "200px");
        assert.equal(headerD.style.left, `${68 + 114 + 200 + 80}px`);
        assert.equal(merge.style.width, "280px");
        const canvas = find(panel, node => node.className === "sheet-canvas");
        const expected = 68 + (114 * 27) + (200 - 114) + (80 - 114) + (160 - 114);
        assert.equal(canvas.style.width, `${expected}px`);
        grid.update({
            cells: [
                {address: "B2", input: "3", value: "3", kind: "number"},
                {address: "AA1", input: "1", value: "1", kind: "number"},
            ],
            names: [],
            merges: [[2, 3, 3, 3]],
            column_widths: {},
        });
        assert.equal(find(panel, node => node.dataset?.column === 2).style.width, "114px");
        assert.equal(find(panel, node => node.dataset?.column === 4).style.left, `${68 + 114 * 3}px`);
    }, {
        column_widths: {"2": 200, "3": 80, "27": 160},
        merges: [[2, 3, 3, 3]],
        cells: [
            {address: "B2", input: "3", value: "3", kind: "number"},
            {address: "B3", input: "4", value: "4", kind: "number"},
            {address: "AA1", input: "1", value: "1", kind: "number"},
        ],
    });
});

test("Preview includes a saved width for an empty far column in the scroll extent", async () => {
    await withGrid(async ({parent}) => {
        const panel = parent.children[0];
        const canvas = find(panel, node => node.className === "sheet-canvas");
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const expected = 68 + (114 * 27) + (200 - 114);
        assert.equal(canvas.style.width, `${expected}px`);
        assert.equal(find(panel, node => node.dataset?.column === 27), null);
        scroll.scrollLeft = 114 * 26;
        scroll.onscroll();
        const headerAA = find(panel, node => node.dataset?.column === 27);
        const grip = find(scroll, node => node.className === "sheet-col-resize" && node.dataset.index === 27);
        const cellAA = find(panel, node => node.dataset?.address === "AA1");
        assert.equal(headerAA.style.width, "200px");
        assert.equal(headerAA.style.left, `${68 + 114 * 26}px`);
        assert.equal(grip.dataset.index, 27);
        assert.equal(cellAA.style.width, "200px");
        assert.equal(cellAA.style.left, headerAA.style.left);
    }, {
        column_widths: {"27": 200},
        cells: [
            {address: "A1", input: "1", value: "1", kind: "number"},
            {address: "D1", input: "4", value: "4", kind: "number"},
        ],
        names: [],
    });
});

function namesDialog(document) {
    const dialog = document.createElement("dialog");
    dialog.id = "sheet-names-dialog";
    const form = document.createElement("form");
    form.id = "sheet-names-form";
    const heading = document.createElement("div");
    heading.className = "sheet-names-heading";
    const title = document.createElement("h2");
    title.id = "sheet-names-heading";
    title.textContent = "Named ranges";
    const close = document.createElement("button");
    close.id = "sheet-names-cancel";
    close.type = "button";
    close.className = "icon-button";
    close.setAttribute("aria-label", "Close Named Ranges");
    heading.append(title, close);
    form.append(heading);
    const add = (tag, id) => {
        const node = document.createElement(tag);
        node.id = id;
        form.append(node);
        return node;
    };
    add("p", "sheet-names-empty");
    add("ul", "sheet-names-list");
    add("input", "sheet-names-name");
    add("output", "sheet-names-selection");
    add("input", "sheet-names-range");
    add("button", "sheet-names-use-selection");
    add("p", "sheet-names-error");
    add("p", "sheet-names-status");
    add("button", "sheet-names-goto");
    add("button", "sheet-names-rename");
    add("button", "sheet-names-retarget");
    add("button", "sheet-names-create");
    dialog.append(form);
    document.body.append(dialog);
    return dialog;
}

test("Names creates a range from the labeled form and keeps invalid text", async () => {
    const applied = [];
    await withGrid(async ({parent, document}) => {
        const dialog = namesDialog(document);
        const panel = parent.children[0];
        const button = find(panel, node => node.className === "sheet-names-button");
        button.onclick();
        assert.equal(dialog.open, true);
        assert.equal(dialog.querySelector("#sheet-names-range").value, "A1");
        dialog.querySelector("#sheet-names-name").value = "BudgetInputs";
        dialog.querySelector("#sheet-names-range").value = "B5:C7";
        await dialog.querySelector("#sheet-names-form").onsubmit({preventDefault() {}});
        assert.deepEqual(applied, [{type: "nameCreate", name: "BudgetInputs", range: "B5:C7"}]);
        assert.equal(dialog.querySelector("#sheet-names-status").textContent, "Created BudgetInputs = B5:C7");
        assert.ok(find(dialog, node => node.textContent === "BudgetInputs = B5:C7"));
        dialog.querySelector("#sheet-names-name").value = "budgetinputs";
        await dialog.querySelector("#sheet-names-form").onsubmit({preventDefault() {}});
        assert.equal(dialog.querySelector("#sheet-names-name").value, "budgetinputs");
        assert.match(dialog.querySelector("#sheet-names-error").textContent, /already exists/);
        dialog.querySelector("#sheet-names-cancel").onclick();
        assert.equal(dialog.open, false);
    }, {
        names: [],
        operate: async operation => {
            if (operation.type !== "nameCreate") return {names: applied.map(item => ({name: item.name, range: item.range}))};
            if (applied.some(item => item.name.toLowerCase() === operation.name.toLowerCase())) {
                throw new Error("named range already exists");
            }
            applied.push(operation);
            return {names: [{name: operation.name, range: operation.range}], source: "version: 2\n"};
        },
    });
});

function delayedNameApply(holder, state) {
    return async (operation, copyOnly, guard) => {
        const item = holder.item;
        state.started();
        await state.release;
        const view = state.reply(operation);
        const decision = acceptSheetOperationReply({
            guard, item, current: item, source: item.text, copyOnly,
        });
        if (decision === "canceled") return;
        if (decision !== "ok") throw new Error("The spreadsheet changed during validation. Try again.");
        if (view.upgrade) {
            state.prompts += 1;
            return;
        }
        item.text = view.source;
        state.history.push(operation);
        return view;
    };
}

test("Canceling Names before a delayed reply leaves the draft and history unchanged", async () => {
    for (const cancel of ["escape", "cancel"]) {
        for (const upgrade of [false, true]) {
            let release, started;
            const ready = new Promise(resolve => { started = resolve; });
            const released = new Promise(resolve => { release = resolve; });
            const state = {
                started, release: released, prompts: 0, history: [],
                reply: () => upgrade
                    ? {upgrade: {source: "version: 2\nnamedRanges:\n  BudgetInputs: \"A1\"\n"}, source: "version: 1\n"}
                    : {names: [{name: "BudgetInputs", range: "A1"}], source: "version: 2\nnamedRanges:\n  BudgetInputs: \"A1\"\n"},
            };
            const holder = {};
            await withGrid(async ({parent, document, item, grid}) => {
                holder.item = item;
                const dialog = namesDialog(document);
                const before = item.text;
                find(parent.children[0], node => node.className === "sheet-names-button").onclick();
                dialog.querySelector("#sheet-names-name").value = "BudgetInputs";
                const pending = dialog.querySelector("#sheet-names-form").onsubmit({preventDefault() {}});
                await ready;
                if (cancel === "escape") dialog.oncancel({preventDefault() {}});
                else dialog.querySelector("#sheet-names-cancel").onclick();
                assert.equal(dialog.open, false);
                release();
                await pending;
                assert.equal(item.text, before);
                assert.deepEqual(state.history, []);
                assert.equal(state.prompts, 0);
                grid.selection();
            }, {names: [], operate: delayedNameApply(holder, state)});
        }
    }
});

test("Names rename and retarget still apply when the dialog stays open", async () => {
    const applied = [];
    await withGrid(async ({parent, document}) => {
        const dialog = namesDialog(document);
        find(parent.children[0], node => node.className === "sheet-names-button").onclick();
        dialog.querySelector("#sheet-names-list").children[0].children[0].onclick();
        dialog.querySelector("#sheet-names-name").value = "BudgetVals";
        await dialog.querySelector("#sheet-names-rename").onclick();
        assert.deepEqual(applied.at(-1), {type: "nameRename", from: "Qty", to: "BudgetVals"});
        dialog.querySelector("#sheet-names-range").value = "B5:C8";
        await dialog.querySelector("#sheet-names-retarget").onclick();
        assert.deepEqual(applied.at(-1), {type: "nameRetarget", name: "BudgetVals", range: "B5:C8"});
        assert.equal(dialog.querySelector("#sheet-names-status").textContent, "BudgetVals now refers to B5:C8");
    }, {
        names: [{name: "Qty", range: "B5"}],
        operate: async operation => {
            applied.push(operation);
            if (operation.type === "nameRename") return {names: [{name: operation.to, range: "B5"}], source: "version: 2\n"};
            if (operation.type === "nameRetarget") return {names: [{name: operation.name, range: operation.range}], source: "version: 2\n"};
            return {names: []};
        },
    });
});

test("Destroying the Names grid ignores a delayed reply on both sheets", async () => {
    let release, started;
    const ready = new Promise(resolve => { started = resolve; });
    const released = new Promise(resolve => { release = resolve; });
    const first = {text: "version: 2\n", path: "book.sheet", sheetSelection: [1, 1], sheetAnchor: [1, 1]};
    const second = {text: "version: 2\ndata:\n  A1: 2\n", path: "other.sheet", sheetSelection: [1, 1], sheetAnchor: [1, 1]};
    const state = {
        started, release: released, prompts: 0, history: [],
        reply: () => ({names: [{name: "BudgetInputs", range: "A1"}], source: "version: 2\nnamedRanges:\n  BudgetInputs: \"A1\"\n"}),
    };
    const previous = {document: globalThis.document, ResizeObserver: globalThis.ResizeObserver};
    const {document} = sheetDom();
    globalThis.document = document;
    globalThis.ResizeObserver = class { observe() {} disconnect() {} };
    const dialog = namesDialog(document);
    const parent = document.createElement("div");
    const grid = sheetGrid(parent, first, {
        commit: async () => {}, cancel() {}, changed() {}, save: async () => {}, history() {}, report() {},
        operate: delayedNameApply({item: first}, state),
        clipboardWrite: async () => {}, clipboardRead: async () => ({text: ""}), formulaScan: async () => ({refs: []}),
    });
    grid.update({cells: [{address: "A1", input: "1", value: "1", kind: "number"}], names: [], merges: []});
    try {
        find(parent.children[0], node => node.className === "sheet-names-button").onclick();
        dialog.querySelector("#sheet-names-name").value = "BudgetInputs";
        const pending = dialog.querySelector("#sheet-names-form").onsubmit({preventDefault() {}});
        await ready;
        grid.destroy();
        const otherParent = document.createElement("div");
        const other = sheetGrid(otherParent, second, {
            commit: async () => {}, cancel() {}, changed() {}, save: async () => {}, history() {}, report() {},
            operate: async () => { throw new Error("the other sheet must stay idle"); },
            clipboardWrite: async () => {}, clipboardRead: async () => ({text: ""}), formulaScan: async () => ({refs: []}),
        });
        other.update({cells: [{address: "A1", input: "2", value: "2", kind: "number"}], names: [], merges: []});
        release();
        await pending;
        assert.equal(first.text, "version: 2\n");
        assert.equal(second.text, "version: 2\ndata:\n  A1: 2\n");
        assert.deepEqual(state.history, []);
        other.destroy();
    } finally {
        globalThis.document = previous.document;
        globalThis.ResizeObserver = previous.ResizeObserver;
    }
});

test("cut and paste sends one guarded move and puts only the selected cells on the clipboard", async () => {
    let clipboard;
    const calls = [];
    await withGrid(async ({parent, item}) => {
        const panel = parent.children[0];
        const grid = find(panel, node => node.className === "sheet-scroll");
        const key = value => panel.onkeydown({key:value, ctrlKey:true, target:grid, preventDefault() {}});
        const cutting = key("x");
        item.sheetSelection = [2, 1];
        const target = find(grid, node => node.dataset?.address === "B1");
        grid.onpointerdown({button:0, pointerId:1, target, preventDefault() {}});
        await grid.onpointerup({pointerId:1});
        await cutting;
        assert.ok(JSON.parse(clipboard.offish).sheetCut);
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        assert.doesNotMatch(clipboard.offish, /book\.sheet|version:/);
        await key("v");
        assert.deepEqual(calls, [
            {type:"copy", range:"A1"},
            {type:"move", range:"A1", origin:"B1"},
        ]);
        assert.equal(item.sheetCut, null);
        assert.equal(find(parent, node => node.className === "sheet-cut-outline"), null);
        await key("v");
        assert.equal(calls.at(-1).type, "paste");
    }, {
        operate: async (operation, copyOnly, guard) => {
            calls.push(operation);
            if (copyOnly) return {text:"1", offish:'{"version":1,"cells":[{"value":1}]}'};
            if (operation.type === "move") assert.ok(guard());
            return {};
        },
        clipboardWrite: async payload => { clipboard = payload; },
        clipboardRead: async () => clipboard,
    });
});

test("cut shows the source outline immediately without changing the selection", async () => {
    let release, started;
    const ready = new Promise(resolve => { started = resolve; });
    const released = new Promise(resolve => { release = resolve; });
    await withGrid(async ({parent, grid, item}) => {
        const panel = parent.children[0];
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const cutting = panel.onkeydown({key: "x", ctrlKey: true, target: scroll, preventDefault() {}});
        assert.equal(grid.selection(), "A1");
        assert.deepEqual(item.sheetSelection, [1, 1]);
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        const selectionOutline = find(parent, node => String(node.className).includes("sheet-selection-outline"));
        assert.ok(selectionOutline);
        assert.match(selectionOutline.className, /sheet-selection-under-cut/);
        assert.ok(find(parent, node => node.className === "sheet-fill"));
        await ready;
        release();
        await cutting;
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        await panel.onkeydown({key: "ArrowRight", target: scroll, preventDefault() {}});
        assert.equal(grid.selection(), "B1");
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        const moved = find(parent, node => node.className === "sheet-selection-outline");
        assert.ok(moved);
        assert.doesNotMatch(moved.className, /sheet-selection-under-cut/);
    }, {
        operate: async (operation, copyOnly) => copyOnly ? {text: "1", offish: '{"version":1,"cells":[{"value":1}]}'} : {},
        clipboardWrite: async () => { started(); await released; },
    });
});

test("Escape after a successful cut clears the outline and pastes as a copy", async () => {
    let clipboard;
    const calls = [];
    await withGrid(async ({parent, grid, item}) => {
        const panel = parent.children[0];
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const foot = find(panel, node => node.className === "sheet-foot");
        await panel.onkeydown({key: "x", ctrlKey: true, target: scroll, preventDefault() {}});
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        assert.match(foot.textContent, /^Cut /);
        await panel.onkeydown({key: "Escape", target: scroll, preventDefault() {}});
        assert.equal(grid.selection(), "A1");
        assert.equal(item.sheetCut, null);
        assert.equal(find(parent, node => node.className === "sheet-cut-outline"), null);
        assert.doesNotMatch(foot.textContent, /^Cut /);
        const selectionOutline = find(parent, node => node.className === "sheet-selection-outline");
        assert.ok(selectionOutline);
        await panel.onkeydown({key: "v", ctrlKey: true, target: scroll, preventDefault() {}});
        assert.equal(calls.at(-1).type, "paste");
        assert.ok(JSON.parse(clipboard.offish).sheetCut);
    }, {
        operate: async (operation, copyOnly) => {
            calls.push(operation);
            if (copyOnly) return {text: "1", offish: '{"version":1,"cells":[{"value":1}]}'};
            return {};
        },
        clipboardWrite: async payload => { clipboard = payload; },
        clipboardRead: async () => clipboard,
    });
});

test("Escape during a deferred cut write ignores the late reply and pastes as a copy", async () => {
    let clipboard, release, started;
    const ready = new Promise(resolve => { started = resolve; });
    const released = new Promise(resolve => { release = resolve; });
    const calls = [];
    await withGrid(async ({parent, grid, item}) => {
        const panel = parent.children[0];
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const foot = find(panel, node => node.className === "sheet-foot");
        const cutting = panel.onkeydown({key: "x", ctrlKey: true, target: scroll, preventDefault() {}});
        assert.ok(find(parent, node => node.className === "sheet-cut-outline"));
        await ready;
        await panel.onkeydown({key: "Escape", target: scroll, preventDefault() {}});
        assert.equal(grid.selection(), "A1");
        assert.equal(find(parent, node => node.className === "sheet-cut-outline"), null);
        release();
        await cutting;
        assert.equal(item.sheetCut, null);
        assert.equal(find(parent, node => node.className === "sheet-cut-outline"), null);
        assert.doesNotMatch(foot.textContent, /^Cut /);
        assert.ok(JSON.parse(clipboard.offish).sheetCut);
        await panel.onkeydown({key: "ArrowRight", target: scroll, preventDefault() {}});
        await panel.onkeydown({key: "v", ctrlKey: true, target: scroll, preventDefault() {}});
        assert.deepEqual(calls.map(item => item.type), ["copy", "paste"]);
        assert.equal(calls.at(-1).origin, "B1");
    }, {
        operate: async (operation, copyOnly) => {
            calls.push(operation);
            if (copyOnly) return {text: "1", offish: '{"version":1,"cells":[{"value":1}]}'};
            return {};
        },
        clipboardWrite: async payload => {
            clipboard = payload;
            started();
            await released;
        },
        clipboardRead: async () => clipboard,
    });
});

test("a sheet edit during a cut clipboard write discards the pending cut", async () => {
    let startWrite, finishWrite;
    const writing = new Promise(resolve => { startWrite = resolve; });
    const written = new Promise(resolve => { finishWrite = resolve; });
    await withGrid(async ({parent, item}) => {
        const panel = parent.children[0];
        const scroll = find(panel, node => node.className === "sheet-scroll");
        const cutting = panel.onkeydown({key: "x", ctrlKey: true, target: scroll, preventDefault() {}});
        await writing;
        item.text += "data:\n  A1: 2\n";
        finishWrite();
        await cutting;
        assert.equal(item.sheetCut, null);
        assert.equal(find(parent, node => node.className === "sheet-cut-outline"), null);
    }, {
        clipboardWrite: async () => { startWrite(); await written; },
    });
});

test("spreadsheet review previews styles and restores the current style when dismissed", async () => {
    await withGrid(async ({grid, parent}) => {
        const view = {cells: [{address: "A1", input: "1000", value: "1000", kind: "number", style: {color: "#123456"}}]};
        const cell = address => find(parent, node => node.dataset?.address === address);
        grid.update(view, {readOnly: true, review: {
            direct_addresses: ["A1", "B1"],
            styles: {
                A1: {style: {color: "#FFFFFF", background: "#243447"}, display: "1,000.00"},
                B1: {style: {background: "#243447"}, display: null},
            },
        }});
        assert.equal(cell("A1").textContent, "1,000.00");
        assert.equal(cell("A1").style.color, "#FFFFFF");
        assert.equal(cell("B1").style.background, "#243447");
        assert.ok(cell("A1").classList.contains("review-styled"));
        grid.update(view);
        assert.equal(cell("A1").textContent, "1000");
        assert.equal(cell("A1").style.color, "#123456");
        assert.equal(cell("B1").style.background, undefined);
        assert.ok(!cell("A1").classList.contains("review-styled"));
    });
});
