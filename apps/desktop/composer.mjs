// Inline file, folder and selection attachments for the chat composer.

import { defaultKeymap, history, historyKeymap, insertNewline, invertedEffects } from "@codemirror/commands";
import { Compartment, EditorSelection, EditorState, StateEffect, StateField, Transaction } from "@codemirror/state";
import { Decoration, EditorView, WidgetType, keymap, placeholder } from "@codemirror/view";
import { icon } from "./icons.mjs";

const MARK = "\uFFFC";
const MAX_MENTIONS = 6;
const MAX_SELECTIONS = 8;
const utf8 = new TextEncoder();
const setPills = StateEffect.define();
const setFocus = StateEffect.define();

const pillField = StateField.define({
    create: () => [],
    update(pills, transaction) {
        const replacement = transaction.effects.findLast(effect => effect.is(setPills));
        if (replacement) {
            return replacement.value.slice().sort((left, right) => left.from - right.from);
        }
        if (!transaction.docChanged) return pills;
        return pills.flatMap(pill => {
            const from = transaction.changes.mapPos(pill.from, 1);
            const to = transaction.changes.mapPos(pill.to, -1);
            if (to !== from + 1 || transaction.newDoc.sliceString(from, to) !== MARK) return [];
            return [{...pill, from, to}];
        });
    },
});

const focusField = StateField.define({
    create: () => null,
    update(value, transaction) {
        for (const effect of transaction.effects) if (effect.is(setFocus)) return effect.value;
        if (transaction.docChanged || transaction.selection) return null;
        return value;
    },
});

export function createComposer(hooks = {}, parent = null) {
    const bridge = {};
    let nextId = 1;
    const editable = new Compartment();
    const extensions = [
        history(),
        EditorView.lineWrapping,
        pillField,
        focusField,
        invertedEffects.of(transaction => {
            if (transaction.annotation(Transaction.addToHistory) === false) return [];
            const before = transaction.startState.field(pillField);
            const after = transaction.state.field(pillField);
            return samePills(before, after) ? [] : [setPills.of(before)];
        }),
        editable.of(EditorView.editable.of(true)),
        keymap.of([
            {key: "Shift-Enter", run: view => {
                if (view.composing || view.compositionStarted) return true;
                return insertNewline(view);
            }},
            ...["Enter", "F2", "Escape", "Backspace", "Tab", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", " "].map(key => ({
                key: key === " " ? "Space" : key,
                run: view => {
                    if (view.composing || view.compositionStarted) return false;
                    const result = bridge.command(key);
                    if (result === "submit") hooks.onSubmit?.();
                    return result !== "ignore";
                },
            })),
            ...defaultKeymap,
            ...historyKeymap,
        ]),
        placeholder(hooks.placeholder ?? "Ask about the document."),
        EditorView.contentAttributes.of(() => ({
            "aria-label": hooks.label?.() ?? "Message",
            "aria-multiline": "true",
            role: "textbox",
            "aria-autocomplete": "list",
            "aria-controls": "composer-picker",
            "aria-haspopup": "listbox",
            tabindex: "0",
        })),
        EditorView.decorations.compute([pillField, focusField], state => Decoration.set(scanPills(state).map(pill => Decoration.replace({
            widget: new PillWidget({...pill, focused: state.field(focusField) === pill.id}, () => bridge.remove(pill.id), () => bridge.focus(pill.id), () => {
                bridge.focus(pill.id);
                bridge.command("Enter");
            }),
            inclusive: false,
        }).range(pill.from, pill.to)))),
        EditorView.atomicRanges.of(view => Decoration.set(scanPills(view.state).map(pill =>
            Decoration.mark({}).range(pill.from, pill.to)))),
    ];
    let state = EditorState.create({extensions});
    let view = null;
    const api = {
        query: null, editing: null, lastKey: "",
        alloc: () => String(nextId++),
        get state() { return view?.state ?? state; },
        dispatch(transaction) {
            if (view) view.dispatch(transaction);
            else {
                remember(api, transaction);
                state = transaction.state;
                finish(api, hooks);
            }
        },
        text: () => promptText(api.state),
        setText(value) {
            api.query = null;
            api.editing = null;
            const text = String(value ?? "");
            const kept = scanPills(api.state).map((pill, index) => ({
                ...pill, from: text.length + index, to: text.length + index + 1,
            }));
            api.dispatch(api.state.update({
                changes: {from: 0, to: api.state.doc.length, insert: text + MARK.repeat(kept.length)},
                effects: setPills.of(kept),
                selection: EditorSelection.cursor(text.length),
            }));
        },
        clear() {
            api.restoreDraft();
        },
        saveDraft() {
            api.dismissQuery();
            return api.state.update({effects: setFocus.of(null)}).state;
        },
        restoreDraft(draft) {
            api.query = null;
            api.editing = null;
            api.lastKey = "";
            const wasEditable = api.state.facet(EditorView.editable);
            state = draft ?? EditorState.create({extensions});
            if (view) view.setState(state);
            api.setEditable(wasEditable);
            hooks.onDismiss?.();
            hooks.onFocus?.("");
        },
        mentions: () => scanPills(api.state).filter(pill => pill.kind !== "selection").map(pill => ({
            path: pill.path, directory: pill.kind === "folder",
        })),
        selections: () => scanPills(api.state).filter(pill => pill.kind === "selection"),
        requestContent() {
            let prompt = "";
            let at = 0;
            let cursor = 0;
            const inline = scanPills(api.state).map(pill => {
                const text = api.state.sliceDoc(cursor, pill.from);
                prompt += text;
                at += utf8.encode(text).length;
                cursor = pill.to;
                const {path, base, editorFrom: from, editorTo: to} = pill;
                return pill.kind === "selection" ? {kind: "selection", at, path, base, from, to} :
                    {kind: "file", at, path, directory: pill.kind === "folder"};
            });
            return {prompt: prompt + api.state.sliceDoc(cursor), inline};
        },
        mention() {
            return openQuery(api);
        },
        focusedPill() {
            return scanPills(api.state).find(pill => pill.id === api.state.field(focusField)) ?? null;
        },
        tooltip() {
            const pill = api.focusedPill();
            if (!pill) return "";
            return pill.kind === "selection" ? pill.excerpt : (pill.fullPath || pill.label || pill.path);
        },
        type: text => insertText(api, text),
        press: key => bridge.command(key, true),
        insertAttachment: attachment => insertPill(api, attachment),
        remove: id => bridge.remove(id),
        markSelectionStale(id) {
            api.dispatch(api.state.update({effects: setPills.of(scanPills(api.state).map(pill =>
                pill.id === id ? {...pill, stale: true} : pill))}));
        },
        setEditable(value) {
            if (api.state.facet(EditorView.editable) !== value) {
                api.dispatch(api.state.update({effects: editable.reconfigure(EditorView.editable.of(value))}));
            }
        },
        dismissQuery() {
            if (api.editing) bridge.command("Escape");
            api.query = null;
            api.lastKey = "";
            hooks.onDismiss?.();
        },
        isChoosing: () => Boolean(api.editing || api.query),
        focus: () => view?.focus(),
        contentDOM: () => view?.contentDOM,
        caretBounds: () => view?.coordsAtPos(api.state.selection.main.head, -1),
    };
    bridge.command = key => command(api, key, hooks);
    bridge.remove = id => removePill(api, id);
    bridge.focus = id => {
        if (hooks.editable?.() === false) return;
        const pill = scanPills(api.state).find(item => item.id === id);
        if (!pill) return;
        api.dispatch(api.state.update({selection: EditorSelection.cursor(pill.to), effects: setFocus.of(id)}));
        api.focus();
    };
    if (parent?.getBoundingClientRect) {
        view = new EditorView({
            parent, state,
            dispatchTransactions(transactions) {
                for (const transaction of transactions) remember(api, transaction);
                view.update(transactions);
                finish(api, hooks);
            },
        });
        view.dom.addEventListener("focusout", event => {
            if (view.dom.contains(event.relatedTarget)) return;
            queueMicrotask(() => {
                if (!view.hasFocus && view.state.field(focusField)) view.dispatch({effects: setFocus.of(null)});
            });
        });
    }
    return api;
}

function scanPills(state) {
    return state.field(pillField);
}

function samePills(left, right) {
    return left.length === right.length && left.every((pill, index) => pill.id === right[index].id && pill.from === right[index].from && pill.to === right[index].to);
}

export function promptText(state) {
    let text = "";
    let cursor = 0;
    for (const pill of scanPills(state)) {
        text += state.sliceDoc(cursor, pill.from);
        cursor = pill.to;
    }
    return text + state.sliceDoc(cursor);
}

function remember(api, transaction) {
    if (!transaction.docChanged) return;
    for (const range of [api.editing, api.query]) {
        if (!range) continue;
        range.from = transaction.changes.mapPos(range.from, 1);
        range.to = transaction.changes.mapPos(range.to, 1);
    }
    if (api.editing && api.editing.to < api.editing.from) api.editing = null;
    if (api.query && api.query.to < api.query.from) api.query = null;
    if (api.query || api.editing) return;
    transaction.changes.iterChanges((_fromA, _toA, fromB, _toB, inserted) => {
        const text = inserted.toString();
        const at = text.lastIndexOf("@");
        if (at < 0 || api.query || api.editing) return;
        const pos = fromB + at;
        const before = pos === 0 ? "" : transaction.newDoc.sliceString(pos - 1, pos);
        if (before && /[\p{L}\p{N}_]/u.test(before)) return;
        const query = text.slice(at);
        if (query.includes("\n") || query.includes(MARK)) return;
        api.query = {from: pos, to: pos + query.length};
    });
}

function finish(api, hooks) {
    const head = api.state.selection.main.head;
    if (api.query && (head < api.query.from || head > api.query.to || api.state.sliceDoc(api.query.from, api.query.from + 1) !== "@")) {
        api.query = null;
        hooks.onDismiss?.();
    }
    hooks.onFocus?.(api.tooltip());
    const current = openQuery(api);
    const key = current ? `${current.from}:${current.to}:${current.query}` : "";
    if (key === api.lastKey) return;
    api.lastKey = key;
    if (current) hooks.onDoc?.(api);
    else hooks.onDismiss?.();
}

function openQuery(api) {
    const origin = api.editing ?? api.query;
    if (!origin || origin.to == null || origin.to < origin.from) return null;
    const text = api.state.sliceDoc(origin.from, origin.to);
    if (!text.startsWith("@") || text.includes("\n") || text.includes(MARK)) return null;
    return {from: origin.from, to: origin.to, query: text.slice(1)};
}

class PillWidget extends WidgetType {
    constructor(pill, remove, focus, activate) { super(); this.pill = pill; this.remove = remove; this.focus = focus; this.activate = activate; }
    eq(other) { return other.pill.id === this.pill.id && other.pill.stale === this.pill.stale && other.pill.excerpt === this.pill.excerpt && other.pill.focused === this.pill.focused; }
    updateDOM(item, _view, previous) {
        if (previous.pill.id !== this.pill.id || previous.pill.excerpt !== this.pill.excerpt) return false;
        item.classList.toggle("stale", Boolean(this.pill.stale));
        item.classList.toggle("focused", this.pill.focused);
        if (this.pill.focused) item.setAttribute("aria-describedby", "composer-tooltip");
        else item.removeAttribute("aria-describedby");
        return true;
    }
    ignoreEvent() { return true; }
    toDOM() {
        const pill = this.pill;
        const item = document.createElement("span");
        item.className = `composer-pill${pill.stale ? " stale" : ""}${pill.focused ? " focused" : ""}`;
        item.setAttribute("role", "button");
        item.tabIndex = 0;
        const label = pill.kind === "selection" ? selectionLabel(pill.excerpt) : `@${pill.name}${pill.kind === "folder" ? "/" : ""}`;
        item.setAttribute("aria-label", pill.kind === "selection" ? `Selection from ${pill.name}` : `${pill.name}${pill.kind === "folder" ? " folder" : ""}`);
        item.dataset.pill = pill.id;
        if (pill.focused) item.setAttribute("aria-describedby", "composer-tooltip");
        item.onmousedown = event => { event.preventDefault(); this.focus(); };
        item.onclick = event => { event.preventDefault(); this.focus(); };
        item.ondblclick = event => {
            if (event.target.closest("button")) return;
            event.preventDefault();
            this.activate();
        };
        item.addEventListener("keydown", event => {
            if (event.target !== item || event.key !== "Enter" || event.isComposing ||
                event.shiftKey || event.altKey || event.ctrlKey || event.metaKey) return;
            event.preventDefault();
            event.stopPropagation();
            this.activate();
        });
        item.append(label);
        const remove = document.createElement("button");
        remove.type = "button";
        remove.className = "composer-pill-remove";
        remove.append(icon("x"));
        remove.setAttribute("aria-label", `Remove ${pill.name}`);
        remove.onmousedown = event => event.preventDefault();
        remove.onclick = event => { event.preventDefault(); event.stopPropagation(); this.remove(); };
        item.append(remove);
        return item;
    }
}

export function selectionLabel(excerpt) {
    const compact = String(excerpt ?? "").replace(/\s+/g, " ").trim();
    if (compact.length <= 28) return compact || "Selection";
    return `${compact.slice(0, 12)}…${compact.slice(-12)}`;
}

function insertText(api, text) {
    const head = api.state.selection.main.head;
    api.dispatch(api.state.update({
        changes: {from: head, insert: text},
        selection: EditorSelection.cursor(head + text.length),
    }));
}

function insertPill(api, attachment) {
    if (api.state.facet(EditorView.editable) === false) return "The composer is locked.";
    const query = openQuery(api);
    const head = api.state.selection.main.head;
    const from = query?.from ?? head;
    const to = query?.to ?? head;
    const current = scanPills(api.state);
    if (attachment.kind !== "selection" && current.filter(pill => pill.kind !== "selection").length >= MAX_MENTIONS) {
        return "Use at most six file or folder mentions.";
    }
    if (attachment.kind === "selection" && current.filter(pill => pill.kind === "selection").length >= MAX_SELECTIONS) {
        return "Use at most eight selected passages per message.";
    }
    const id = api.alloc();
    const existing = current.map(pill => pill.from >= to ? {
        ...pill, from: pill.from + 1 - (to - from), to: pill.to + 1 - (to - from),
    } : pill);
    const pill = {...attachment, id, from, to: from + 1};
    api.query = null;
    api.editing = null;
    api.dispatch(api.state.update({
        changes: {from, to, insert: MARK},
        effects: setPills.of([...existing, pill]),
        selection: EditorSelection.cursor(from + 1),
        scrollIntoView: true,
    }));
    return "";
}

function removePill(api, id) {
    if (api.state.facet(EditorView.editable) === false) return;
    const pill = scanPills(api.state).find(item => item.id === id);
    if (!pill) return;
    const next = scanPills(api.state).filter(item => item.id !== id).map(item => item.from > pill.from ? {
        ...item, from: item.from - 1, to: item.to - 1,
    } : item);
    api.dispatch(api.state.update({
        changes: {from: pill.from, to: pill.to, insert: ""},
        effects: [setPills.of(next), setFocus.of(null)],
        selection: EditorSelection.cursor(pill.from),
    }));
    api.focus();
}

function command(api, key, hooks) {
    if (hooks.composing) return "ignore";
    if (api.state.facet(EditorView.editable) === false && key !== "Escape") return "consumed";
    const query = openQuery(api);
    const pillsNow = scanPills(api.state);
    const focused = api.focusedPill();
    if (key === "Escape") {
        if (api.editing) {
            const session = api.editing;
            const next = scanPills(api.state).map(item => item.from >= session.to ? {
                ...item, from: item.from - (session.to - session.from) + 1, to: item.to - (session.to - session.from) + 1,
            } : item);
            next.push({...session.pill, from: session.from, to: session.from + 1});
            api.editing = null;
            api.query = null;
            api.dispatch(api.state.update({
                changes: {from: session.from, to: session.to, insert: MARK},
                effects: [setPills.of(next), setFocus.of(session.pill.id)],
                selection: EditorSelection.cursor(session.from + 1),
            }));
            hooks.onDismiss?.();
            return "consumed";
        }
        if (api.query || query) {
            api.query = null;
            hooks.onDismiss?.();
            return "consumed";
        }
        if (focused) {
            api.dispatch(api.state.update({effects: setFocus.of(null)}));
            return "consumed";
        }
        return "ignore";
    }
    if (key === "F2" && focused && focused.kind !== "selection") {
        const typed = `@${focused.name}`;
        const next = scanPills(api.state).filter(item => item.id !== focused.id).map(item => item.from > focused.from ? {
            ...item, from: item.from + typed.length - 1, to: item.to + typed.length - 1,
        } : item);
        api.editing = {from: focused.from, to: focused.to, pill: {...focused}};
        api.query = null;
        api.dispatch(api.state.update({
            changes: {from: focused.from, to: focused.to, insert: typed},
            effects: [setPills.of(next), setFocus.of(null)],
            selection: EditorSelection.cursor(focused.from + typed.length),
        }));
        return "consumed";
    }
    if (key === "Enter") {
        if (focused) {
            hooks.onReveal?.(focused);
            return "consumed";
        }
        if (query || api.isChoosing() || hooks.loading) {
            if (query && !hooks.loading && hooks.items?.length) {
                const chosen = hooks.items[Math.min(hooks.index ?? 0, hooks.items.length - 1)];
                const error = insertPill(api, {...chosen, kind: chosen.directory ? "folder" : "file"});
                if (error) hooks.onStatus?.(error);
            }
            return "consumed";
        }
        return "submit";
    }
    if ((key === "Tab" || (key === " " && hooks.navigated)) && query && !hooks.loading && hooks.items?.length) {
        const chosen = hooks.items[Math.min(hooks.index ?? 0, hooks.items.length - 1)];
        const error = insertPill(api, {...chosen, kind: chosen.directory ? "folder" : "file"});
        if (error) hooks.onStatus?.(error);
        return "consumed";
    }
    if (key === "Backspace") {
        if (!focused) return "ignore";
        removePill(api, focused.id);
        return "consumed";
    }
    if (key === "ArrowRight" || key === "ArrowLeft") {
        const head = api.state.selection.main.head;
        if (focused && key === "ArrowRight") {
            api.dispatch(api.state.update({selection: EditorSelection.cursor(focused.to)}));
            return "consumed";
        }
        if (focused && key === "ArrowLeft") {
            api.dispatch(api.state.update({selection: EditorSelection.cursor(focused.from)}));
            return "consumed";
        }
        const landing = pillsNow.find(pill => key === "ArrowRight" ? pill.from === head : pill.to === head);
        if (landing && api.state.selection.main.empty) {
            api.dispatch(api.state.update({effects: setFocus.of(landing.id)}));
            return "consumed";
        }
        return "ignore";
    }
    if ((key === "ArrowUp" || key === "ArrowDown") && query && !hooks.loading) {
        hooks.onPicker?.(key);
        return "consumed";
    }
    return "ignore";
}

/// CodeMirror UTF-16 positions over the saved source, excluding the BOM and counting CRLF once.
function sourceSteps(source) {
    const bom = source.charCodeAt(0) === 0xfeff ? 1 : 0;
    const chars = [...source.slice(bom)];
    const steps = [{units: 0, char: bom}];
    let units = 0;
    let charIndex = bom;
    for (let index = 0; index < chars.length; index += 1) {
        const char = chars[index];
        const pair = char === "\r" && chars[index + 1] === "\n";
        charIndex += char.length + (pair ? 1 : 0);
        units += char.codePointAt(0) > 0xffff ? 2 : 1;
        if (pair) index += 1;
        steps.push({units, char: charIndex});
    }
    return steps;
}

export function sourceExcerpt(source, from, to) {
    const steps = sourceSteps(source);
    const start = steps.find(step => step.units === from);
    const end = steps.find(step => step.units === to);
    if (!start || !end || from > to) throw new Error("The selection does not match the saved file.");
    return source.slice(start.char, end.char);
}

export function editorRange(source, charFrom, charTo) {
    const steps = sourceSteps(source);
    const start = steps.find(step => step.char === charFrom);
    const end = steps.find(step => step.char === charTo);
    if (!start || !end || charFrom > charTo) throw new Error("The saved range no longer matches this file.");
    return {from: start.units, to: end.units};
}
