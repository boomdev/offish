import { ViewPlugin } from "@codemirror/view";

export function isSaveShortcut(event) {
    if (event.altKey || event.repeat) return false;
    if (!(event.ctrlKey || event.metaKey)) return false;
    const key = typeof event.key === "string" ? event.key.toLowerCase() : "";
    return key === "s" || event.code === "KeyS";
}

// CodeMirror ignores keymaps while view.composing is true, so a Ctrl+S that
// arrives as Pinyin commits never reaches the Mod-s binding. Capture the key
// first, and if a composition is still open, save on the following
// compositionend or the next update where composing is false.
export function createSaveShortcut(view, save) {
    let pending = false;
    let pendingAll = false;
    let deferred = false;
    let due = [];
    let scheduled = false;
    let dead = false;

    const schedule = () => {
        if (scheduled) return;
        scheduled = true;
        queueMicrotask(() => {
            scheduled = false;
            if (dead) return;
            if (view.composing) {
                pending = true;
                pendingAll ||= due.some(Boolean);
                due = [];
                deferred = false;
                return;
            }
            const requests = due;
            due = [];
            deferred = false;
            for (const all of requests) save(all);
        });
    };

    const request = (fromComposition = false, all = false) => {
        if (view.composing) {
            pending = true;
            pendingAll ||= all;
            return;
        }
        all ||= pendingAll;
        pendingAll = false;
        pending = false;
        if (fromComposition) {
            if (deferred) return;
            deferred = true;
        }
        due.push(all);
        schedule();
    };

    const onKeyDown = (event) => {
        if (!isSaveShortcut(event)) return;
        event.preventDefault();
        event.stopPropagation();
        request(false, event.shiftKey);
    };

    const onCompositionEnd = () => {
        if (pending) request(true);
    };

    view.dom.addEventListener("keydown", onKeyDown, true);
    view.dom.addEventListener("compositionend", onCompositionEnd);

    return {
        update() {
            if (pending && !view.composing) request(true);
        },
        destroy() {
            dead = true;
            view.dom.removeEventListener("keydown", onKeyDown, true);
            view.dom.removeEventListener("compositionend", onCompositionEnd);
        },
    };
}

export function saveShortcut(save) {
    return ViewPlugin.fromClass(class {
        constructor(view) {
            this.shortcut = createSaveShortcut(view, save);
        }

        update() {
            this.shortcut.update();
        }

        destroy() {
            this.shortcut.destroy();
        }
    });
}
