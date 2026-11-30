import assert from "node:assert/strict";
import { test } from "node:test";
import { setupConversation } from "../conversation.mjs";

function fixtureDOM(t, frames = []) {
    const nodes = new Map();
    function element() {
        const handlers = new Map();
        return {
            open: false, hidden: false, disabled: false, value: "", children: [],
            setAttribute() {},
            focus() { document.activeElement = this; },
            append(...children) { this.children.push(...children); },
            querySelectorAll() { return []; },
            replaceChildren(...children) { this.children = children; },
            addEventListener(type, action) { handlers.set(type, action); },
            hidePopover() { this.open = false; },
            showModal() { this.open = true; },
            close() {
                this.open = false;
                return handlers.get("close")?.();
            },
        };
    }
    const original = globalThis.document;
    const originalFrame = globalThis.requestAnimationFrame;
    globalThis.requestAnimationFrame = callback => frames.push(callback);
    globalThis.document = {
        createElement: element,
        getElementById(id) {
            if (!nodes.has(id)) nodes.set(id, element());
            return nodes.get(id);
        },
    };
    t.after(() => {
        globalThis.document = original;
        globalThis.requestAnimationFrame = originalFrame;
    });
    return id => document.getElementById(id);
}

const setting = {
    labelForPath: path => path,
    getFolder: () => "root-0",
    onEditApproved() {},
    getSelection: () => ({path: "root-0/brief.md", base: "revision", from: 0, to: 5}),
    reviewProposal() { assert.fail("A cancelled turn cannot launch review."); },
};

test("history boxes prompts and scrolls after layout for a new turn and streamed text", async t => {
    const frames = [];
    const $ = fixtureDOM(t, frames);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const message = {id: "new", provider: "offline", prompt: "New prompt", answer: "",
        references: 0, outcome: "interrupted"};
    const delta = Promise.withResolvers();
    const invoke = command => {
        switch (command) {
            case "conversation_history": return [{...message, id: "old", provider: "codex", prompt: "Old prompt", answer: "Old reply"}];
            case "prepare_agent_turn": return {id: message.id, prompt: message.prompt, files: []};
            case "approve_agent_turn": return {...message};
            case "poll_agent_turn": return delta.promise;
            default: assert.fail(command);
        }
    };
    await setupConversation({...setting, invoke})(true);
    const list = $("conversation-history");
    const [prompt, reply] = list.children[0].children;
    assert.equal(prompt.className, "conversation-user-prompt");
    assert.equal(prompt.textContent, "Old prompt");
    assert.equal(reply.className, undefined);
    assert.equal(reply.textContent, "Old reply");
    list.scrollHeight = 200;
    frames.shift()();
    assert.equal(list.scrollTop, 200);

    list.scrollTop = 0;
    $("conversation-prompt").value = message.prompt;
    await $("conversation-form").onsubmit({preventDefault() {}});
    await $("context-approve").onclick();
    assert.equal(list.scrollTop, 0);
    assert.equal(list.children.at(-1).children[0].textContent, "New prompt");
    list.scrollHeight = 300;
    assert.equal(frames.length, 1);
    frames.shift()();
    assert.equal(list.scrollTop, 300);

    list.scrollTop = 0;
    t.mock.timers.tick(400);
    delta.resolve({type: "delta", text: "New reply"});
    await delta.promise;
    await Promise.resolve();
    assert.equal(list.scrollTop, 0);
    assert.equal(list.children.at(-1).children[1].textContent, "New reply");
    list.scrollHeight = 400;
    assert.equal(frames.length, 1);
    frames.shift()();
    assert.equal(list.scrollTop, 400);
});

test("history shows streaming and exceptions without a routine success line", async t => {
    const frames = [];
    const $ = fixtureDOM(t, frames);
    const restored = [
        {id: "done", provider: "offline", prompt: "Summarize", answer: "Ready", outcome: "complete", references: 2},
        {id: "stopped", provider: "offline", prompt: "Stop", answer: "Partial", outcome: "interrupted", references: 1},
        {id: "cancelled", provider: "offline", prompt: "Cancel", answer: "", outcome: "cancelled", references: 0},
        {id: "failed", provider: "offline", prompt: "Fail", answer: "", outcome: "failed", references: 3},
        {id: "stale", provider: "offline", prompt: "Stale", answer: "Old", outcome: "stale", references: 1},
        {id: "blank", provider: "offline", prompt: "Blank", answer: "Text", references: 4},
    ];
    const running = {id: "live", provider: "offline", prompt: "Stream", answer: "", references: 2, outcome: "complete"};
    const invoke = command => {
        if (command === "conversation_history") return restored;
        if (command === "prepare_agent_turn") return {id: running.id, prompt: running.prompt, files: []};
        if (command === "approve_agent_turn") return running;
        return new Promise(() => {});
    };
    await setupConversation({...setting, invoke})(true);
    const rows = $("conversation-history").children;
    assert.equal(rows[0].children.length, 2);
    assert.equal(rows[0].children.some(child => child.tagName === "small" || child.textContent?.includes("reference")), false);
    assert.equal(rows[0].children[1].textContent, "Ready");
    assert.equal(rows[1].children.at(-1).textContent, "Interrupted");
    assert.equal(rows[2].children.at(-1).textContent, "Cancelled");
    assert.equal(rows[3].children.at(-1).textContent, "Failed");
    assert.equal(rows[4].children.at(-1).textContent, "Proposal unavailable");
    assert.equal(rows[5].children.length, 2);
    for (const row of rows) {
        assert.equal([...row.children].some(child => String(child.textContent).includes("reference")), false);
        assert.equal([...row.children].some(child => child.textContent === "undefined"), false);
    }

    $("conversation-prompt").value = running.prompt;
    await $("conversation-form").onsubmit({preventDefault() {}});
    await $("context-approve").onclick();
    const live = $("conversation-history").children.at(-1);
    assert.equal(live.children[0].textContent, "Stream");
    assert.equal(live.children.at(-1).textContent, "Streaming");
    assert.equal(live.children.at(-1).textContent.includes("reference"), false);
});

test("Enter prepares context for approval and declining starts no provider", async t => {
    const $ = fixtureDOM(t);
    const invoke = t.mock.fn(async (command, args) => {
        if (command === "conversation_history") return [];
        if (command === "prepare_agent_turn") {
            assert.equal(args.request.prompt, "Please revise.");
            return {
                id: "turn", prompt: "Please revise.",
                selection: {path: "root-0/brief.md", text: "<private>"},
                files: [{path: "root-0/ref.txt", text: "Reference excerpt."}],
            };
        }
        assert.equal(command, "cancel_agent_turn");
        assert.deepEqual(args, {id: "turn"});
    });
    await setupConversation({...setting, invoke})(true);
    const prompt = $("conversation-prompt");
    const form = $("conversation-form");
    form.requestSubmit = t.mock.fn(submitter => {
        assert.equal(submitter, $("conversation-send"));
        return form.onsubmit({preventDefault() {}});
    });
    const preventDefault = t.mock.fn();
    for (const modifier of [{shiftKey: true}, {isComposing: true}, {ctrlKey: true}]) {
        prompt.onkeydown({key: "Enter", preventDefault, ...modifier});
    }
    assert.equal(preventDefault.mock.callCount(), 0);
    prompt.onkeydown({key: "Enter", repeat: true, preventDefault});
    assert.equal(form.requestSubmit.mock.callCount(), 0);
    prompt.value = "Please revise.";
    prompt.onkeydown({key: "Enter", preventDefault});
    assert.equal(preventDefault.mock.callCount(), 2);
    await form.requestSubmit.mock.calls[0].result;
    assert.equal($("context-dialog").open, true);
    prompt.onkeydown({key: "Enter", preventDefault});
    assert.equal(form.requestSubmit.mock.callCount(), 1);
    assert.ok($("context-items").children.some(node => node.textContent === "<private>"));
    assert.deepEqual(invoke.mock.calls.map(call => call.arguments[0]),
        ["conversation_history", "prepare_agent_turn"]);
    await $("context-deny").onclick();
    assert.equal($("context-dialog").open, false);
    assert.equal($("context-items").children.length, 0);
    assert.equal($("conversation-history").hidden, true);
    assert.equal($("conversation-status").textContent, "Context was declined.");
});

test("a proposal arriving after cancellation cannot enter inline review", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const message = {id: "turn", prompt: "Please revise.", answer: "", references: 0, outcome: "interrupted"};
    const late = Promise.withResolvers();
    const invoke = t.mock.fn(async command => {
        switch (command) {
            case "conversation_history": return [];
            case "prepare_agent_turn": return {
                id: message.id, prompt: message.prompt,
                selection: {path: "root-0/brief.md", text: "Hello"}, files: [],
            };
            case "approve_agent_turn": return {...message};
            case "poll_agent_turn": return late.promise;
            case "cancel_agent_turn": return {...message, outcome: "cancelled"};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    $("conversation-prompt").value = message.prompt;
    await $("conversation-form").onsubmit({preventDefault() {}});
    await $("context-approve").onclick();
    t.mock.timers.tick(1000);
    assert.equal(invoke.mock.calls.at(-1).arguments[0], "poll_agent_turn");
    await $("conversation-cancel").onclick();
    late.resolve({type: "done", message: {...message, outcome: "complete"}, staged: {path: "root-0/brief.md"}});
    await late.promise;
    await Promise.resolve();
    assert.equal($("conversation-review").hidden, true);
    assert.equal($("conversation-status").textContent, "Turn cancelled.");
});

test("Codex approval discloses the external destination and approves the prepared ID only", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "chatgpt_connected": return true;
            case "codex_models": return {account_specific: true, models: [
                {model: "sample", name: "Sample model", efforts: ["high"], default_effort: "high", fast: true},
            ]};
            case "prepare_agent_turn":
                assert.equal(args.request.provider, "codex");
                assert.deepEqual(args.request.settings, {model: "sample", effort: "high", fast: true});
                return {
                    id: "codex-turn", provider: "codex", prompt: "Revise.",
                    selection: {path: "root-0/brief.md", text: "Approved excerpt."}, files: [],
                };
            case "approve_agent_turn":
                assert.deepEqual(args, {id: "codex-turn"});
                return {id: "codex-turn", provider: "codex", prompt: "Revise.", answer: "",
                    references: 0, outcome: "interrupted"};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    assert.equal($("conversation-model-current").textContent, "Offline");
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();
    assert.equal($("conversation-model-current").textContent, "Sample model");
    assert.equal($("conversation-fast-label").hidden, false);
    $("conversation-effort").value = "high";
    $("conversation-fast").checked = true;
    $("conversation-prompt").value = "Revise.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.match($("context-intro").textContent, /to OpenAI using your ChatGPT plan/);
    assert.equal($("conversation-provider").disabled, true);
    assert.ok(!invoke.mock.calls.some(call => call.arguments[0] === "approve_agent_turn"));
    await $("context-approve").onclick();
    assert.equal(invoke.mock.calls.at(-1).arguments[0], "approve_agent_turn");
});

test("an Edit result opens inline review automatically and a whole document needs no selection", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const captured = {path: "root-0/brief.md", base: "rev"};
    const entry = {id: "edit-turn", prompt: "Revise.", answer: "", references: 0, outcome: "interrupted"};
    const staged = {path: captured.path, proposal: {base_revision: "rev"}};
    const entered = Promise.withResolvers();
    const onEditApproved = t.mock.fn();
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "prepare_agent_turn":
                assert.deepEqual(args.request.selection, captured);
                assert.equal(args.request.mode, "edit");
                return {id: entry.id, mode: "edit", prompt: entry.prompt,
                    selection: {...captured, whole: true, text: "Body"}, files: []};
            case "approve_agent_turn": return {...entry};
            case "poll_agent_turn": return {type: "done", message: {...entry, outcome: "complete"}, staged};
            default: assert.fail(command);
        }
    });
    await setupConversation({
        ...setting, invoke, onEditApproved, getSelection: () => captured,
        reviewProposal(value) { entered.resolve(value); },
    })(true);
    $("conversation-mode").value = "edit";
    $("conversation-prompt").value = entry.prompt;
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.ok($("context-items").children.some(node => node.textContent === "Document body in root-0/brief.md"));
    assert.equal(onEditApproved.mock.callCount(), 0);
    await $("context-approve").onclick();
    assert.deepEqual(onEditApproved.mock.calls.map(call => call.arguments), [[captured.path]]);
    t.mock.timers.tick(400);
    assert.deepEqual(await entered.promise, staged);
    await Promise.resolve();
    assert.equal($("conversation-review").hidden, true);
});
