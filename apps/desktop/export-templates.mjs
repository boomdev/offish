export function templateOptionIndex(index, count, key) {
    if (count <= 0) return null;
    if (key === "Home") return 0;
    if (key === "End") return count - 1;
    if (key === "ArrowDown") return Math.min(count - 1, (index < 0 ? -1 : index) + 1);
    if (key === "ArrowUp") return index <= 0 ? 0 : index - 1;
    return null;
}

export function templateSelectionAfterRemoval(entries, selectedId, removedId) {
    if (selectedId !== removedId) return selectedId;
    return entries.find(entry => entry.id !== removedId && entry.builtin)?.id ?? "builtin";
}

export function createExportTemplatePicker({document, $, invoke}) {
    const dialog = $("export-templates");
    const list = $("export-templates-list");
    const formatInput = $("export-templates-format");
    const add = $("export-templates-add");
    const remove = $("export-templates-remove");
    const next = $("export-templates-continue");
    const close = $("export-templates-cancel");
    const confirm = $("export-templates-confirm");
    const keep = $("export-templates-confirm-cancel");
    const removeCopy = $("export-templates-confirm-remove");
    const message = $("export-templates-status");
    const error = $("export-templates-error");
    let current;

    function clearError() {
        error.hidden = true;
        error.textContent = "";
    }

    function showError(problem) {
        error.textContent = String(problem);
        error.hidden = false;
    }

    function controls(session) {
        const ready = !session.loading && !session.busy;
        const selected = session.entries.find(entry => entry.id === session.selected);
        formatInput.disabled = session.busy;
        add.disabled = !ready;
        remove.disabled = !ready;
        remove.hidden = !selected || selected.builtin;
        next.disabled = !ready || !selected;
        keep.disabled = session.busy;
        removeCopy.disabled = session.busy;
        list.setAttribute("aria-busy", String(session.loading));
        for (const option of list.children) option.disabled = !ready;
    }

    function focusOption(session, fallback = close) {
        (document.getElementById(`export-template-${session.selected}`) ?? fallback).focus();
    }

    function paint(session) {
        list.replaceChildren(...session.entries.map(entry => {
            const option = document.createElement("button");
            option.type = "button";
            option.className = "template-option";
            option.setAttribute("role", "option");
            option.id = `export-template-${entry.id}`;
            option.textContent = entry.label;
            const selected = entry.id === session.selected;
            option.setAttribute("aria-selected", String(selected));
            option.tabIndex = selected ? 0 : -1;
            option.onclick = () => select(session, entry.id);
            return option;
        }));
        controls(session);
    }

    function select(session, id) {
        if (current !== session || session.loading || session.busy) return;
        confirm.hidden = true;
        session.selected = id;
        paint(session);
        focusOption(session);
    }

    async function load(session, preferred, {clear = false} = {}) {
        const request = {};
        const format = session.format;
        session.request = request;
        session.loading = true;
        if (clear) {
            session.entries = [];
            session.selected = null;
        }
        paint(session);
        try {
            const entries = await invoke("list_export_templates", {format});
            if (current !== session || session.request !== request) return false;
            session.entries = entries;
            session.selected = entries.some(entry => entry.id === preferred) ? preferred : "builtin";
            return true;
        } catch (problem) {
            if (current === session && session.request === request) showError(problem);
            return false;
        } finally {
            if (current === session && session.request === request) {
                session.loading = false;
                paint(session);
            }
        }
    }

    function finish(session, value) {
        if (current !== session) return;
        current = null;
        dialog.close();
        session.resolve(value);
        if (value == null && session.returnFocus?.isConnected) session.returnFocus.focus();
    }

    async function operate(action, onError) {
        const session = current;
        if (!session || session.loading || session.busy) return;
        const {format, selected: id} = session;
        clearError();
        session.busy = true;
        controls(session);
        let restoreFocus;
        try {
            restoreFocus = await action(session, format, id);
        } catch (problem) {
            if (current !== session) return;
            if (onError) await onError(session, id);
            if (current === session) {
                showError(problem);
                restoreFocus = close;
            }
        } finally {
            if (current === session) {
                session.busy = false;
                controls(session);
                if (restoreFocus) focusOption(session, restoreFocus);
            }
        }
    }

    dialog.oncancel = event => {
        event.preventDefault();
        if (!current) return;
        if (!confirm.hidden && !current.busy) {
            confirm.hidden = true;
            remove.focus();
            return;
        }
        finish(current, null);
    };
    close.onclick = () => {
        if (current) finish(current, null);
    };
    next.onclick = () => operate(async (session, format, id) => {
        if (!id) return;
        const label = await invoke("check_export_template", {format, id});
        finish(session, {id, label});
    });
    add.onclick = () => operate(async (session, format) => {
        const added = await invoke("import_export_template", {format});
        if (current !== session) return;
        if (!added) {
            message.textContent = "Import canceled. The template list is unchanged.";
            return add;
        }
        if (await load(session, added.id) && current === session) {
            message.textContent = `Added ${added.label}.`;
        }
        return add;
    });
    remove.onclick = () => {
        const selected = current?.entries.find(entry => entry.id === current.selected);
        if (!selected || selected.builtin || current.loading || current.busy) return;
        $("export-templates-confirm-text").textContent = `Remove Offish's copy of ${selected.label}? The original file is not deleted.`;
        confirm.hidden = false;
        keep.focus();
    };
    keep.onclick = () => {
        confirm.hidden = true;
        if (current) focusOption(current);
    };
    removeCopy.onclick = () => operate(async (session, _format, id) => {
        const selected = session.entries.find(entry => entry.id === id);
        if (!selected || selected.builtin || confirm.hidden) return;
        confirm.hidden = true;
        await invoke("remove_export_template", {id});
        if (current !== session) return;
        const preferred = templateSelectionAfterRemoval(session.entries, session.selected, id);
        if (await load(session, preferred) && current === session) {
            message.textContent = `${selected.label} was removed. The built-in template is selected.`;
        }
        return close;
    }, (session, id) => load(session, id));

    formatInput.onchange = () => {
        const session = current;
        if (!session || session.mode !== "manage" || session.busy) return;
        session.format = formatInput.value;
        confirm.hidden = true;
        clearError();
        message.textContent = "";
        hint(session.format);
        void load(session, "builtin", {clear: true});
    };
    list.addEventListener("keydown", event => {
        const session = current;
        if (!session || session.loading || session.busy) return;
        const index = templateOptionIndex(
            session.entries.findIndex(entry => entry.id === session.selected),
            session.entries.length,
            event.key,
        );
        if (index == null) return;
        event.preventDefault();
        event.stopPropagation();
        select(session, session.entries[index].id);
    });

    function hint(format) {
        $("export-templates-hint").textContent = format === "pdf"
            ? "Choose a self-contained .css print stylesheet."
            : "A reference .docx supplies styles and page properties. Exported text comes from the Markdown.";
    }

    return function open({mode, format, returnFocus}) {
        if (current) return Promise.resolve(null);
        return new Promise(resolve => {
            const session = {mode, format, returnFocus, resolve, entries: [], loading: true, busy: false};
            current = session;
            $("export-templates-heading").textContent = mode === "export"
                ? `Choose a ${format.toUpperCase()} template` : "Export templates";
            $("export-templates-format-label").hidden = mode !== "manage";
            formatInput.value = format;
            next.hidden = mode !== "export";
            close.textContent = mode === "export" ? "Cancel" : "Close";
            hint(format);
            confirm.hidden = true;
            clearError();
            message.textContent = "";
            paint(session);
            dialog.showModal();
            close.focus();
            load(session, "builtin").then(loaded => {
                if (loaded && current === session && document.activeElement === close) focusOption(session);
            });
        });
    };
}
