import assert from "node:assert/strict";
import { test } from "node:test";
import { setupConversation } from "../conversation.mjs";

function fixtureDOM(t, frames = []) {
    const nodes = new Map();
    function element(tag = "") {
        const handlers = new Map();
        return {
            tag, open: false, hidden: false, disabled: false, value: "", children: [],
            setAttribute() {},
            focus() { document.activeElement = this; },
            append(...children) { this.children.push(...children); },
            querySelector(selector) {
                const walk = nodes => {
                    for (const node of nodes) {
                        if (node.tag === selector) return node;
                        const found = walk(node.children ?? []);
                        if (found) return found;
                    }
                    return null;
                };
                return walk(this.children);
            },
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
        createElement: tag => element(tag),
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
    getEditTarget() { return null; },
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
            case "list_directory":
                return args?.path
                    ? [{name: "brief.md", kind: "markdown", label: "brief.md"}]
                    : [{name: "root-0", kind: "root", label: "Pilot"}];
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
        ...setting, invoke, onEditApproved,
        getEditTarget(path) {
            assert.equal(path, captured.path);
            return captured;
        },
        reviewProposal(value) { entered.resolve(value); },
    })(true);
    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    $("conversation-target-open").onclick();
    for (let step = 0; step < 8; step += 1) await Promise.resolve();
    $("mention-entries").querySelector("button").onclick();
    for (let step = 0; step < 8; step += 1) await Promise.resolve();
    const choose = $("mention-entries").querySelector("button");
    assert.equal(choose.textContent, "Set brief.md as edit target");
    choose.onclick();
    assert.equal($("conversation-target").hidden, false);
    assert.match($("conversation-target-name").textContent, /brief\.md/);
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
    assert.equal($("conversation-target").hidden, true);
});

test("Ask and file creation ignore the open document, draft, and highlight", async t => {
    const $ = fixtureDOM(t);
    const flush = async () => {
        for (let step = 0; step < 8; step += 1) await Promise.resolve();
    };
    const decline = async () => {
        $("context-deny").onclick();
        await flush();
    };
    let targetState = () => { throw new Error("Ask must not read the editor"); };
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "cancel_agent_turn": return null;
            case "list_directory":
                return args.path ? [
                    {name: "brief.md", kind: "markdown"},
                    {name: "closed.md", kind: "markdown"},
                ] : [{name: "root-0", kind: "root", label: "Pilot"}];
            case "prepare_agent_turn":
                return {id: "turn", mode: args.request.mode, prompt: args.request.prompt,
                    selection: args.request.selection, creation_folder: args.request.folder
                        ? {label: "Pilot"} : null, files: args.request.mentions};
            default: assert.fail(command);
        }
    });
    await setupConversation({
        ...setting, invoke,
        getEditTarget(path) { return targetState(path); },
    })(true);

    $("conversation-prompt").value = "What is the schedule?";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const ask = invoke.mock.calls.find(call => call.arguments[0] === "prepare_agent_turn").arguments[1];
    assert.equal(ask.request.mode, "ask");
    assert.equal(ask.request.selection, null);
    assert.deepEqual(ask.request.mentions, []);
    assert.equal(ask.request.folder, null);
    await decline();

    $("conversation-mention").onclick();
    await flush();
    $("mention-entries").querySelector("button").onclick();
    await flush();
    const mentionFile = $("mention-entries").children.find(item =>
        item.children[0].textContent === "brief.md").children[0];
    mentionFile.onclick();
    assert.equal($("conversation-target").hidden, true);
    $("conversation-prompt").value = "What does the brief say?";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const referenced = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(referenced.selection, null);
    assert.deepEqual(referenced.mentions, [{path: "root-0/brief.md", directory: false}]);
    await decline();

    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    $("conversation-prompt").value = "Create a note.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const created = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(created.selection, null);
    assert.equal(created.folder, "root-0");
    assert.ok($("context-items").children.some(node =>
        node.textContent === "Pilot" && node.tag === "pre"));
    await decline();

    targetState = () => undefined;
    $("conversation-target-open").onclick();
    await flush();
    $("mention-entries").querySelector("button").onclick();
    await flush();
    $("mention-entries").children.find(item =>
        item.children[0].textContent === "Set closed.md as edit target").children[0].onclick();
    $("conversation-prompt").value = "Revise the closed file.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.match($("conversation-status").textContent, /Save the edit target/);
    assert.equal(invoke.mock.calls.filter(call => call.arguments[0] === "prepare_agent_turn").length, 3);

    targetState = path => {
        assert.equal(path, "root-0/closed.md");
        return {path};
    };
    $("conversation-prompt").value = "Revise the closed file.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const editing = invoke.mock.calls.at(-1).arguments[1].request;
    assert.deepEqual(editing.selection, {path: "root-0/closed.md"});
    assert.equal(editing.folder, null);
    assert.equal("from" in editing.selection, false);
    assert.deepEqual(editing.mentions, [{path: "root-0/brief.md", directory: false}]);
    await decline();
    assert.equal($("conversation-target").hidden, false);
    $("conversation-target-clear").onclick();
    assert.equal($("conversation-target").hidden, true);
    $("conversation-mode").value = "ask";
    $("conversation-mode").onchange();
    assert.equal($("conversation-target-open").hidden, true);
});

test("history labels consulted sources with workspace paths and actual line ranges", async t => {
    const $ = fixtureDOM(t);
    await setupConversation({
        ...setting,
        labelForPath: path => path.replace("root-0/", "Pilot/"),
        invoke: async command => {
            assert.equal(command, "conversation_history");
            return [{
                id: "sourced", prompt: "Find the date.", answer: "14 December.", outcome: "complete",
                sources: [{path: "root-0/notes.md", line: 2, end_line: 4},
                    {path: "root-0/date.md", line: 1, end_line: 1}],
            }];
        },
    })(true);
    const row = $("conversation-history").children[0];
    assert.equal(row.children.at(-1).textContent, "Sources: Pilot/notes.md:2–4, Pilot/date.md:1");
});

test("Find target is captured before the busy render and named at approval", async t => {
    const $ = fixtureDOM(t);
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "prepare_agent_turn":
                return {
                    id: "turn", mode: args.request.mode, prompt: args.request.prompt, selection: null,
                    creation_folder: null, files: [],
                    research: args.request.research?.find_target ? {
                        summary: "Find one saved file in Pilot.", find_target: true,
                    } : null,
                };
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    $("conversation-research").value = "folder";
    $("conversation-research").onchange();
    $("conversation-find-target").checked = true;
    $("conversation-prompt").value = "Revise the dated note.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const request = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(request.mode, "edit");
    assert.equal(request.selection, null);
    assert.equal(request.folder, null);
    assert.deepEqual(request.research, {scope: "folder", folder: "root-0", find_target: true});
    assert.equal($("conversation-find-target").checked, true);
    assert.ok($("context-items").children.some(node => node.textContent === "Find one saved file"));
    assert.ok($("context-items").children.some(node => node.textContent === "Find one saved file in Pilot."));
    $("conversation-mode").value = "ask";
    $("conversation-mode").onchange();
    assert.equal($("conversation-find-target").checked, false);
});
