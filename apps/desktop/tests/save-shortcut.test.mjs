import assert from "node:assert/strict";
import test from "node:test";
import { createSaveShortcut } from "../save-shortcut.mjs";

class Element {
    constructor(parent = null) {
        this.parent = parent;
        this.listeners = [];
    }

    addEventListener(type, fn, options = false) {
        const capture = options === true || options?.capture === true;
        this.listeners.push({ type, fn, capture });
    }

    removeEventListener(type, fn, options = false) {
        const capture = options === true || options?.capture === true;
        this.listeners = this.listeners.filter(listener =>
            listener.type !== type || listener.fn !== fn || listener.capture !== capture);
    }

    dispatch(event) {
        const path = [];
        for (let node = this; node; node = node.parent) path.unshift(node);
        event.target = this;
        const invoke = (node, capture) => {
            if (event.stopped) return;
            for (const listener of [...node.listeners]) {
                if (listener.type === event.type && listener.capture === capture) listener.fn(event);
                if (event.stopped) return;
            }
        };
        for (const node of path) invoke(node, true);
        for (const node of [...path].reverse()) invoke(node, false);
    }
}

function key(fields) {
    return {
        type: "keydown",
        key: "s",
        code: "KeyS",
        ctrlKey: false,
        metaKey: false,
        altKey: false,
        shiftKey: false,
        repeat: false,
        defaultPrevented: false,
        stopped: false,
        preventDefault() { this.defaultPrevented = true; },
        stopPropagation() { this.stopped = true; },
        ...fields,
    };
}

function composition(type) {
    return {
        type,
        defaultPrevented: false,
        stopped: false,
        preventDefault() { this.defaultPrevented = true; },
        stopPropagation() { this.stopped = true; },
    };
}

async function flush() {
    await Promise.resolve();
}

function harness() {
    const dom = new Element();
    const content = new Element(dom);
    let composing = false;
    const saves = [];
    const keymap = [];
    content.addEventListener("keydown", (event) => {
        if ((event.ctrlKey || event.metaKey) && !event.shiftKey && event.key === "s") keymap.push("keymap");
    });
    content.addEventListener("compositionstart", () => { composing = true; });
    content.addEventListener("compositionend", () => { composing = false; });
    const view = { dom, get composing() { return composing; } };
    const shortcut = createSaveShortcut(view, all => saves.push(all ? "save all" : "save"));
    return {
        content, saves, keymap, shortcut,
        setComposing(value) { composing = value; },
    };
}

test("Ctrl+S during composition saves once, after compositionend", async () => {
    const { content, saves, keymap, shortcut } = harness();
    content.dispatch(composition("compositionstart"));
    const chord = key({ ctrlKey: true });
    content.dispatch(chord);
    await flush();
    assert.equal(chord.defaultPrevented, true);
    assert.deepEqual(saves, []);
    assert.deepEqual(keymap, []);
    content.dispatch(composition("compositionend"));
    shortcut.update();
    await flush();
    assert.deepEqual(saves, ["save"]);
});

test("two Ctrl+S presses during one composition save once", async () => {
    const { content, saves, shortcut } = harness();
    content.dispatch(composition("compositionstart"));
    content.dispatch(key({ ctrlKey: true }));
    content.dispatch(key({ ctrlKey: true }));
    await flush();
    assert.deepEqual(saves, []);
    content.dispatch(composition("compositionend"));
    shortcut.update();
    await flush();
    assert.deepEqual(saves, ["save"]);
});

test("update saves once when composition clears without compositionend", async () => {
    const { content, saves, shortcut, setComposing } = harness();
    content.dispatch(composition("compositionstart"));
    content.dispatch(key({ ctrlKey: true }));
    await flush();
    assert.deepEqual(saves, []);
    setComposing(false);
    shortcut.update();
    await flush();
    assert.deepEqual(saves, ["save"]);
});

test("a normal Ctrl+S or Cmd+S saves exactly once", async () => {
    const { content, saves, keymap } = harness();
    content.dispatch(key({ ctrlKey: true }));
    content.dispatch(key({ metaKey: true }));
    content.dispatch(key({ ctrlKey: true, shiftKey: true }));
    content.dispatch(key({ key: "a", code: "KeyA", ctrlKey: true }));
    await flush();
    assert.deepEqual(saves, ["save", "save", "save all"]);
    assert.deepEqual(keymap, []);
});
