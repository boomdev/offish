import assert from "node:assert/strict";
import test from "node:test";
import {createExportTemplatePicker, templateOptionIndex, templateSelectionAfterRemoval} from "../export-templates.mjs";

test("template list keys move within the list and stop at the ends", () => {
    assert.equal(templateOptionIndex(-1, 3, "ArrowDown"), 0);
    assert.equal(templateOptionIndex(0, 3, "ArrowDown"), 1);
    assert.equal(templateOptionIndex(2, 3, "ArrowDown"), 2);
    assert.equal(templateOptionIndex(0, 3, "ArrowUp"), 0);
    assert.equal(templateOptionIndex(2, 3, "ArrowUp"), 1);
    assert.equal(templateOptionIndex(1, 3, "Home"), 0);
    assert.equal(templateOptionIndex(0, 3, "End"), 2);
    assert.equal(templateOptionIndex(1, 3, "ArrowLeft"), null);
    assert.equal(templateOptionIndex(0, 0, "ArrowDown"), null);
});

test("removing the selected custom template falls back to the built-in entry", () => {
    const entries = [
        {id: "builtin", builtin: true},
        {id: "one", builtin: false},
        {id: "two", builtin: false},
    ];
    assert.equal(templateSelectionAfterRemoval(entries, "one", "one"), "builtin");
    assert.equal(templateSelectionAfterRemoval(entries, "two", "one"), "two");
});

function picker() {
    const elements = new Map();
    const requests = [];
    const document = {
        createElement: () => element(),
        getElementById: id => $("export-templates-list").children.find(child => child.id === id),
    };
    function element() {
        return {
            children: [],
            isConnected: true,
            setAttribute() {},
            replaceChildren(...children) { this.children = children; },
            addEventListener() {},
            showModal() { this.open = true; },
            close() { this.open = false; },
            focus() { document.activeElement = this; },
        };
    }
    function $(id) {
        if (!elements.has(id)) elements.set(id, element());
        return elements.get(id);
    }
    const invoke = (command, args) => new Promise(resolve => requests.push({command, args, resolve}));
    const open = createExportTemplatePicker({$, document, invoke});
    const control = name => $(`export-templates-${name}`);
    const labels = () => control("list").children.map(option => option.textContent);
    return {open, control, labels, requests};
}

const builtin = label => [{id: "builtin", label, builtin: true}];
const settle = () => new Promise(setImmediate);

test("a late DOCX list cannot replace the PDF list after a format switch", async () => {
    const {open, control, labels, requests} = picker();
    const done = open({mode: "manage", format: "docx"});
    control("format").value = "pdf";
    control("format").onchange();
    assert.deepEqual(requests.map(request => request.args.format), ["docx", "pdf"]);
    requests[1].resolve(builtin("PDF"));
    await settle();
    requests[0].resolve(builtin("DOCX"));
    await settle();
    assert.deepEqual(labels(), ["PDF"]);
    control("cancel").onclick();
    assert.equal(await done, null);
});

test("canceling pending validation leaves a later picker open and returns its own selection", async () => {
    const {open, control, requests} = picker();
    const old = open({mode: "export", format: "docx"});
    requests[0].resolve(builtin("DOCX"));
    await settle();
    const checking = control("continue").onclick();
    assert.equal(control("continue").disabled, true);
    assert.deepEqual(requests[1].args, {format: "docx", id: "builtin"});
    control("cancel").onclick();
    assert.equal(await old, null);

    const reopened = open({mode: "export", format: "pdf"});
    requests[2].resolve(builtin("PDF"));
    await settle();
    requests[1].resolve("DOCX");
    await checking;
    const confirming = control("continue").onclick();
    assert.deepEqual(requests[3].args, {format: "pdf", id: "builtin"});
    requests[3].resolve("PDF");
    await confirming;
    assert.deepEqual(await reopened, {id: "builtin", label: "PDF"});
});

test("an import can finish after close without changing the new picker", async () => {
    const {open, control, labels, requests} = picker();
    const old = open({mode: "manage", format: "docx"});
    requests[0].resolve(builtin("DOCX"));
    await settle();
    const adding = control("add").onclick();
    assert.equal(control("format").disabled, true);
    control("cancel").onclick();
    assert.equal(await old, null);
    const reopened = open({mode: "manage", format: "pdf"});
    requests[2].resolve(builtin("PDF"));
    await settle();
    requests[1].resolve({id: "custom", label: "New DOCX"});
    await adding;
    assert.deepEqual(labels(), ["PDF"]);
    assert.equal(requests.length, 3);
    control("cancel").onclick();
    assert.equal(await reopened, null);
});
