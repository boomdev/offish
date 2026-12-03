// Local conversation UI. Approval grants refer to host-owned snapshots.

import { createComposer } from "./composer.mjs";

const $ = id => document.getElementById(id);
const HISTORY_LIMIT = 20;
const POLL_DELAY = 400;
const providerName = value => value === "codex" ? "Codex" : "Offline test provider";

export function setupConversation({invoke, getEditTarget, getFolder, labelForPath, fullPathFor, reviewProposal, onEditApproved, listOpenFiles, revealAttachment, confirmSelection}) {
    const prompt = $("conversation-prompt");
    const form = $("conversation-form");
    const send = $("conversation-send");
    const provider = $("conversation-provider");
    const mode = $("conversation-mode");
    const model = $("conversation-model");
    const settings = $("conversation-settings");
    const modelButton = $("conversation-model-open");
    const effort = $("conversation-effort");
    const fast = $("conversation-fast");
    const context = $("context-dialog");
    const picker = $("mention-dialog");
    const confirmDelete = $("conversation-delete");
    let generation = 0;
    let history = [];
    let target = null;
    let pickerPurpose = "reference";
    let pending = null;
    let running = null;
    let staged = null;
    let busy = false;
    let directory = "";
    let listing = 0;
    let deleteGeneration = -1;
    let accountBusy = false;
    let connected = false;
    let models = [];
    const status = message => {
        $("conversation-status").textContent = message;
    };
    const attachmentHooks = {
        items: [], index: 0, navigated: false, onStatus: status,
        onReveal: pill => revealAttachment?.(pill),
        label: () => provider.value === "codex" ? "Message to Codex" : "Message to offline test provider",
    };
    const composer = createComposer(attachmentHooks, prompt.getBoundingClientRect ? prompt : null);
    Object.defineProperty(prompt, "value", {
        configurable: true,
        get: () => composer.text(),
        set: value => value ? composer.setText(value) : composer.clear(),
    });

    function render() {
        const locked = busy || Boolean(pending || running);
        const codex = provider.value === "codex";
        prompt.readOnly = locked;
        provider.disabled = locked || accountBusy;
        mode.disabled = locked;
        modelButton.disabled = locked;
        const modelName = models.find(entry => entry.model === model.value)?.name;
        const modelLabel = codex ? modelName ?? (connected ? "Pilot default" : "Codex") : "Offline";
        $("conversation-model-current").textContent = modelLabel;
        modelButton.title = `Model settings · ${modelLabel}`;
        modelButton.setAttribute("aria-description", modelLabel);
        model.disabled = effort.disabled = fast.disabled = locked || accountBusy;
        send.disabled = locked || (codex && (!connected || accountBusy));
        send.hidden = Boolean(running);
        $("conversation-model-options").hidden = !codex || !connected;
        $("conversation-account").hidden = !codex;
        $("conversation-connect").disabled = locked || accountBusy;
        $("conversation-connect").textContent = connected ? "Reconnect ChatGPT" : "Continue with ChatGPT";
        $("conversation-disconnect").hidden = !connected;
        $("conversation-disconnect").disabled = locked || accountBusy;
        prompt.setAttribute("aria-label", codex ? "Message to Codex" : "Message to offline test provider");
        composer.setEditable(!locked);
        $("conversation-target-open").hidden = mode.value !== "edit";
        const findTarget = $("conversation-find-target");
        $("conversation-find-target-label").hidden = mode.value !== "edit";
        findTarget.disabled = locked || !$("conversation-research").value;
        $("conversation-target-open").disabled = locked;
        $("conversation-target-clear").disabled = locked;
        $("conversation-clear").hidden = history.length === 0;
        $("conversation-clear").disabled = locked;
        $("conversation-cancel").hidden = !running;
        $("conversation-review").hidden = !staged;
        $("conversation-review").disabled = locked;
        $("context-approve").disabled = busy;
        $("context-deny").disabled = busy;
        attachmentHooks.editable = () => !locked;
    }

    function renderTarget() {
        const editing = mode.value === "edit" && Boolean(target);
        $("conversation-target").hidden = !editing;
        if (editing) $("conversation-target-name").textContent = `Editing ${labelForPath(target)}`;
    }

    function clearTarget() {
        target = null;
        renderTarget();
    }

    let pickerFrame = 0;
    function positionPicker() {
        const list = $("composer-picker");
        if (!list || list.hidden || pickerFrame) return;
        pickerFrame = requestAnimationFrame(() => {
            pickerFrame = 0;
            if (list.hidden) return;
            const caret = composer.caretBounds();
            const box = prompt.getBoundingClientRect();
            const gap = 4;
            const visible = caret && caret.bottom > box.top && caret.top < box.bottom;
            list.style.visibility = visible ? "" : "hidden";
            if (!visible) return;
            list.style.width = `${box.width}px`;
            list.style.setProperty("--space-above-caret", `${Math.max(0, caret.top - 2 * gap)}px`);
            list.style.left = `${box.left}px`;
            list.style.bottom = `${window.innerHeight - caret.top + gap}px`;
            highlightPickerOption();
        });
    }

    if (composer.contentDOM()) {
        const reposition = () => {
            positionPicker();
            positionTooltip(composer.tooltip());
        };
        prompt.addEventListener("scroll", reposition, true);
        window.addEventListener("resize", reposition);
    }

    function highlightPickerOption() {
        const list = $("composer-picker");
        const content = composer.contentDOM();
        const active = list?.children[attachmentHooks.index];
        if (!content || !active) return;
        list.querySelector('[aria-selected="true"]')?.setAttribute("aria-selected", "false");
        active.setAttribute("aria-selected", "true");
        content.setAttribute("aria-activedescendant", active.id);
        const option = active.getBoundingClientRect();
        const box = list.getBoundingClientRect();
        if (option.top < box.top) list.scrollTop -= box.top - option.top;
        else if (option.bottom > box.top + list.clientHeight) list.scrollTop += option.bottom - box.top - list.clientHeight;
    }

    function renderPicker() {
        const list = $("composer-picker");
        if (!list) return;
        const mention = composer.mention();
        list.hidden = !mention;
        const content = composer.contentDOM();
        const active = mention && attachmentHooks.items[attachmentHooks.index];
        content?.setAttribute("aria-expanded", String(Boolean(mention)));
        if (active) content?.setAttribute("aria-activedescendant", `composer-option-${attachmentHooks.index}`);
        else content?.removeAttribute("aria-activedescendant");
        if (!mention) return;
        list.replaceChildren(...attachmentHooks.items.map((item, index) => {
            const button = document.createElement("button");
            button.type = "button";
            const kind = item.directory ? "folder" : "file";
            button.textContent = `${item.label || item.path}${item.directory ? "/" : ""}`;
            button.setAttribute("aria-description", kind);
            button.id = `composer-option-${index}`;
            button.setAttribute("role", "option");
            button.setAttribute("aria-selected", index === attachmentHooks.index ? "true" : "false");
            button.tabIndex = -1;
            button.onmousedown = event => event.preventDefault();
            button.onclick = event => {
                event.preventDefault();
                const error = composer.insertAttachment({...item, kind: item.directory ? "folder" : "file"});
                if (error) status(error);
                composer.focus();
            };
            return button;
        }));
        if (content) positionPicker();
    }

    function historyStatus(message) {
        if (running?.id === message.id) return message.answer ? "Streaming" : "Waiting";
        return {
            interrupted: "Interrupted",
            cancelled: "Cancelled",
            stale: "Proposal unavailable",
            failed: "Failed",
        }[message.outcome] ?? "";
    }

    function childAt(nodes, index) {
        if (!nodes || index < 0 || index >= nodes.length) return null;
        return nodes.item(index);
    }

    function followHistory(list) {
        const height = Number(list.clientHeight) || 0;
        const top = Number(list.scrollTop) || 0;
        const scroll = Number(list.scrollHeight) || 0;
        if (!height) return true;
        return scroll - top - height <= 48;
    }

    let scrollQueued = false;
    let scrollFollow = false;
    let scrollAnchor = 0;
    function noteScroll(list) {
        const top = Number(list.scrollTop) || 0;
        if (!scrollQueued) {
            scrollQueued = true;
            scrollFollow = followHistory(list);
            scrollAnchor = top;
            requestAnimationFrame(() => {
                scrollQueued = false;
                if (!scrollFollow || !history.length) return;
                if ((Number(list.scrollTop) || 0) !== scrollAnchor) return;
                const height = Number(list.clientHeight) || 0;
                list.scrollTop = height ? Math.max(0, list.scrollHeight - height) : list.scrollHeight;
            });
            return;
        }
        if (top !== scrollAnchor) scrollFollow = false;
    }

    function sourceLabel(message) {
        const locations = message.sources.map(({path, line, end_line}) => {
            const range = end_line > line ? `${line}–${end_line}` : line;
            return `${labelForPath(path)}:${range}`;
        });
        return `Sources: ${locations.join(", ")}`;
    }

    function namedChild(entry, className) {
        for (let index = 0; index < entry.children.length; index += 1) {
            const child = entry.children.item(index);
            if (child.className === className) return child;
        }
        return null;
    }

    function paintHistoryRow(entry, message) {
        const reply = entry.children.item(1);
        reply.textContent = message.answer ?? "";
        reply.hidden = !message.answer;
        const status = historyStatus(message);
        let statusNode = namedChild(entry, "conversation-turn-status");
        if (status) {
            if (!statusNode) {
                statusNode = document.createElement("small");
                statusNode.className = "conversation-turn-status";
                entry.append(statusNode);
            }
            statusNode.textContent = status;
        } else if (statusNode) statusNode.remove();
        let sourcesNode = namedChild(entry, "conversation-sources");
        if (message.sources?.length) {
            if (!sourcesNode) {
                sourcesNode = document.createElement("small");
                sourcesNode.className = "conversation-sources";
                entry.append(sourcesNode);
            }
            sourcesNode.textContent = sourceLabel(message);
        } else if (sourcesNode) sourcesNode.remove();
    }

    function historyRow(message) {
        const entry = document.createElement("li");
        entry.turnId = message.id;
        const text = document.createElement("p");
        text.className = "conversation-user-prompt";
        text.textContent = message.prompt;
        const reply = document.createElement("p");
        reply.textContent = message.answer ?? "";
        reply.hidden = !message.answer;
        entry.append(text, reply);
        if (message.sources?.length) {
            const sources = document.createElement("small");
            sources.className = "conversation-sources";
            sources.textContent = sourceLabel(message);
            entry.append(sources);
        }
        const status = historyStatus(message);
        if (status) {
            const summary = document.createElement("small");
            summary.className = "conversation-turn-status";
            summary.textContent = status;
            entry.append(summary);
        }
        return entry;
    }

    function renderHistory() {
        const list = $("conversation-history");
        noteScroll(list);
        list.hidden = history.length === 0;
        const live = history[history.length - 1];
        const row = childAt(list.children, list.children.length - 1);
        if (live && row?.turnId === live.id && list.children.length === history.length) {
            paintHistoryRow(row, live);
            return;
        }
        list.replaceChildren(...history.map(historyRow));
    }

    let pickerGeneration = 0;
    async function refreshPicker() {
        const mention = composer.mention();
        const list = $("composer-picker");
        if (!list || !mention) {
            if (list) list.hidden = true;
            attachmentHooks.items = [];
            return;
        }
        const generation = ++pickerGeneration;
        attachmentHooks.loading = true;
        attachmentHooks.items = [];
        attachmentHooks.index = 0;
        attachmentHooks.navigated = false;
        renderPicker();
        let items = [];
        try {
            items = mention.query
                ? await invoke("find_workspace_names", {query: mention.query})
                : (listOpenFiles?.() ?? []).slice(0, 20);
        } catch (error) {
            if (generation === pickerGeneration) status(String(error));
        }
        if (generation !== pickerGeneration) return;
        attachmentHooks.loading = false;
        attachmentHooks.items = items.map(item => ({...item, fullPath: fullPathFor?.(item.path)}));
        attachmentHooks.index = Math.min(attachmentHooks.index, Math.max(items.length - 1, 0));
        renderPicker();
    }
    attachmentHooks.onPicker = key => {
        if (!attachmentHooks.items.length) return;
        attachmentHooks.navigated = true;
        attachmentHooks.index = (attachmentHooks.index + (key === "ArrowDown" ? 1 : -1) + attachmentHooks.items.length) % attachmentHooks.items.length;
        highlightPickerOption();
    };
    attachmentHooks.onDoc = () => { refreshPicker().catch(error => status(String(error))); };
    function positionTooltip(text) {
        const tip = $("composer-tooltip");
        if (!tip) return;
        tip.textContent = text || "";
        const pill = text && prompt.querySelector(".composer-pill.focused");
        tip.hidden = !pill;
        if (!pill) return;
        const anchor = pill.getBoundingClientRect();
        const gap = 4;
        tip.style.maxHeight = `${Math.max(0, anchor.top - 2 * gap)}px`;
        tip.style.bottom = `${window.innerHeight - anchor.top + gap}px`;
        tip.style.left = `${Math.max(gap, Math.min(anchor.left, window.innerWidth - tip.offsetWidth - gap))}px`;
    }
    attachmentHooks.onFocus = positionTooltip;
    attachmentHooks.onDismiss = () => {
        attachmentHooks.loading = false;
        attachmentHooks.items = [];
        pickerGeneration += 1;
        renderPicker();
    };

    async function listFolder(path) {
        const request = ++listing;
        const entries = $("mention-entries");
        entries.replaceChildren();
        $("mention-path").textContent = "Loading…";
        $("mention-folder").disabled = true;
        try {
            const children = await invoke("list_directory", {path});
            if (!picker.open || request !== listing) return;
            directory = path;
            const rows = children.filter(entry => !entry.name.startsWith(".") &&
                ["root", "folder", "reference", "markdown"].includes(entry.kind));
            $("mention-path").textContent = path ? labelForPath(path) : "Workspace roots";
            $("mention-up").hidden = !path;
            $("mention-folder").hidden = pickerPurpose === "target" || !path;
            $("mention-folder").disabled = !path;
            entries.replaceChildren(...rows.map(entry => {
                const child = path ? `${path}/${entry.name}` : entry.name;
                const isFolder = entry.kind === "root" || entry.kind === "folder";
                const editable = pickerPurpose === "target" && !isFolder && entry.kind === "markdown";
                const item = document.createElement("li");
                const button = document.createElement("button");
                button.type = "button";
                button.textContent = editable
                    ? `Set ${entry.name} as edit target`
                    : `${entry.label ?? entry.name}${isFolder ? "/" : ""}`;
                button.disabled = pickerPurpose === "target" && !isFolder && !editable;
                button.setAttribute("aria-label", editable
                    ? `Set ${entry.name} as the edit target`
                    : isFolder ? `Browse ${entry.label ?? entry.name}` : `Mention ${entry.name}`);
                button.onclick = () => {
                    if (editable) {
                        target = child;
                        $("conversation-find-target").checked = false;
                        picker.close();
                        renderTarget();
                        prompt.focus();
                        return;
                    }
                    if (isFolder) listFolder(child);
                };
                item.append(button);
                return item;
            }));
            (entries.querySelector("button") ?? $("mention-folder")).focus();
        } catch (error) {
            if (picker.open && request === listing) $("mention-path").textContent = String(error);
        }
    }

    function openPicker(purpose) {
        if (busy || pending || running) return;
        pickerPurpose = purpose;
        $("mention-heading").textContent = purpose === "target" ? "Choose a file to edit" : "Add a reference";
        directory = "";
        $("mention-up").hidden = $("mention-folder").hidden = true;
        picker.showModal();
        listFolder("");
    }
    $("conversation-target-open").onclick = () => openPicker("target");
    $("conversation-target-clear").onclick = clearTarget;
    $("mention-up").onclick = () => listFolder(directory.substring(0, directory.lastIndexOf("/")));
    $("mention-folder").onclick = () => {};
    $("mention-close").onclick = () => picker.close();

    function appendExcerpt(container, title, text) {
        const label = document.createElement("h3");
        label.textContent = title;
        const excerpt = document.createElement("pre");
        excerpt.textContent = text;
        container.append(label, excerpt);
    }

    function option(value, label) {
        const entry = document.createElement("option");
        entry.value = value;
        entry.textContent = label;
        return entry;
    }

    function updateEffort() {
        const choice = models.find(entry => entry.model === model.value);
        const defaults = choice?.default_effort;
        effort.replaceChildren(option("", defaults ? `Default (${defaults})` : "Default"),
            ...(choice?.efforts ?? []).map(value => option(value, value)));
        effort.value = "";
        fast.checked = false;
        $("conversation-effort-label").hidden = !choice?.efforts.length;
        $("conversation-fast-label").hidden = !choice?.fast;
    }

    async function loadModels() {
        models = [];
        model.replaceChildren(option("", "Pilot default"));
        model.value = "";
        updateEffort();
        if (!connected) return;
        try {
            const catalog = await invoke("codex_models");
            models = catalog.models;
            model.replaceChildren(option("", "Pilot default"),
                ...models.map(entry => option(entry.model, entry.name)));
            model.value = models.find(entry => entry.model === "gpt-6.1-sol")?.model ?? models[0]?.model ?? "";
            updateEffort();
            if (!catalog.account_specific) {
                status("Using the Codex model catalog. ChatGPT checks access when you send.");
            }
        } catch (error) {
            status(String(error));
        }
    }

    model.onchange = () => {
        updateEffort();
        render();
    };
    mode.onchange = () => {
        if (mode.value !== "edit") {
            clearTarget();
            $("conversation-find-target").checked = false;
        }
        prompt.placeholder = mode.value === "edit" ? "Describe an edit or a new file." : "Ask a question.";
        render();
    };
    $("conversation-research").onchange = () => {
        if (!$("conversation-research").value) $("conversation-find-target").checked = false;
        render();
    };
    $("conversation-find-target").onchange = () => {
        if ($("conversation-find-target").checked) clearTarget();
        render();
    };

    provider.onchange = async () => {
        status("");
        render();
        if (provider.value !== "codex") return;
        accountBusy = true;
        render();
        try {
            connected = await invoke("chatgpt_connected");
            await loadModels();
        } catch (error) {
            connected = false;
            status(String(error));
        } finally {
            accountBusy = false;
            render();
        }
    };

    async function manageAccount(connect) {
        if (busy || pending || running || accountBusy) return;
        accountBusy = true;
        if (connect) status("Finish signing in to ChatGPT in your browser.");
        render();
        try {
            await invoke(connect ? "connect_chatgpt" : "disconnect_chatgpt");
            connected = connect;
            status(connect ? "ChatGPT connected." : "ChatGPT disconnected.");
            await loadModels();
        } catch (error) {
            status(String(error));
        } finally {
            accountBusy = false;
            render();
        }
    }

    $("conversation-connect").onclick = () => manageAccount(true);
    $("conversation-disconnect").onclick = () => manageAccount(false);

    if (!composer.contentDOM()) prompt.onkeydown = event => {
        if (event.key !== "Enter" || event.shiftKey || event.ctrlKey || event.altKey || event.metaKey ||
            event.isComposing) return;
        event.preventDefault();
        if (event.repeat || send.disabled) return;
        if (composer.press("Enter") === "consumed") return;
        form.requestSubmit(send);
    };
    attachmentHooks.onSubmit = () => {
        if (!send.disabled) form.requestSubmit(send);
    };
    prompt.attachSelection = attachment => {
        const error = composer.insertAttachment({kind: "selection", ...attachment});
        if (!error) composer.focus();
        return error;
    };
    prompt.attachFile = item => composer.insertAttachment({
        kind: item.directory ? "folder" : "file", name: item.name ?? item.path, ...item,
    });
    prompt.markSelectionStale = id => composer.markSelectionStale(id);
    prompt.dismissQuery = () => composer.dismissQuery();
    prompt.hasSelection = id => composer.selections().some(pill => pill.id === id);
    prompt.focus = () => composer.focus();

    form.onsubmit = async event => {
        event.preventDefault();
        if (busy || pending || running || composer.isChoosing()) return;
        if (provider.value === "codex" && (!connected || accountBusy)) return;
        const modeValue = mode.value;
        const researchScope = $("conversation-research").value;
        const findChosen = modeValue === "edit" && Boolean(researchScope) && $("conversation-find-target").checked;
        const attachments = composer.selections();
        for (const attached of attachments) {
            const stale = attached.stale || confirmSelection?.(attached);
            if (stale) {
                composer.markSelectionStale(attached.id);
                status(typeof stale === "string" ? stale : "The attached selection is stale. Remove it or reattach it from the saved file.");
                return;
            }
        }
        let selection = null;
        if (modeValue === "edit" && !findChosen) {
            if (!target && attachments.length > 1) {
                status("Choose one file to edit when attaching several passages.");
                return;
            }
            const [attached] = attachments;
            const editPath = target || attached?.path;
            if (editPath) selection = getEditTarget(editPath);
            if (selection === undefined) {
                status("Save the edit target and finish its cell edit or open proposal before requesting a change.");
                return;
            }
            if (attachments.length === 1 && editPath === attached.path) {
                selection = {path: attached.path, base: attached.base, from: attached.editorFrom, to: attached.editorTo};
            }
        }
        const current = generation;
        busy = true;
        status("Preparing context…");
        render();
        try {
            const prepared = await invoke("prepare_agent_turn", {request: {
                ...composer.requestContent(), selection, mentions: [], provider: provider.value, mode: modeValue,
                folder: modeValue === "edit" && !selection && !findChosen ? getFolder() : null,
                research: researchScope ? {
                    scope: researchScope,
                    folder: researchScope === "folder" ? getFolder() : null,
                    find_target: findChosen,
                } : null,
                settings: provider.value === "codex" ? {
                    model: model.value || null, effort: effort.value || null, fast: fast.checked,
                } : {},
            }});
            if (current !== generation) return;
            pending = {id: prepared.id, editPath: prepared.mode === "edit" ? prepared.selection?.path : undefined};
            $("context-intro").textContent = prepared.provider === "codex" ?
                "This turn sends your message and the exact text shown here to OpenAI using your ChatGPT plan." :
                "The offline test provider receives the message and exact text shown here.";
            const task = [prepared.mode === "edit" ? "Edit" : "Ask"];
            if (prepared.provider === "codex") {
                const settings = prepared.settings;
                task.push(models.find(entry => entry.model === settings?.model)?.name ??
                    settings?.model ?? "Pilot default");
                if (settings?.effort) task.push(`Effort ${settings.effort}`);
                if (settings?.fast) task.push("Fast mode");
            }
            $("context-task").textContent = task.join(" · ");
            const items = $("context-items");
            items.replaceChildren();
            appendExcerpt(items, "Message", prepared.prompt);
            if (prepared.selection) {
                const label = prepared.selection.whole ?
                    (prepared.mode === "edit" ? "Document body" : "Whole document") : "Selection";
                appendExcerpt(items, `${label} in ${labelForPath(prepared.selection.path)}`, prepared.selection.text);
            }
            if (prepared.creation_folder) {
                appendExcerpt(items, "Default folder for new files", prepared.creation_folder.label);
            }
            if (prepared.research) {
                appendExcerpt(items, prepared.research.find_target ? "Find one saved file" : "Research scope", prepared.research.summary);
            }
            for (const file of prepared.files) appendExcerpt(items, file.label || labelForPath(file.path), file.text);
            $("context-limit").hidden = !prepared.limited;
            status("");
            context.showModal();
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
            }
        }
    };

    context.addEventListener("cancel", event => {
        if (busy) event.preventDefault();
    });
    $("context-deny").onclick = () => context.close();
    context.addEventListener("close", async () => {
        $("context-items").replaceChildren();
        if (!pending) return;
        const {id} = pending;
        const current = generation;
        pending = null;
        busy = true;
        render();
        try {
            await invoke("cancel_agent_turn", {id});
            if (current === generation) status("Context was declined.");
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
                prompt.focus();
            }
        }
    });

    function schedulePoll(message) {
        setTimeout(async () => {
            if (running !== message) return;
            try {
                const update = await invoke("poll_agent_turn", {id: message.id});
                if (running !== message) return;
                if (update.type === "waiting") {
                    schedulePoll(message);
                    return;
                }
                if (update.type === "delta") {
                    message.answer += update.text;
                    renderHistory();
                    schedulePoll(message);
                    return;
                }
                const wasFocused = document.activeElement === $("conversation-cancel");
                running = null;
                if (update.type === "done") {
                    history[history.indexOf(message)] = update.message;
                    staged = update.staged;
                    if (staged) {
                        renderHistory();
                        await showStaged();
                        return;
                    }
                    status(update.message.outcome === "complete" ? "Answer ready." :
                        "No change proposal was available. Check the reply or try again.");
                } else if (update.type === "failed") {
                    history[history.indexOf(message)] = update.message;
                    status(update.error);
                } else {
                    status("The turn was interrupted.");
                }
                renderHistory();
                render();
                if (wasFocused) (staged ? $("conversation-review") : prompt).focus();
            } catch (error) {
                if (running !== message) return;
                running = null;
                invoke("cancel_agent_turn", {id: message.id}).catch(() => {});
                status(String(error));
                renderHistory();
                render();
                prompt.focus();
            }
        }, POLL_DELAY);
    }

    $("context-approve").onclick = async () => {
        if (!pending || busy) return;
        const current = generation;
        const {id, editPath} = pending;
        busy = true;
        render();
        try {
            const message = await invoke("approve_agent_turn", {id});
            if (current !== generation) return;
            if (editPath) onEditApproved(editPath);
            running = message;
            staged = null;
            history = [...history, message].slice(-HISTORY_LIMIT);
            prompt.value = "";
            clearTarget();
            $("conversation-research").value = "";
            $("conversation-find-target").checked = false;
            status(`Waiting for ${providerName(message.provider)}…`);
            renderHistory();
            schedulePoll(message);
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                pending = null;
                busy = false;
                context.close();
                render();
                (running ? $("conversation-cancel") : prompt).focus();
            }
        }
    };

    $("conversation-cancel").onclick = async () => {
        if (!running) return;
        const message = running;
        const current = generation;
        running = null;
        busy = true;
        render();
        try {
            const result = await invoke("cancel_agent_turn", {id: message.id});
            if (current !== generation) return;
            if (result) history[history.indexOf(message)] = result;
            status(result?.outcome === "complete" ?
                "The turn finished before cancellation. Its proposal was dismissed." : "Turn cancelled.");
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                renderHistory();
                render();
                prompt.focus();
            }
        }
    };

    async function showStaged() {
        const proposal = staged;
        const current = generation;
        if (!proposal || busy) return;
        busy = true;
        render();
        try {
            await reviewProposal(proposal);
            if (current === generation) {
                staged = null;
                status(proposal.kind === "create" ? "" : "Proposal opened in the editor.");
            }
        } catch (error) {
            if (current === generation) status(`Proposal ready. ${error}`);
        } finally {
            if (current === generation) {
                busy = false;
                render();
            }
        }
    }
    $("conversation-review").onclick = showStaged;

    $("conversation-clear").onclick = () => {
        deleteGeneration = generation;
        confirmDelete.returnValue = "cancel";
        confirmDelete.showModal();
    };
    confirmDelete.addEventListener("close", async () => {
        if (confirmDelete.returnValue !== "clear" || deleteGeneration !== generation) return;
        const current = generation;
        busy = true;
        render();
        try {
            await invoke("clear_conversation");
            if (current !== generation) return;
            staged = null;
            history = [];
            renderHistory();
            status("Conversation cleared.");
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
                prompt.focus();
            }
        }
    });

    return async function reset(enabled) {
        const current = ++generation;
        listing++;
        history = [];
        prompt.value = "";
        composer.dismissQuery();
        target = null;
        pending = running = staged = null;
        busy = Boolean(enabled);
        provider.value = "offline";
        mode.value = "ask";
        $("conversation-research").value = "";
        $("conversation-find-target").checked = false;
        mode.onchange();
        prompt.value = "";
        settings.hidePopover();
        for (const dialog of [picker, context, confirmDelete]) {
            if (dialog.open) dialog.close();
        }
        $("context-items").replaceChildren();
        status("");
        renderTarget();
        renderHistory();
        render();
        if (!enabled) return;
        try {
            const stored = await invoke("conversation_history");
            if (current !== generation) return;
            history = stored;
            renderHistory();
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
            }
        }
    };
}
