// Local conversation UI. Approval grants refer to host-owned snapshots.

const $ = id => document.getElementById(id);
const MAX_MENTIONS = 6;
const HISTORY_LIMIT = 20;
const POLL_DELAY = 400;
const providerName = value => value === "codex" ? "Codex" : "Offline test provider";

export function setupConversation({invoke, getEditTarget, getFolder, labelForPath, reviewProposal, onEditApproved}) {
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
    let mentions = [];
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
        $("conversation-mention").disabled = locked || mentions.length === MAX_MENTIONS;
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
        for (const remove of $("conversation-mentions").querySelectorAll("button")) {
            remove.disabled = locked;
        }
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

    function renderMentions() {
        const list = $("conversation-mentions");
        list.hidden = mentions.length === 0;
        list.replaceChildren(...mentions.map(mention => {
            const name = labelForPath(mention.path);
            const item = document.createElement("li");
            const label = document.createElement("span");
            label.textContent = `@${name}${mention.directory ? "/" : ""}`;
            const remove = document.createElement("button");
            remove.type = "button";
            remove.textContent = "Remove";
            remove.setAttribute("aria-label", `Remove @${name}`);
            remove.onclick = () => {
                if (busy || pending || running) return;
                mentions = mentions.filter(existing => existing !== mention);
                renderMentions();
                render();
                $("conversation-mention").focus();
            };
            item.append(label, remove);
            return item;
        }));
    }

    function historyStatus(message) {
        if (running?.id === message.id) return "Streaming";
        return {
            interrupted: "Interrupted",
            cancelled: "Cancelled",
            stale: "Proposal unavailable",
            failed: "Failed",
        }[message.outcome] ?? "";
    }

    function renderHistory() {
        const list = $("conversation-history");
        list.hidden = history.length === 0;
        list.replaceChildren(...history.map(message => {
            const entry = document.createElement("li");
            const text = document.createElement("p");
            text.className = "conversation-user-prompt";
            text.textContent = message.prompt;
            const reply = document.createElement("p");
            reply.textContent = message.answer ?? "";
            reply.hidden = !message.answer;
            const status = historyStatus(message);
            entry.append(text, reply);
            if (message.sources?.length) {
                const sources = document.createElement("small");
                const locations = message.sources.map(({path, line, end_line}) => {
                    const range = end_line > line ? `${line}–${end_line}` : line;
                    return `${labelForPath(path)}:${range}`;
                });
                sources.textContent = `Sources: ${locations.join(", ")}`;
                entry.append(sources);
            }
            if (status) {
                const summary = document.createElement("small");
                summary.textContent = status;
                entry.append(summary);
            }
            return entry;
        }));
        if (history.length) {
            requestAnimationFrame(() => { list.scrollTop = list.scrollHeight; });
        }
    }

    function mention(path, isDirectory) {
        if (mentions.length >= MAX_MENTIONS) return;
        if (!mentions.some(entry => entry.path === path)) {
            mentions.push({path, directory: isDirectory});
        }
        picker.close();
        renderMentions();
        render();
        prompt.focus();
    }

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
                    isFolder ? listFolder(child) : mention(child, false);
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
        if (purpose === "reference" && mentions.length === MAX_MENTIONS) return;
        pickerPurpose = purpose;
        $("mention-heading").textContent = purpose === "target" ? "Choose a file to edit" : "Add a reference";
        directory = "";
        $("mention-up").hidden = $("mention-folder").hidden = true;
        picker.showModal();
        listFolder("");
    }
    $("conversation-mention").onclick = () => openPicker("reference");
    $("conversation-target-open").onclick = () => openPicker("target");
    $("conversation-target-clear").onclick = clearTarget;
    $("mention-up").onclick = () => listFolder(directory.substring(0, directory.lastIndexOf("/")));
    $("mention-folder").onclick = () => mention(directory, true);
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

    prompt.onkeydown = event => {
        if (event.key !== "Enter" || event.shiftKey || event.ctrlKey || event.altKey || event.metaKey ||
            event.isComposing) return;
        event.preventDefault();
        if (!event.repeat && !send.disabled) form.requestSubmit(send);
    };

    form.onsubmit = async event => {
        event.preventDefault();
        if (busy || pending || running) return;
        if (provider.value === "codex" && (!connected || accountBusy)) return;
        const modeValue = mode.value;
        const researchScope = $("conversation-research").value;
        const findChosen = modeValue === "edit" && Boolean(researchScope) && $("conversation-find-target").checked;
        let selection = null;
        if (modeValue === "edit" && target && !findChosen) {
            selection = getEditTarget(target);
            if (selection === undefined) {
                status("Save the edit target and finish its cell edit or open proposal before requesting a change.");
                return;
            }
        }
        const current = generation;
        busy = true;
        status("Preparing context…");
        render();
        try {
            const prepared = await invoke("prepare_agent_turn", {request: {
                prompt: prompt.value, selection, mentions, provider: provider.value, mode: modeValue,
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
            for (const file of prepared.files) appendExcerpt(items, labelForPath(file.path), file.text);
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
            mentions = [];
            clearTarget();
            $("conversation-research").value = "";
            $("conversation-find-target").checked = false;
            status(`Waiting for ${providerName(message.provider)}…`);
            renderMentions();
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
        mentions = [];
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
        renderMentions();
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
