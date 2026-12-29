import assert from "node:assert/strict";
import { test } from "node:test";
import { declaredModels, setupConversation as setupChatConversation } from "../conversation.mjs";

function setupConversation({invoke, ...options}) {
    return setupChatConversation({...options, invoke(command, args) {
        if (command === "list_chats") return Promise.resolve({
            scope: 1, active: 1, chats: [{id: 1, open: true, title: "Chat 1"}],
        });
        if (command === "chat_settings") return Promise.resolve({
            provider: "", model: "", effort: "", fast: false, mode: "ask",
        });
        if (command === "save_chat_settings") return Promise.resolve(null);
        return invoke(command, args);
    }});
}

function lastChild(nodes) {
    return nodes.item(nodes.length - 1);
}

function childList(items) {
    const nodes = {
        length: items.length,
        item(index) { return index >= 0 && index < items.length ? items[index] : null; },
        *[Symbol.iterator]() { yield* items; },
    };
    items.forEach((item, index) => { nodes[index] = item; });
    return nodes;
}

function fixtureDOM(t, frames = []) {
    const nodes = new Map();
    function element(tag = "") {
        const handlers = new Map();
        const items = [];
        const node = {
            tag, open: false, hidden: false, disabled: false, value: "", _text: "",
            get children() { return childList(items); },
            get textContent() {
                return items.length ? items.map(child => child.textContent ?? "").join("") : node._text;
            },
            set textContent(value) {
                node._text = value == null ? "" : String(value);
                items.length = 0;
            },
            setAttribute() {},
            focus() { document.activeElement = this; },
            append(...children) {
                for (const child of children) {
                    if (child.parentNode && child.parentNode !== node) child.remove();
                    child.parentNode = node;
                    items.push(child);
                }
            },
            remove() {
                const parent = this.parentNode;
                if (!parent) return;
                parent.replaceChildren(...[...parent.children].filter(child => child !== this));
            },
            querySelector(selector) {
                const walk = current => {
                    for (const child of current) {
                        if (child.tag === selector || child.className === selector) return child;
                        const found = walk(child.children);
                        if (found) return found;
                    }
                    return null;
                };
                return walk(this.children);
            },
            querySelectorAll() { return []; },
            replaceChildren(...children) {
                items.length = 0;
                this.append(...children);
            },
            addEventListener(type, action) { handlers.set(type, action); },
            click() { return this.onclick ? this.onclick() : handlers.get("click")?.(); },
            hidePopover() { this.open = false; },
            showModal() { this.open = true; },
            close() {
                this.open = false;
                return handlers.get("close")?.();
            },
        };
        return node;
    }
    const original = globalThis.document;
    const originalFrame = globalThis.requestAnimationFrame;
    globalThis.requestAnimationFrame = callback => frames.push(callback);
    globalThis.document = {
        createElement: tag => element(tag),
        createElementNS: (_, tag) => element(tag),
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

            case "send_workspace_turn": return {...message};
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
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.equal(list.scrollTop, 0);
    assert.equal(lastChild(list.children).children[0].textContent, "New prompt");
    list.scrollHeight = 300;
    assert.equal(frames.length, 1);
    frames.shift()();
    assert.equal(list.scrollTop, 300);

    list.scrollTop = 0;
    t.mock.timers.tick(400);
    delta.resolve({type: "delta", text: "New reply", activity: "Offish tools · Headings only", usage: {session: 12345, last: 412, window: 64000}});
    await delta.promise;
    await Promise.resolve();
    assert.equal(list.scrollTop, 0);
    assert.equal($("conversation-status").textContent, "Offish tools · Headings only");
    assert.equal(lastChild(list.children).children[1].textContent, "New reply");
    assert.equal(lastChild(lastChild(list.children).children).textContent, "Streaming · 12,345 session tokens · 412 tokens in last request · 64,000 token context window");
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

        if (command === "send_workspace_turn") return running;
        return new Promise(() => {});
    };
    await setupConversation({...setting, invoke})(true);
    const rows = $("conversation-history").children;
    assert.equal(rows[0].children[2].title, "Copy Markdown to clipboard");
    assert.equal([...rows[0].children].some(child => child.tagName === "small" || child.textContent?.includes("reference")), false);
    assert.equal(rows[0].children[1].textContent, "Ready");
    assert.equal(lastChild(rows[1].children).textContent, "Interrupted");
    assert.equal(lastChild(rows[2].children).textContent, "Cancelled");
    assert.equal(lastChild(rows[3].children).textContent, "Failed");
    assert.equal(lastChild(rows[4].children).textContent, "Proposal unavailable");
    assert.equal(rows[5].children[2].title, "Copy Markdown to clipboard");
    for (const row of rows) {
        assert.equal([...row.children].some(child => String(child.textContent).includes("reference")), false);
        assert.equal([...row.children].some(child => child.textContent === "undefined"), false);
    }

    $("conversation-prompt").value = running.prompt;
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const live = lastChild($("conversation-history").children);
    assert.equal(live.children[0].textContent, "Stream");
    assert.equal(lastChild(live.children).textContent, "Waiting");
    assert.equal(lastChild(live.children).textContent.includes("reference"), false);
});

test("a live answer streams before the final text and cancellation drops later output", async t => {
    const frames = [];
    const $ = fixtureDOM(t, frames);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const polls = [
        {type: "delta", text: "Hel"},
        {type: "delta", text: "lo"},
        {type: "done", message: {id: "turn", prompt: "Ask", answer: "Hello", outcome: "complete"}, staged: null},
    ];
    const invoke = command => {
        if (command === "conversation_history") return [{id: "old", prompt: "Earlier", answer: "Kept", outcome: "complete"}];

        if (command === "send_workspace_turn") return {id: "turn", prompt: "Ask", answer: ""};
        if (command === "poll_agent_turn") return polls.shift();
        if (command === "cancel_agent_turn") return {id: "turn", prompt: "Ask", answer: "Hel", outcome: "cancelled"};
        assert.fail(command);
    };
    await setupConversation({...setting, invoke})(true);
    const list = $("conversation-history");
    $("conversation-prompt").value = "Ask";
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    frames.splice(0).forEach(frame => frame());
    list.clientHeight = 120;
    list.scrollHeight = 400;
    list.scrollTop = 0;
    const row = lastChild(list.children);
    assert.equal(lastChild(row.children).textContent, "Waiting");
    const focused = $("conversation-cancel");
    focused.focus();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(row.children[1].textContent, "Hel");
    assert.equal(lastChild(row.children).textContent, "Streaming");
    assert.equal(document.activeElement, focused);
    frames.splice(0).forEach(frame => frame());
    assert.equal(list.scrollTop, 0);
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(lastChild(list.children).children[1].textContent, "Hello");
    assert.equal([...lastChild(list.children).children].filter(child => child.textContent === "Hello").length, 1);
    assert.equal(list.children[0].children[1].textContent, "Kept");
});

test("cancellation before or after the first delta drops queued output", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    let polls = [];
    let release = () => {};
    const invoke = command => {
        if (command === "conversation_history") return [];

        if (command === "send_workspace_turn") return {id: "turn", prompt: "Ask", answer: ""};
        if (command === "poll_agent_turn") return polls.shift();
        if (command === "cancel_agent_turn") return {id: "turn", prompt: "Ask", answer: "Seen", outcome: "cancelled"};
        assert.fail(command);
    };
    await setupConversation({...setting, invoke})(true);
    async function approve() {
        $("conversation-prompt").value = "Ask";
        $("conversation-provider").value = "offline";
        await $("conversation-form").onsubmit({preventDefault() {}});
    }
    polls = [new Promise(resolve => { release = resolve; })];
    await approve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await $("conversation-cancel").onclick();
    release({type: "delta", text: "too late"});
    release({type: "done", message: {id: "turn", answer: "too late", outcome: "complete"}, staged: {kind: "edit"}});
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(lastChild(lastChild($("conversation-history").children).children).textContent, "Cancelled");
    assert.equal($("conversation-status").textContent, "Turn cancelled.");
    assert.equal([...lastChild($("conversation-history").children).children].some(child => child.textContent?.includes("too late")), false);

    polls = [{type: "delta", text: "Seen"}];
    await approve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(lastChild($("conversation-history").children).children[1].textContent, "Seen");
    await $("conversation-cancel").onclick();
    polls = [{type: "delta", text: " STAGED-ONLY"}, {type: "done", message: {id: "turn", answer: "Seen STAGED-ONLY", outcome: "complete"}, staged: {kind: "edit"}}];
    t.mock.timers.tick(400);
    await Promise.resolve();
    const row = lastChild($("conversation-history").children);
    assert.equal(row.children[1].textContent, "Seen");
    assert.equal(lastChild(row.children).textContent, "Cancelled");
    assert.equal($("conversation-status").textContent, "Turn cancelled.");
});

test("completion, failure, and cancellation update the live row without jumping upward", async t => {
    const frames = [];
    const $ = fixtureDOM(t, frames);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const polls = [
        {type: "delta", text: "Partial"},
        {type: "done", message: {
            id: "turn", prompt: "Ask", answer: "You’re in Ask mode. Switch to Edit mode and send the request again to propose this change.",
            outcome: "complete", sources: [{path: "root-0/notes.md", line: 2, end_line: 4}],
        }, staged: null},
        {type: "delta", text: "Working"},
        {type: "failed", message: {id: "turn", prompt: "Ask", answer: "", outcome: "failed"}, error: "Codex could not finish this turn."},
    ];
    const invoke = command => {
        if (command === "conversation_history") return [];

        if (command === "send_workspace_turn") return {id: "turn", prompt: "Ask", answer: ""};
        if (command === "poll_agent_turn") return polls.shift();
        if (command === "cancel_agent_turn") return {id: "turn", prompt: "Ask", answer: "Working", outcome: "cancelled"};
        assert.fail(command);
    };
    await setupConversation({...setting, labelForPath: path => path, invoke})(true);
    const list = $("conversation-history");
    async function start() {
        $("conversation-prompt").value = "Ask";
        $("conversation-provider").value = "offline";
        await $("conversation-form").onsubmit({preventDefault() {}});
        frames.splice(0);
        list.clientHeight = 80;
        list.scrollHeight = 300;
        list.scrollTop = 0;
    }
    await start();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.forEach(frame => frame());
    const done = lastChild(list.children);
    assert.equal(done.children.item(1).textContent, "You’re in Ask mode. Switch to Edit mode and send the request again to propose this change.");
    assert.equal([...done.children].some(child => child.textContent === "Waiting" || child.textContent === "Streaming"), false);
    assert.equal([...done.children].some(child => child.textContent.endsWith("root-0/notes.md:2–4")), true);
    assert.equal(list.scrollTop, 0);

    await start();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.forEach(frame => frame());
    const failed = lastChild(list.children);
    assert.equal(lastChild(failed.children).textContent, "Failed");
    assert.equal([...failed.children].some(child => child.textContent === "Streaming"), false);
    assert.equal(list.scrollTop, 0);

    polls.push({type: "delta", text: "Working"});
    await start();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    await $("conversation-cancel").onclick();
    frames.forEach(frame => frame());
    const cancelled = lastChild(list.children);
    assert.equal(cancelled.children.item(1).textContent, "Working");
    assert.equal(lastChild(cancelled.children).textContent, "Cancelled");
    assert.equal(list.scrollTop, 0);
});

test("growth follows the reader only while they remain at the bottom", async t => {
    const frames = [];
    const $ = fixtureDOM(t, frames);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const polls = [];
    const invoke = command => {
        if (command === "conversation_history") return [];

        if (command === "send_workspace_turn") return {id: "turn", prompt: "Ask", answer: ""};
        if (command === "poll_agent_turn") return polls.shift();
        if (command === "cancel_agent_turn") return {id: "turn", prompt: "Ask", answer: "x".repeat(13), outcome: "cancelled"};
        assert.fail(command);
    };
    await setupConversation({...setting, invoke})(true);
    const list = $("conversation-history");
    const answerOf = () => list.children.length ? lastChild(list.children).children.item(1).textContent : "";
    Object.defineProperty(list, "scrollHeight", {
        get() {
            const answer = answerOf();
            if (!list.children.length) return 0;
            return answer ? 200 + answer.length * 10 : 200;
        },
    });
    list.clientHeight = 100;
    frames.splice(0).forEach(frame => frame());
    $("conversation-prompt").value = "Ask";
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    frames.splice(0).forEach(frame => frame());
    assert.equal(list.scrollHeight, 200);
    assert.equal(list.scrollTop, 100);

    const wrapped = "x".repeat(13);
    polls.push({type: "delta", text: wrapped});
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.splice(0).forEach(frame => frame());
    assert.equal(list.scrollHeight, 330);
    assert.equal(list.scrollTop, 230);

    polls.push({type: "delta", text: "xxxx"}, {type: "delta", text: "xxxxxx"});
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.splice(0).forEach(frame => frame());
    assert.equal(answerOf().length, 23);
    assert.equal(list.scrollTop, list.scrollHeight - list.clientHeight);

    polls.push({type: "delta", text: "z"});
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    list.scrollTop = 15;
    frames.splice(0).forEach(frame => frame());
    assert.equal(list.scrollTop, 15);

    list.scrollTop = list.scrollHeight - list.clientHeight;
    polls.push({type: "done", message: {
        id: "turn", prompt: "Ask", answer: "y".repeat(20), outcome: "complete",
        sources: [{path: "root-0/notes.md", line: 1, end_line: 1}],
    }, staged: null});
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.splice(0).forEach(frame => frame());
    const done = lastChild(list.children);
    assert.equal(done.children.item(1).textContent, "y".repeat(20));
    assert.equal(list.scrollTop, list.scrollHeight - list.clientHeight);
    assert.equal([...done.children].some(child => child.textContent === "Waiting" || child.textContent === "Streaming"), false);
    assert.equal([...done.children].some(child => child.textContent.endsWith("root-0/notes.md:1")), true);

    $("conversation-prompt").value = "Ask";
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    frames.splice(0).forEach(frame => frame());
    list.scrollTop = list.scrollHeight - list.clientHeight;
    polls.push({type: "delta", text: wrapped});
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    frames.splice(0).forEach(frame => frame());
    await $("conversation-cancel").onclick();
    frames.splice(0).forEach(frame => frame());
    const cancelled = lastChild(list.children);
    assert.equal(lastChild(cancelled.children).textContent, "Cancelled");
    assert.equal(list.scrollTop, list.scrollHeight - list.clientHeight);
});

test("Enter sends one workspace turn without a context dialog", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const invoke = t.mock.fn(async (command, args) => {
        if (command === "conversation_history") return [];
        if (command === "send_workspace_turn") {
            assert.equal(args.request.prompt, "Please revise.");
            return {id: "turn", prompt: "Please revise.", answer: "", outcome: "interrupted"};
        }
        assert.equal(command, "cancel_agent_turn");
        assert.deepEqual(args, {scope: 1, chatId: 1, id: "turn"});
    });
    await setupConversation({...setting, invoke})(true);
    $("conversation-provider").value = "offline";
    await $("conversation-provider").onchange();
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
    assert.equal($("context-dialog").open, false);
    prompt.onkeydown({key: "Enter", preventDefault});
    assert.equal(form.requestSubmit.mock.callCount(), 1);
    assert.deepEqual(invoke.mock.calls.map(call => call.arguments[0]),
        ["conversation_history", "send_workspace_turn"]);
    await $("conversation-cancel").onclick();
    assert.equal($("conversation-status").textContent, "Turn cancelled.");
});

test("a proposal arriving after cancellation cannot enter inline review", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const message = {id: "turn", prompt: "Please revise.", answer: "", references: 0, outcome: "interrupted"};
    const late = Promise.withResolvers();
    const invoke = t.mock.fn(async command => {
        switch (command) {
            case "conversation_history": return [];
            case "send_workspace_turn": return {...message};
            case "poll_agent_turn": return late.promise;
            case "cancel_agent_turn": return {...message, outcome: "cancelled"};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    $("conversation-prompt").value = message.prompt;
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    t.mock.timers.tick(1000);
    assert.equal(invoke.mock.calls.at(-1).arguments[0], "poll_agent_turn");
    await $("conversation-cancel").onclick();
    late.resolve({type: "done", message: {...message, outcome: "complete"}, staged: {path: "root-0/brief.md"}});
    await late.promise;
    await Promise.resolve();
    assert.equal($("conversation-review").hidden, true);
    assert.equal($("conversation-status").textContent, "Turn cancelled.");
});

test("an unset provider blocks sending and an explicit Codex selection sends the chosen settings", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "chatgpt_connected": return true;
            case "native_fixture_status": return null;
            case "provider_models": return {capabilities: {driver:"codex",model_selection:true,effort:true,fast:true,workspace:{native_reads:true}}, account_specific: true, models: [
                {model: "sample", name: "Sample model", efforts: ["high"], default_effort: "high", fast: true},
            ]};
            case "send_workspace_turn":
                assert.equal(args.scope, 1);
                assert.equal(args.chatId, 1);
                assert.equal(args.request.provider, "codex");
                assert.deepEqual(args.request.settings, {model: "sample", effort: "high", fast: true});
                return {id: "codex-turn", provider: "codex", prompt: "Revise.", answer: "",
                    references: 0, outcome: "interrupted", workspace_route: "native"};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    assert.equal($("conversation-model-current").textContent, "Select provider");
    assert.equal($("conversation-provider").value, "");
    assert.equal($("conversation-send").disabled, true);
    $("conversation-prompt").value = "Unsent";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.equal(invoke.mock.calls.some(call => call.arguments[0] === "send_workspace_turn"), false);
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();
    assert.equal($("conversation-model-current").textContent, "Codex · Sample model");
    assert.equal($("workspace-tool-route").hidden, false);
    assert.match($("workspace-tool-route").textContent, /available.*private copy.*review/);
    assert.equal($("conversation-fast-label").hidden, false);
    $("conversation-effort").value = "high";
    $("conversation-fast").checked = true;
    $("conversation-prompt").value = "Revise.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.equal($("conversation-destination").hidden, true);
    assert.equal($("context-dialog").open, false);
    assert.equal($("conversation-provider").disabled, true);
    assert.ok(!invoke.mock.calls.some(call => call.arguments[0] === "prepare_agent_turn"));
    assert.equal(invoke.mock.calls.at(-1).arguments[0], "send_workspace_turn");
    assert.match($("workspace-tool-route").textContent, /^Native workspace · Tools use a private copy/);
});

test("Cursor retry sends the previous user draft without a context approval", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    let sent = 0;
    let active = {path: "root-0/a.md", base: "a1"};
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "cursor_connected": return true;
            case "native_fixture_status": return null;
            case "provider_models": return {capabilities: {driver:"cursor",model_selection:true,workspace:{native_reads:false}}, account_specific: true, models: [
                {model: "grok-4.7", name: "Grok 4.7", efforts: [], default_effort: null, fast: false},
            ]};
            case "send_workspace_turn":
                assert.equal(args.request.provider, "cursor");
                assert.equal(args.request.prompt, "Explain.");
                assert.deepEqual(args.request.settings, {model: "grok-4.7", effort: null, fast: false});
                assert.deepEqual(args.request.inline, [{kind: "active_document", ...active}]);
                sent += 1;
                return {id: `cursor-turn-${sent}`, provider: "cursor", prompt: "Explain.", answer: "",
                    references: 0, outcome: "interrupted"};
            case "poll_agent_turn":
                return {type: "failed", error: "Cursor could not resume."};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke, getActiveDocument: () => active})(true);
    $("conversation-provider").value = "cursor";
    await $("conversation-provider").onchange();
    assert.equal($("conversation-model-current").textContent, "Cursor · Grok 4.7");
    assert.equal($("workspace-tool-route").hidden, false);
    assert.match($("workspace-tool-route").textContent, /Offish tools/);
    assert.equal($("conversation-connect").textContent, "Reconnect Cursor");
    assert.equal($("conversation-effort-label").hidden, true);
    assert.equal($("conversation-fast-label").hidden, true);
    $("conversation-prompt").value = "Explain.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.equal($("conversation-destination").hidden, true);
    assert.equal($("context-dialog").open, false);
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(sent, 1);
    assert.equal($("conversation-cursor-retry").hidden, false);
    assert.match($("conversation-status").textContent, /Nothing was sent again/);
    assert.match($("conversation-status").textContent, /new provider session/);
    await $("conversation-cursor-retry").onclick();
    assert.equal(sent, 2);
    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    active = {path: "root-0/b.md", base: "b2"};
    await $("conversation-cursor-retry").onclick();
    assert.equal(sent, 2);
    assert.equal($("conversation-prompt").value, "Explain.");
    assert.match($("conversation-status").textContent, /active document changed/);
    assert.equal($("context-dialog").open, false);
});

test("native fixture mode skips account access and ignores stale workspace readiness", async t => {
    const $ = fixtureDOM(t);
    const delayed = Promise.withResolvers();
    let fixtureStatus = true;
    const invoke = t.mock.fn(async command => {
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return fixtureStatus;
            default: assert.fail(command);
        }
    });
    const reset = setupConversation({...setting, invoke});
    const provider = $("conversation-provider");
    const send = $("conversation-send");
    const mode = $("conversation-mode");
    await reset(true, 1);
    provider.value = "codex";
    await provider.onchange();
    assert.equal(send.disabled, false);
    assert.equal($("conversation-account").hidden, true);
    mode.value = "edit";
    mode.onchange();
    assert.equal(send.disabled, true);
    mode.value = "ask";
    mode.onchange();
    assert.equal(send.disabled, false);
    await $("conversation-connect").onclick();

    fixtureStatus = delayed.promise;
    const stale = provider.onchange();
    await reset(true, 2);
    provider.value = "codex";
    fixtureStatus = false;
    await provider.onchange();
    delayed.resolve(true);
    await stale;
    assert.equal(send.disabled, true);
    assert.match($("conversation-status").textContent, /unavailable in native session fixture mode/);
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
            case "send_workspace_turn":
                assert.deepEqual(args.request.selection, captured);
                assert.equal(args.request.mode, "edit");
                return {...entry};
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
    $("conversation-provider").value = "offline";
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
    assert.equal($("context-dialog").open, false);
    assert.deepEqual(onEditApproved.mock.calls.map(call => call.arguments), [[captured.path]]);
    t.mock.timers.tick(400);
    assert.deepEqual(await entered.promise, {...staged, chatId: 1});
    await Promise.resolve();
    assert.equal($("conversation-review").hidden, true);
    assert.equal($("conversation-target").hidden, true);
});

test("Offline Ask and file creation ignore the open document, draft, and highlight", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const flush = async () => {
        for (let step = 0; step < 8; step += 1) await Promise.resolve();
    };
    const cancel = async () => {
        await $("conversation-cancel").onclick();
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
            case "send_workspace_turn":
                return {id: args.request.prompt, prompt: args.request.prompt, answer: "", outcome: "interrupted"};
            default: assert.fail(command);
        }
    });
    await setupConversation({
        ...setting, invoke,
        getEditTarget(path) { return targetState(path); },
    })(true);

    $("conversation-provider").value = "offline";
    $("conversation-prompt").value = "What is the schedule?";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const ask = invoke.mock.calls.find(call => call.arguments[0] === "send_workspace_turn").arguments[1];
    assert.equal(ask.request.mode, "ask");
    assert.equal(ask.request.selection, null);
    assert.deepEqual(ask.request.mentions, []);
    assert.equal(ask.request.folder, null);
    await cancel();

    $("conversation-prompt").value = "What does the brief say?";
    $("conversation-prompt").attachFile({path: "root-0/brief.md", name: "brief.md", directory: false});
    assert.equal($("conversation-target").hidden, true);
    await $("conversation-form").onsubmit({preventDefault() {}});
    const referenced = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(referenced.selection, null);
    assert.deepEqual(referenced.inline, [{
        kind: "file", at: referenced.prompt.length, path: "root-0/brief.md", directory: false,
    }]);
    await cancel();

    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    $("conversation-prompt").value = "Create a note.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const created = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(created.selection, null);
    assert.equal(created.folder, "root-0");
    assert.equal($("context-dialog").open, false);
    await cancel();

    targetState = () => undefined;
    $("conversation-target-open").onclick();
    await flush();
    $("mention-entries").querySelector("button").onclick();
    await flush();
    [...$("mention-entries").children].find(item =>
        item.children.item(0).textContent === "Set closed.md as edit target").children.item(0).onclick();
    $("conversation-prompt").value = "Revise the closed file.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.match($("conversation-status").textContent, /Save the edit target/);
    assert.equal(invoke.mock.calls.filter(call => call.arguments[0] === "send_workspace_turn").length, 3);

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
    assert.deepEqual(editing.inline, []);
    await cancel();
    assert.equal($("conversation-target").hidden, true);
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
    assert.deepEqual([...lastChild(row.children).children].map(n => n.textContent),
        ["Consulted (2)", "Pilot/notes.md:2–4", "Pilot/date.md:1"]);
});

test("Edit without a target submits workspace discovery and a default folder", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const invoke = t.mock.fn(async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "send_workspace_turn":
                return {id: "turn", prompt: args.request.prompt, answer: "", outcome: "interrupted"};
            default: assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    $("conversation-provider").value = "offline";
    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    $("conversation-prompt").value = "Revise the dated note.";
    await $("conversation-form").onsubmit({preventDefault() {}});
    const request = invoke.mock.calls.at(-1).arguments[1].request;
    assert.equal(request.mode, "edit");
    assert.equal(request.selection, null);
    assert.equal(request.folder, "root-0");
    assert.equal(request.research, undefined);
    assert.equal($("context-dialog").open, false);
});

test("workspace session reset keeps the chat transcript and draft", async t => {
    const $ = fixtureDOM(t);
    const rollback = Promise.withResolvers();
    const invoke = t.mock.fn((command, args) => {
        switch (command) {
            case "conversation_history":
                return [{id: "old", prompt: "Earlier prompt", answer: "Earlier answer", outcome: "complete"}];
            case "rollback_provider_sessions":
                assert.deepEqual(args, {scope: 1});
                return rollback.promise;
            default:
                assert.fail(command);
        }
    });
    await setupConversation({...setting, invoke})(true);
    const button = $("provider-sessions-reset-open");
    const dialog = $("provider-sessions-reset");
    const prompt = $("conversation-prompt");
    prompt.value = "Keep this draft";

    assert.equal(button.disabled, false);
    button.onclick();
    assert.equal(dialog.open, true);
    await dialog.close();
    assert.equal(invoke.mock.calls.length, 1);
    button.onclick();
    dialog.returnValue = "reset";
    const resetting = dialog.close();
    assert.equal(button.disabled, true);
    assert.equal($("conversation-send").disabled, true);
    rollback.resolve();
    await resetting;

    assert.equal(button.disabled, false);
    assert.equal(prompt.value, "Keep this draft");
    assert.equal($("conversation-history").children[0].children[1].textContent, "Earlier answer");
    assert.equal($("conversation-status").textContent, "Provider sessions reset.");
    assert.equal(document.activeElement, $("chat-library-open"));
});

test("switching chats isolates drafts and saves a completed background edit without revealing it", async t => {
    const $ = fixtureDOM(t);
    const deferred = Promise.withResolvers();
    t.mock.timers.enable({apis: ["setTimeout"]});
    let active = 1;
    let entries = [{id: 1, title: "Alder", open: true}, {id: 2, title: "Birch", open: true}];
    const request = [];
    const stagedReviews = [];
    const scope = 9;
    const reset = setupChatConversation({...setting, reviewProposal(value, options) {
        stagedReviews.push({value, options});
    }, invoke(command, args) {
        switch (command) {
            case "list_chats": return {...structuredClone({active, chats: entries}), scope};
            case "chat_settings": return {provider: "", model: "", effort: "", fast: false, mode: "ask"};
            case "save_chat_settings": return null;
            case "conversation_history": return args.chatId === 1 ? [] : [{
                id: "birch", prompt: "Birch fact", answer: "Birch answer", outcome: "complete",
            }];
            case "change_chat":
                assert.equal(args.scope, scope);
                if (args.action === "delete") entries = entries.filter(entry => entry.id !== args.chatId);
                if (args.action === "new") entries.push({id: 3, title: "Chat 3", open: true});
                if (args.action === "close") entries.find(entry => entry.id === args.chatId).open = false;
                if (args.action === "open") entries.find(entry => entry.id === args.chatId).open = true;
                active = args.action === "open" ? args.chatId : entries.find(entry => entry.open)?.id ?? null;
                return structuredClone({active, chats: entries});
            case "send_workspace_turn":
                request.push(args);
                return {id: args.chatId === 1 ? "alder-turn" : "birch-turn", prompt: args.request.prompt,
                    answer: "", outcome: "interrupted"};
            case "poll_agent_turn":
                assert.deepEqual(args, {scope, chatId: 1, id: "alder-turn"});
                return deferred.promise;
            case "cancel_agent_turn": return null;
            default: assert.fail(command);
        }
    }});
    await reset(true, "workspace-one");
    const prompt = $("conversation-prompt");
    const transcript = $("conversation-history");
    const tab = index => $("conversation-tabs").children.item(index).children.item(0);

    prompt.value = "Alder fact";
    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    t.mock.timers.tick(400);
    await tab(1).onclick();
    assert.equal($("conversation-provider").value, "");
    assert.equal($("conversation-send").disabled, true);
    prompt.value = "Birch draft";
    prompt.attachFile({kind: "file", path: "root-0/brief.md", name: "brief.md"});
    await $("conversation-tabs").children.item(1).children.item(1).onclick();
    assert.equal(active, 1);

    // Reopen the closed chat and restore both its prose and its attachment.
    await $("chat-library-list").children.item(1).children.item(0).onclick();
    assert.equal(prompt.value, "Birch draft");

    const staged = {kind: "edit", path: "root-0/brief.md", proposal: {operation_id: "alder-turn"}};
    deferred.resolve({type: "done", title: "Alder planning", message: {id: "alder-turn", prompt: "Alder fact",
        answer: "Alder completed in the background", outcome: "complete"}, staged});
    await deferred.promise;
    await Promise.resolve();
    assert.equal(transcript.children.length, 1);
    assert.equal(tab(0).textContent, "Alder planning");
    assert.equal(tab(1).textContent, "Birch");
    assert.equal(transcript.children.item(0).children.item(1).textContent, "Birch answer");
    assert.deepEqual(stagedReviews, [{value: {...staged, chatId: 1}, options: {reveal: false}}]);

    $("conversation-provider").value = "offline";
    await $("conversation-form").onsubmit({preventDefault() {}});
    assert.equal(request.at(-1).chatId, 2);
    assert.equal(request.at(-1).request.inline[0].path, "root-0/brief.md");
    assert.equal($("context-dialog").open, false);
    await $("conversation-cancel").onclick();

    await tab(0).onclick();
    assert.equal(transcript.children.item(0).children.item(1).textContent, "Alder completed in the background");
    $("chat-library-list").children.item(1).children.item(1).onclick();
    $("conversation-delete").returnValue = "delete";
    await $("conversation-delete").close();
    assert.deepEqual(entries.map(entry => entry.id), [1]);
    assert.equal($("chat-library-list").children.length, 1);
    await $("conversation-tabs").children.item(0).children.item(1).onclick();
    assert.equal($("chat-bar").hidden, true);
    assert.equal($("conversation-form").hidden, true);
    assert.equal($("chat-empty").hidden, false);
    assert.equal(document.activeElement, $("chat-empty-new"));
    const historyButton = $("chat-library-open");
    assert.equal(historyButton.parentNode, $("chat-empty"));
    assert.equal(historyButton.hidden, false);
    $("chat-library-list").children.item(0).children.item(1).onclick();
    $("conversation-delete").returnValue = "delete";
    await $("conversation-delete").close();
    assert.equal(historyButton.hidden, true);
    await $("chat-empty-new").onclick();
    assert.equal($("chat-bar").hidden, false);
    assert.equal($("conversation-form").hidden, false);
    assert.equal($("chat-empty").hidden, true);
    assert.equal(historyButton.parentNode, $("chat-bar"));
    assert.equal(historyButton.hidden, false);
    assert.equal($("chat-empty").children.length, 0);
});

test("PDF correction checks image capability and sends single-page turn through active Codex chat", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const reviewed = [];
    const sent = [];
    let polled = false;
    const reset = setupChatConversation({
        reviewProposal(value) { reviewed.push(value); },
        onEditApproved() {},
        invoke(command, args) {
            switch (command) {
                case "list_chats": return {scope: 4, active: 1, chats: [{id: 1, title: "Chat 1", open: true}]};
                case "chat_settings": return {provider: "codex", model: "", effort: "", fast: false, mode: "ask"};
                case "save_chat_settings": return null;
                case "conversation_history": return [];
                case "native_fixture_status": return null;
                case "chatgpt_connected": return true;
                case "provider_models": return {
                    capabilities: {driver:"codex",model_selection:true,effort:true,image_input:true},
                    account_specific: true,
                    models: [
                        {model: "text-only", name: "Text Only", efforts: [], default_effort: null, fast: false, image_input: false},
                        {model: "vision-1", name: "Vision 1", efforts: ["medium"], default_effort: "medium", fast: false, image_input: true},
                    ],
                };
                case "send_workspace_turn":
                    sent.push(args);
                    return {id: "pdf-turn-1", prompt: args.request.prompt, answer: "", outcome: "interrupted"};
                case "poll_agent_turn":
                    polled = true;
                    return {
                        type: "done",
                        message: {id: "pdf-turn-1", prompt: "Fix page 2", answer: "Corrected page 2.", outcome: "complete"},
                        staged: {
                            kind: "edit",
                            path: "root-0/report/report.md",
                            proposal: {
                                operation_id: "pdf-turn-1",
                                path: "report/report.md",
                                base_revision: "rev-1",
                                profile: 1,
                                hunks: [{id: "pdf-page-2", edit: {from: 20, to: 30, expected: "Old", replacement: "New"}}],
                                source_reference: {
                                    source_path: "root-0/report/source/source.pdf",
                                    source_label: "report/source/source.pdf",
                                    source_sha256: "a".repeat(64),
                                    page: 2,
                                    body_from: 20,
                                    body_to: 30,
                                },
                            },
                        },
                    };
                default: assert.fail(command);
            }
        },
    });
    await reset(true, "ws-pdf");
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();

    assert.equal(reset.getPdfCorrectionState().imageSupported, false);

    $("conversation-model").value = "vision-1";
    $("conversation-model").onchange();
    const state = reset.getPdfCorrectionState();
    assert.equal(state.provider, "codex");
    assert.equal(state.connected, true);
    assert.equal(state.imageSupported, true);
    assert.equal(state.modelName, "Vision 1");

    const request = {
        path: "root-0/report/report.md",
        base: "rev-1",
        page: 2,
        prompt: "Fix page 2",
    };
    await assert.rejects(reset.requestPdfCorrection(request), /Render the selected PDF page/);
    assert.equal(sent.length, 0);
    const sourcePath = "root-0/report/source/source.pdf";
    const sourceSha256 = "a".repeat(64);
    await reset.requestPdfCorrection({...request, sourcePath, sourceSha256});
    assert.equal(sent.length, 1);
    assert.deepEqual(sent[0].request.pdf_correction, {
        path: "root-0/report/report.md",
        base: "rev-1",
        page: 2,
        source_path: sourcePath,
        source_sha256: sourceSha256,
    });
    assert.equal(sent[0].request.selection, null);
    assert.equal(sent[0].request.mode, "edit");
    assert.equal(sent[0].request.provider, "codex");

    t.mock.timers.tick(400);
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
    assert.equal(polled, true);
    assert.equal(reviewed.length, 1);
    assert.equal(reviewed[0].chatId, 1);
    assert.equal(reviewed[0].proposal.source_reference.page, 2);
});

test("workspace Ask follows saved tabs, blocks dirty context and respects overrides and removal", async t => {
    const $ = fixtureDOM(t);
    const sent = [];
    let active = null;
    const reset = setupConversation({...setting, getActiveDocument: () => active, async invoke(command, args) {
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": return true;
            case "provider_models": return {models: []};
            case "send_workspace_turn":
                sent.push(args.request);
                throw new Error("Synthetic refusal keeps the draft");
            default: assert.fail(command);
        }
    }});
    await reset(true);
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();
    const prompt = $("conversation-prompt");
    const chip = $("conversation-target");
    const label = $("conversation-target-name");
    const submit = () => $("conversation-form").onsubmit({preventDefault() {}});
    prompt.value = "Explain.";
    assert.equal(chip.hidden, true);
    await submit();
    assert.deepEqual(sent.pop().inline, []);
    active = {path: "root-0/a.md", base: "a1"};
    reset.refreshDocument();
    assert.equal(chip.hidden, false);
    assert.match(label.textContent, /a\.md/);
    active = {path: "root-0/b.md", base: null};
    reset.refreshDocument();
    assert.match(label.textContent, /b\.md.*Save/);
    await submit();
    assert.equal(sent.length, 0);
    assert.equal(prompt.value, "Explain.");
    assert.match($("conversation-status").textContent, /remove/);
    prompt.attachFile({path: active.path, directory: false});
    await submit();
    assert.equal(sent.length, 0);
    assert.match($("conversation-status").textContent, /file mention/);
    prompt.value = "";
    prompt.value = "Explain.";
    for (const directory of [true, false]) {
        prompt.attachFile({path: directory ? "root-0/folder" : "root-0/a.md", directory});
        assert.equal(chip.hidden, true);
        await submit();
        assert.deepEqual(sent.pop().inline.map(item => item.kind), ["file"]);
        prompt.value = "";
        prompt.value = "Explain.";
        assert.equal(chip.hidden, false);
    }
    active = {...active, base: "b2"};
    reset.refreshDocument();
    await submit();
    assert.deepEqual(sent.pop().inline, [{kind: "active_document", ...active}]);
    prompt.attachFile({path: active.path, directory: false});
    await submit();
    assert.deepEqual(sent.pop().inline.map(item => item.kind), ["file"]);
    prompt.value = "";
    prompt.value = "Explain.";
    prompt.attachSelection({...active, editorFrom: 0, editorTo: 4, excerpt: "Text"});
    assert.equal(chip.hidden, true);
    await submit();
    assert.deepEqual(sent.pop().inline.map(item => item.kind), ["selection"]);
    prompt.value = "";
    prompt.value = "Explain.";
    active = {...active, base: null};
    reset.refreshDocument();
    $("conversation-target-clear").onclick();
    assert.equal(chip.hidden, true);
    await submit();
    assert.deepEqual(sent.pop().inline, []);
    active = {path: "root-0/a.md", base: "a1"};
    reset.refreshDocument();
    assert.equal(chip.hidden, false);
    $("conversation-mode").value = "edit";
    $("conversation-mode").onchange();
    assert.equal(chip.hidden, true);
    await submit();
    assert.deepEqual(sent.pop().inline, []);
    $("conversation-mode").value = "ask";
    $("conversation-mode").onchange();
    active = {path: "root-0/b.md", base: "b3"};
    reset.refreshDocument();
    assert.equal(chip.hidden, true);
    await reset(true);
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();
    assert.equal(chip.hidden, false);
});

test("Ask separates local preparation from research and model limits without resending", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    let sends = 0;
    let failure = "";
    await setupConversation({...setting, async invoke(command, args) {
        switch (command) {
            case "conversation_history": return [];
            case "chatgpt_connected": return true;
            case "native_fixture_status": return null;
            case "provider_models": return {models: []};
            case "send_workspace_turn":
                sends++;
                if (!failure) throw "The active document changed on disk. Reopen it or remove it from Ask.";
                return {id: String(sends), provider: "codex", prompt: args.request.prompt, answer: "", outcome: "interrupted"};
            case "poll_agent_turn": return {type: "failed", error: failure};
            default: assert.fail(command);
        }
    }})(true);
    $("conversation-provider").value = "codex";
    await $("conversation-provider").onchange();
    const submit = () => $("conversation-form").onsubmit({preventDefault() {}});
    const prompt = $("conversation-prompt");
    prompt.value = "What notice is required?";
    await submit();
    assert.match($("conversation-status").textContent, /Offish could not prepare.*changed on disk/);
    assert.equal(prompt.value, "What notice is required?");
    for (failure of [
        "The research budget is exhausted. Coverage may be incomplete. Ask about one section or attach a passage.",
        "Codex reached its context limit. Start a new chat or attach a shorter passage.",
    ]) {
        prompt.value = "What notice is required?";
        await submit();
        t.mock.timers.tick(400);
        await Promise.resolve();
        await Promise.resolve();
        assert.equal($("conversation-status").textContent, failure);
        assert.equal($("conversation-send").disabled, false);
    }
    assert.equal(sends, 3);
});

test("model capabilities fail closed for absent, unknown or mismatched declarations", () => {
    const models = [{model:"same",name:"Shared",efforts:["high"],fast:true,image_input:true}];
    for (const capabilities of [undefined, {}, {driver:"cursor",model_selection:true}, {driver:"codex",model_selection:"yes"}]) {
        assert.deepEqual(declaredModels({models, capabilities},"codex"), []);
    }
    const [entry] = declaredModels({models, capabilities:{driver:"cursor",model_selection:true,unknown:true}}, "cursor");
    assert.deepEqual(entry.efforts, []);
    assert.equal(entry.fast,false);
    assert.equal(entry.image_input,false);
});

test("model changes clear disallowed settings and failed discovery keeps default messaging", async t => {
    const $ = fixtureDOM(t);
    const sent = [];
    let catalogError;
    const invoke = async (command,args) => {
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": return true;
            case "provider_models":
                if (catalogError) throw catalogError;
                return {capabilities:{driver:"codex",model_selection:true,effort:true,fast:true},account_specific:true,
                    models:[{model:"rich",efforts:["high"],fast:true},{model:"basic",efforts:[],fast:false}]};
            case "send_workspace_turn":
                sent.push(args.request.settings);
                throw new Error("synthetic stop");
            default: assert.fail(command);
        }
    };
    await setupConversation({...setting,invoke})(true);
    const provider = $("conversation-provider");
    provider.value="codex";
    await provider.onchange();
    const effort=$("conversation-effort"), fast=$("conversation-fast"), model=$("conversation-model");
    effort.value="high";
    fast.checked=true;
    model.value="basic";
    model.onchange();
    assert.equal(effort.value,"");
    assert.ok(!fast.checked && fast.disabled && effort.disabled);
    effort.value="high";
    fast.checked=true;
    $("conversation-prompt").value="Explain.";
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.deepEqual(sent[0],{model:"basic",effort:null,fast:false});
    catalogError = new Error("offline catalog");
    await provider.onchange();
    assert.match($("conversation-status").textContent,/provider default/);
    assert.ok(model.disabled && !$("conversation-send").disabled);
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.deepEqual(sent[1],{model:null,effort:null,fast:false});
    catalogError = {runtime_unavailable:"Could not resolve private CODEX_HOME."};
    await provider.onchange();
    assert.match($("conversation-status").textContent, /Codex cannot start.*CODEX_HOME/);
    assert.ok($("conversation-send").disabled);
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.equal(sent.length, 2);
    catalogError = undefined;
    await provider.onchange();
    assert.ok(!$("conversation-send").disabled);
});

test("a late catalog cannot restore another driver's settings", async t => {
    const $ = fixtureDOM(t);
    const started = Promise.withResolvers();
    const delayed = Promise.withResolvers();
    const catalog = driver => ({
        capabilities: {driver, model_selection:true, fast:driver === "codex"},
        account_specific:true, models:[{model:"same",name:driver,efforts:[],fast:true}],
    });
    const invoke = async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": case "cursor_connected": return true;
            case "provider_models":
                if (args.driver === "cursor") return catalog(args.driver);
                started.resolve(); return delayed.promise;
            default: assert.fail(command);
        }
    };
    await setupConversation({...setting, invoke})(true);
    const provider = $("conversation-provider");
    provider.value = "codex";
    const pending = provider.onchange();
    await started.promise;
    provider.value = "cursor";
    await provider.onchange();
    delayed.resolve(catalog("codex"));
    await pending;
    assert.equal($("conversation-model-current").textContent, "Cursor · cursor");
    assert.equal($("conversation-fast").disabled, true);
});

test("legacy Cursor overrides are cleared with an explanation", async t => {
    const $ = fixtureDOM(t);
    const invoke = async command => {
        switch (command) {
            case "list_chats": return {scope:1,active:1,chats:[{id:1,open:true,title:"Chat"}]};
            case "conversation_history": return [];
            case "chat_settings": return {provider:"cursor",model:"same",effort:"high",fast:true,mode:"ask"};
            case "save_chat_settings": case "native_fixture_status": return null;
            case "cursor_connected": return true;
            case "provider_models": return {account_specific:true,capabilities:{driver:"cursor",model_selection:true},
                models:[{model:"same",name:"Shared"}]};
            default: assert.fail(command);
        }
    };
    await setupChatConversation({...setting, invoke})(true);
    assert.match($("conversation-status").textContent, /Unsupported effort or fast settings were cleared/);
    assert.equal($("conversation-fast").checked, false);
    assert.equal($("conversation-effort").value, "");
});

test("review comments stay local, removable and separate from the active document", async t => {
    const $ = fixtureDOM(t);
    const sent=[];
    const invoke=async (command,args)=>{
        switch(command){
            case "conversation_history":return [];
            case "native_fixture_status":return null;
            case "chatgpt_connected":return true;
            case "provider_models":return {models:[]};
            case "saved_document_review":return {path:"old.md",revision:"r",summary:{
                review_id:"report",completed:1,total:1,processed_bytes:3,total_bytes:3,
                omissions:[],unresolved:[],findings:[{id:"f",finding:{note:"risk",quote:"abc"},batches:[0],evidence:[{start:0,end:3,revision:"r"}]}]}};
            case "send_workspace_turn":sent.push(args.request);throw new Error("stale");
            default:assert.fail(command);
        }
    };
    await setupConversation({...setting,invoke,getActiveDocument:()=>({path:"other.md",base:"b"})})(true);
    $("conversation-provider").value="codex";
    $("conversation-prompt").value="Existing draft";
    await $("saved-review").click();
    [...$("review-report").querySelector("article").children].find(b=>b.textContent==="Discuss").click();
    await new Promise(resolve => setImmediate(resolve));
    assert.equal(sent.length,0);
    assert.equal($("conversation-send").disabled,false);
    const history = $("conversation-history");
    assert.equal(history.hidden, false);
    assert.deepEqual([...history.children], [$("saved-review-entry")]);
    const input=$("review-comments").querySelector("textarea");
    input.value="Why?"; input.oninput();
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.deepEqual(sent[0].review,[{review_id:"report",finding_id:"f",comment:"Why?",base:"r"}]);
    assert.deepEqual(sent[0].inline,[]);
    assert.equal($("conversation-prompt").value,"Existing draft");
    const remove = $("review-comments").querySelector("button");
    assert.equal(remove.textContent,"×");
    assert.equal(remove.type,"button");
    remove.click();
    assert.ok($("review-comments").hidden);
    await $("saved-review").click();
    const row=$("review-report").querySelector("article");
    [...row.children].find(button=>button.textContent==="Amend").click();
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.equal(sent[1].mode,"edit");
    assert.equal(sent[1].selection,null);
    assert.equal(sent[1].folder,null);
    assert.equal(sent[1].review[0].base,"r");
    assert.equal(sent[1].prompt,"Existing draft");
    $("conversation-prompt").value="  ";
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.match(sent[2].prompt,/Revise each selected clause/);
    assert.equal(sent[2].review[0].finding_id,"f");
});

for (const [source,destination] of [["cursor","codex"],["codex","cursor"],["opencode","codex"],
    ["opencode","cursor"],["codex","opencode"],["cursor","opencode"]]) {
    test(source+" to "+destination+" requires consent, preserves cancelled drafts and skips automatic attachments",async t=>{
        const $=fixtureDOM(t);
        const sent=[];
        const declined=[];
        let context='{"objective":"Review <supplier> terms"}';
        const invoke=async(command,args)=>{
            switch(command){
                case "conversation_history":return [{id:"source",provider:source,prompt:"Objective",answer:"Private answer",outcome:"complete"}];
                case "native_fixture_status":return null;
                case "cursor_connected":case "chatgpt_connected":return true;
                case "opencode_connected":return true;
                case "provider_models":if(args.driver !== "opencode") return {models:[]}; return {capabilities:{driver:"opencode",model_selection:true},models:[{model:"opencode/example"}]};
                case "preview_provider_transfer":
                    assert.deepEqual(args.request.inline,[]);
                    return {token:"nonce",destination,context,skipped_sources:1};
                case "decline_provider_transfer":declined.push(args.token);return;
                case "send_workspace_turn":sent.push(args);throw Error("synthetic stop");
                default:assert.fail(command);
            }
        };
        await setupConversation({...setting,invoke,getActiveDocument:()=>({path:"private.md",base:"r"})})(true);
        $("conversation-provider").value=destination;
        await $("conversation-provider").onchange();
        $("conversation-prompt").value="What remains?";
        const choose=async action=>{
            const before=sent.length;
            const pending=$("conversation-form").onsubmit({preventDefault(){}});
            await new Promise(resolve=>setImmediate(resolve));
            assert.equal($("provider-transfer").open,true);
            assert.equal($("transfer-preview").textContent,context??"What remains?");
            assert.equal($("transfer-confirm").hidden,!context);
            assert.match($("transfer-warning").textContent,/unavailable/);
            assert.equal(sent.length,before);
            $("transfer-"+action).click();
            await pending;
            assert.equal($("transfer-preview").textContent,"");
        };
        await choose("cancel");
        assert.deepEqual(declined,["nonce"]);
        assert.equal($("conversation-prompt").value,"What remains?");
        assert.equal(sent.length,0);
        await choose("confirm");
        assert.deepEqual(sent[0].transfer,{token:"nonce",include_context:true});
        assert.deepEqual(sent[0].request.inline,[]);
        assert.equal(sent[0].request.prompt,"What remains?");
        context=null;
        await choose("fresh");
        assert.deepEqual(sent[1].transfer,{token:"nonce",include_context:false});
    });
}

test("OpenCode discovers Zen models and sends the selected model without Codex options", async t => {
    const $ = fixtureDOM(t);
    const sent = [];
    const invoke = async (command, args) => {
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": return false;
            case "opencode_connected": return true;
            case "provider_models": return {
                capabilities: {driver:"opencode",model_selection:true}, account_specific:true,
                models: ["a","b"].map(name => ({model:"opencode/"+name,name})),
            };
            case "send_workspace_turn": sent.push(args.request); throw Error("synthetic stop");
            default: assert.fail(command);
        }
    };
    await setupConversation({...setting,invoke,getActiveDocument:()=>({path:"brief.md",base:"saved"})})(true);
    $("conversation-provider").value = "opencode";
    await $("conversation-provider").onchange();
    assert.equal($("conversation-disconnect").hidden,false);
    const model = $("conversation-model");
    assert.equal($("conversation-send").disabled,true);
    model.value = "opencode/b";
    model.onchange();
    $("conversation-prompt").value = "What notice is required?";
    await $("conversation-form").onsubmit({preventDefault(){}});
    assert.equal(sent[0].provider,"opencode");
    assert.equal($("document-review-open").disabled,false);
    assert.deepEqual(sent[0].inline,[{kind:"active_document",path:"brief.md",base:"saved"}]);
    assert.deepEqual(sent[0].settings,{model:"opencode/b",effort:null,fast:false});
});

test("OpenCode waits for browser approval and keeps public access explicit", async t => {
    const $ = fixtureDOM(t);
    const calls = [];
    let finish;
    const invoke = async (command, args) => {
        calls.push(command);
        switch (command) {
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": case "opencode_connected": return false;
            case "connect_opencode": return {id: 42,code:"ABCD-EFGH"};
            case "poll_opencode_login":
                assert.deepEqual(args,{id:42});
                return new Promise(resolve => {finish=resolve;});
            case "cancel_opencode_login": assert.deepEqual(args,{id:42});finish(false);return;
            case "use_public_opencode": case "disconnect_opencode": return;
            case "provider_models": return {
                capabilities:{driver:"opencode",model_selection:true},account_specific:!calls.includes("use_public_opencode"),
                models:[{model:"opencode/model"}]
            };
            default: assert.fail(command);
        }
    };
    await setupConversation({...setting,invoke})(true);
    $("conversation-provider").value="opencode";
    await $("conversation-provider").onchange();
    assert.equal($("conversation-connect").textContent,"Continue with OpenCode");
    assert.equal($("conversation-send").disabled,true);
    assert.equal(calls.includes("provider_models"),false);
    const cancelled=$("conversation-connect").click();
    await new Promise(resolve=>setImmediate(resolve));
    assert.equal($("opencode-login").open,true);
    assert.equal($("opencode-login-code").textContent,"ABCD-EFGH");
    await $("opencode-login-cancel").click();
    await cancelled;
    assert.equal($("opencode-login-code").textContent,"");
    assert.equal(calls.includes("provider_models"),false);
    const connected=$("conversation-connect").click();
    await new Promise(resolve=>setImmediate(resolve));
    finish(true);
    await connected;
    assert.equal($("opencode-login").open,false);
    assert.equal($("opencode-login-code").textContent,"");
    assert.equal($("opencode-access").textContent,"Console connected");
    assert.equal($("opencode-public").hidden,true);
    assert.equal($("conversation-connect").textContent,"Reconnect OpenCode");
    assert.equal(calls.at(-1),"provider_models");
    await $("conversation-disconnect").click();
    assert.equal($("conversation-send").disabled,true);
    assert.equal($("opencode-public").hidden,false);
    assert.equal(calls.includes("use_public_opencode"),false);
    await $("opencode-public").click();
    assert.deepEqual(calls.slice(-2),["use_public_opencode","provider_models"]);
    assert.equal($("opencode-access").textContent,"Public access");
});

for (const driver of ["codex", "cursor", "opencode"]) {
    test(driver + " unavailable runtime blocks Send, then recovers on refresh", async t => {
        const $ = fixtureDOM(t);
        let blocked = true;
        const invoke = async (command, args) => {
            switch (command) {
                case "conversation_history": return [];
                case "native_fixture_status": return null;
                case "chatgpt_connected": case "cursor_connected": case "opencode_connected": return true;
                case "provider_models":
                    if (args.driver === driver && blocked) throw {runtime_unavailable:"Check installation."};
                    return {capabilities:{driver:args.driver,model_selection:true},models:[{model:"example"}]};
                default: assert.fail(command);
            }
        };
        await setupConversation({...setting, invoke})(true);
        const picker = $("conversation-provider");
        picker.value = driver;
        await picker.onchange();
        assert.match($("conversation-status").textContent, /cannot start.*Check installation/);
        assert.ok($("conversation-send").disabled);
        blocked = false;
        await picker.onchange();
        assert.ok(!$("conversation-send").disabled);
    });
}

test("clearing a saved provider resets model choices and persists the empty selection", async t => {
    const $ = fixtureDOM(t);
    const writes = [];
    const reset = setupChatConversation({...setting, invoke(command, args) {
        switch (command) {
            case "list_chats": return {scope: 3, active: 1, chats: [{id: 1, title: "Test", open: true}]};
            case "chat_settings": return {provider: "codex", mode: "edit", model: "sample"};
            case "conversation_history": return [];
            case "native_fixture_status": return null;
            case "chatgpt_connected": return true;
            case "provider_models": return {capabilities: {driver: "codex", model_selection: true},
                models: [{model: "sample", name: "Sample", efforts: []}]};
            case "save_chat_settings": writes.push(args.settings); return null;
            default: assert.fail(command);
        }
    }});
    await reset(true, "workspace");
    const provider = $("conversation-provider");
    assert.equal(provider.value, "codex");
    provider.value = "";
    await provider.onchange({type: "change"});
    assert.equal($("conversation-send").disabled, true);
    assert.equal($("conversation-model-options").hidden, true);
    assert.deepEqual(writes.at(-1), {provider: "", mode: "edit", model: "", effort: "", fast: false});
});

test("copy sends the original Markdown from each answer, excluding labels and controls", async t => {
    const $ = fixtureDOM(t);
    t.mock.timers.enable({apis: ["setTimeout"]});
    const markdown = "**Notice** [Source 1]\n\n```js\nconst x = 1;\n```\n";
    const source = {path: "root-0/terms.md", line: 42, evidence: {cited:true}};
    const copied = [];
    const opened = [];
    await setupConversation({...setting, revealCitation: (s, button) => opened.push([s, button]),
        invoke: async (command, args) => {
            if (command === "conversation_history") return [
                {id:"1", prompt:"Q", answer:markdown, sources:[source], outcome:"complete"},
                {id:"2", prompt:"Another Q", answer:"*Second*", outcome:"complete"},
            ];
            assert.equal(command, "copy_text");
            copied.push(args.text);
        },
    })(true);
    const [first, second] = $("conversation-history").children;
    const citation = first.children[1].querySelector("button");
    assert.equal(citation.textContent, "terms.md:42");
    citation.click();
    assert.deepEqual(opened, [[source, citation]]);
    assert.equal(first.querySelector("details"), null);
    await first.children[2].click();
    assert.equal(first.children[2].textContent, "Copied");
    await second.children[2].click();
    assert.deepEqual(copied, [markdown, "*Second*"]);
    t.mock.timers.tick(1800);
    assert.equal(first.children[2].textContent, "");
});
