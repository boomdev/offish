// Conversation UI. Offish owns workspace reads and proposal review.

import { setupTabDrag } from "./tab-scroll.mjs";
import { isSheet } from "./sheet.mjs";
import { setupDocumentReview } from "./document-review.mjs";
import { createComposer } from "./composer.mjs";
import { fillFormatted } from "./history-format.mjs";
import { icon } from "./icons.mjs";

const $ = id => document.getElementById(id);
const HISTORY_LIMIT = 20;
const POLL_DELAY = 80;
const PROVIDERS = {
    codex: {
        name: "Codex",
        label: "Message to Codex",
        idle: "Codex",
        fallback: "Pilot default",
        destination: "OpenAI via your ChatGPT plan",
        connectedCommand: "chatgpt_connected",
        supportsFixture: true,
        accountName: "ChatGPT",
        connectCommand: "connect_chatgpt",
        disconnectCommand: "disconnect_chatgpt",
        connectLabel: "Continue with ChatGPT",
        reconnectLabel: "Reconnect ChatGPT",
        signingIn: "Finish signing in to ChatGPT in your browser.",
        connectedStatus: "ChatGPT connected.",
        disconnectedStatus: "ChatGPT disconnected.",
        preferredModel: "gpt-6.1-sol",
        catalogNotice: "Using the Codex model catalog. ChatGPT checks access when you send.",
    },
    opencode: {
        name: "OpenCode",
        label: "Message to OpenCode",
        idle: "OpenCode",
        fallback: "Choose a Zen model",
        destination: "OpenCode Zen and its model providers (including chat titles)",
        connectedCommand: "opencode_connected",
        requiresModel: true,
        publicAccess: true,
        connectCommand: "connect_opencode",
        disconnectCommand: "disconnect_opencode",
        connectLabel: "Continue with OpenCode",
        reconnectLabel: "Reconnect OpenCode",
        signingIn: "Opening OpenCode Console in your browser…",
        connectedStatus: "OpenCode Console connected.",
        disconnectedStatus: "OpenCode disconnected.",
        preferredModel: "opencode/big-pickle",
        catalogNotice: "Using public OpenCode Zen models for this session. Anonymous limits apply.",
    },
    cursor: {
        name: "Cursor",
        label: "Message to Cursor",
        idle: "Cursor",
        fallback: "Account default",
        destination: "Cursor via your Cursor account",
        connectedCommand: "cursor_connected",
        retrySession: true,
        connectCommand: "connect_cursor",
        disconnectCommand: "disconnect_cursor",
        connectLabel: "Continue with Cursor",
        reconnectLabel: "Reconnect Cursor",
        signingIn: "Finish signing in to Cursor in your browser.",
        connectedStatus: "Cursor connected.",
        disconnectedStatus: "Cursor disconnected.",
        preferredModel: "",
        catalogNotice: "Using the Cursor model catalog for this account.",
    },
};
const providerName = value => PROVIDERS[value]?.name ?? "Codex";

// Only advertised options for the current driver can reach the composer.
export function declaredModels(catalog, driver) {
    const caps = catalog?.capabilities;
    if (!caps || caps.driver !== driver || caps.model_selection !== true || !Array.isArray(catalog.models)) return [];
    return catalog.models.filter(row => typeof row?.model === "string" && row.model.trim()).map(row => {
        const efforts = caps.effort === true && Array.isArray(row.efforts) ?
            row.efforts.filter(item => typeof item === "string" && item.length) : [];
        return {
            model: row.model, name: typeof row.name === "string" ? row.name : row.model,
            efforts, default_effort: efforts.includes(row.default_effort) ? row.default_effort : null,
            fast: caps.fast === true && row.fast === true,
            image_input: caps.image_input === true && row.image_input === true,
        };
    });
}

export function citationRange(disk, evidence) {
    const {revision, start, end} = evidence;
    if (!revision || disk.revision !== revision || typeof disk.text !== "string" ||
        !Number.isSafeInteger(start) || !Number.isSafeInteger(end) || start < 0 || start >= end) {
        throw new Error("The cited source has changed or moved.");
    }
    const bytes = new TextEncoder().encode(disk.text);
    const offset = at => {
        if (at > bytes.length || (bytes[at - 1] === 13 && bytes[at] === 10)) throw new Error("Invalid citation.");
        // The editor omits the initial BOM. Keep any later U+FEFF characters.
        return new TextDecoder("utf-8", {fatal: true})
            .decode(bytes.subarray(0, at)).replaceAll("\r\n", "\n").length;
    };
    const anchor = offset(start), head = offset(end);
    if (anchor === head) throw new Error("Invalid citation.");
    return {anchor, head};
}

function locationLabel({path, line, end_line}, labelForPath) {
    const range = end_line > line ? `${line}–${end_line}` : line;
    return `${labelForPath(path)}:${range}`;
}

function citationButton(source, labelForPath, reveal) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = "conversation-citation";
    const location = locationLabel(source, labelForPath);
    button.textContent = location.split("/").at(-1);
    button.title = location + " · Escape returns here";
    button.setAttribute("aria-label", "Show saved passage in " + location);
    button.addEventListener("click", () => reveal(source, button));
    return button;
}

// Only the host's verified references can turn answer text into navigation.
export function paintAnswer(reply, message, labelForPath, reveal) {
    const sources = message.sources ?? [];
    const linked = new Set();
    fillFormatted(reply, message.answer ?? "", index => {
        const source = sources[index];
        if (!reveal || !source?.evidence?.cited) return;
        linked.add(index);
        return citationButton(source, labelForPath, reveal);
    });
    reply.hidden = !message.answer;
    const remaining = sources.filter((_, i) => !linked.has(i));
    if (!remaining.length) return null;
    const details = document.createElement("details");
    details.className = "conversation-sources";
    const heading = document.createElement("summary");
    heading.textContent = remaining.some(s => s.evidence?.cited)
        ? `Supporting passages (${remaining.length})` : `Consulted (${remaining.length})`;
    details.append(heading);
    for (const source of remaining) {
        const link = source.evidence && reveal ? citationButton(source, labelForPath, reveal) :
            document.createElement("span");
        link.textContent = locationLabel(source, labelForPath);
        details.append(link);
    }
    return details;
}

export function setupConversation({invoke, revealCitation, getActiveDocument, getEditTarget, getFolder, labelForPath, fullPathFor, reviewProposal, onEditApproved, listOpenFiles, revealAttachment, confirmSelection}) {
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
    const transferDialog = $("provider-transfer");
    let finishTransfer;
    transferDialog.addEventListener("close", () => {
        $("transfer-preview").textContent = "";
        finishTransfer?.(transferDialog.returnValue);
        finishTransfer = null;
    });
    for (const action of ["cancel", "fresh", "confirm"]) {
        $("transfer-" + action).onclick = () => {
            transferDialog.returnValue = action;
            transferDialog.close();
        };
    }
    const resetDialog = $("conversation-reset");
    const resetSessionsDialog = $("provider-sessions-reset");
    const resetSessionsButton = $("provider-sessions-reset-open");
    const picker = $("mention-dialog");
    const confirmDelete = $("conversation-delete");
    const fixtureScope = $("fixture-scope");
    const fixtureRetain = $("fixture-retain");
    let generation = 0;
    const tabs = $("conversation-tabs");
    setupTabDrag(tabs, (from, to) => {
        const open = catalog.chats.filter(entry => entry.open);
        const action = from < to ? {move_after: open[to].id} : {move_before: open[to].id};
        changeChat(action, open[from].id);
    });
    const chatBar = $("chat-bar");
    const emptyChat = $("chat-empty");
    const library = $("chat-library");
    const historyButton = $("chat-library-open");
    const chats = new Map();
    let catalog = {active: null, chats: []};
    let scope;
    let chat = newChat(null);
    let target = null;
    let pickerPurpose = "reference";
    let pending = null;
    let busy = false;
    let directory = "";
    let listing = 0;
    let deletion = null;
    let accountBusy = false;
    let connected = false;
    let runtimeUnavailable = false;
    let fixtureStatus = null;
    let models = [];
    let catalogRequest = 0;
    let catalogDriver = null;
    let catalogWorkspace = null;
    let resolvedRoute = null;
    function updateRouteLabel(resolved) {
        if (resolved !== undefined) resolvedRoute = resolved;
        const route = $("workspace-tool-route");
        resolved = resolvedRoute;
        if (resolved === "native") {
            route.textContent = "Native workspace · Tools use a private copy. Changes require review.";
            route.hidden = false;
            return;
        }
        if (resolved === "dedicated") {
            route.textContent = "Dedicated Offish workflow · This request stays on its existing review path.";
            route.hidden = false;
            return;
        }
        if (resolved === "mediated") {
            route.textContent = "Offish tools · Native file access is unavailable. Offish handles workspace searches and reads.";
            route.hidden = false;
            return;
        }
        if (!catalogWorkspace) {
            route.hidden = true;
            return;
        }
        route.textContent = catalogWorkspace.native_reads === true
            ? "Native workspace available · Ordinary Ask and Edit can use a private copy. Changes require review."
            : "Offish tools · Native file access is unavailable. Offish handles workspace searches and reads.";
        route.hidden = false;
    }
    const status = message => {
        chat.status = message;
        $("conversation-status").textContent = message;
        const emptyStatus = $("chat-empty-status");
        emptyStatus.textContent = message;
        emptyStatus.hidden = !message;
    };
    const attachmentHooks = {
        items: [], index: 0, navigated: false, onStatus: status,
        onReveal: pill => revealAttachment?.(pill),
        label: () => PROVIDERS[provider.value]?.label ?? "Message",
    };
    const composer = createComposer(attachmentHooks, prompt.getBoundingClientRect ? prompt : null);
    Object.defineProperty(prompt, "value", {
        configurable: true,
        get: () => composer.text(),
        set: value => value ? composer.setText(value) : composer.clear(),
    });

    function paintComments() {
        const host = $("review-comments");
        host.replaceChildren();
        host.hidden = !chat.comments.length;
        for (const entry of chat.comments) {
            const row = document.createElement("div");
            const label = document.createElement("label");
            label.textContent = entry.label;
            if (entry.quote) {
                const quote = document.createElement("blockquote");
                quote.textContent = entry.quote;
                label.append(quote);
            }
            const input = document.createElement("textarea");
            input.rows = 2;
            input.maxLength = 256;
            input.placeholder = "Optional comment";
            input.value = entry.comment;
            input.oninput = () => { entry.comment = input.value; };
            label.append(input);
            const remove = chatButton("Remove " + entry.label, "×", () => {
                chat.comments = chat.comments.filter(c => c !== entry);
                paintComments();
                render();
                prompt.focus();
            });
            remove.title = "Remove from message";
            row.append(remove, label);
            host.append(row);
        }
        renderTarget();
    }
    // Keep the same button and its dialog focus target across transcript rebuilds.
    const reviewEntry = $("saved-review-entry");
    const savedReview = $("saved-review");
    const reviewProvider = () => catalog.chats.find(row => row.id === chat.id)?.review_provider;
    const resetReview = setupDocumentReview({invoke, status, revealCitation,
        onDiscuss(summary, item, amend, source) {
            const first = chat.comments[0];
            if (first && (first.amend !== amend || first.review_id !== summary.review_id ||
                (amend && first.base !== source.revision))) {
                return status("Remove the current attachments before changing review, revision or mode.");
            }
            if (chat.comments.length && (item.id === "all" || chat.comments.some(c => c.finding_id === "all"))) {
                return status("Remove the current review attachments before switching between findings and the entire report.");
            }
            if (amend && chat.comments.length >= 4) return status("Propose up to four amendments at a time.");
            if (chat.comments.length >= 8) return status("Attach at most eight findings.");
            if (!chat.comments.some(c => c.finding_id === item.id && c.review_id === summary.review_id)) {
                chat.comments.push({review_id:summary.review_id, finding_id:item.id,
                    amend, path:source.path, base:source.revision, quote:item.finding.quote,
                    label:(amend ? "Amend · " : "") + source.path + " · " + item.finding.note, comment:"", provider:provider.value});
            }
            target = null;
            mode.value = amend ? "edit" : "ask";
            mode.onchange();
            paintComments();
            prompt.focus();
            // A reopened chat can have a saved provider but no loaded account state yet.
            if (!connected && !accountBusy && !catalogDriver) provider.onchange();
            status(amend ? "Send to address the selected findings, or add instructions first. You can review each proposed change." : item.id === "all" ? "Send a question about the saved report. No new document review will run." :
                "Add your question, or reopen Saved review to include another finding.");
        },
        savedContext() { return {scope,chatId:chat.id,provider:provider.value,destination:PROVIDERS[provider.value]?.destination}; },
        onSaved(source) {
            const entry = catalog.chats.find(row => row.id === source.chatId);
            if (entry && entry.review_provider !== source.provider) {
                entry.review_provider = source.provider;
                if (entry.id === chat.id) renderHistory();
            }
            render();
        },
        context() {
            const source = getActiveDocument?.();
            const cloud = PROVIDERS[provider.value];
            if (!source?.base || isSheet(source.path) || !cloud || fixtureStatus !== null || !connected || !chat.id || pending || chat.running) return null;
            return {scope, chatId: chat.id, path: source.path, revision: source.base,
                provider: provider.value, model: PROVIDERS[provider.value]?.requiresModel ? selectedModel()?.model : undefined,
                destination: cloud.destination};
        }
    });

    function render() {
        const empty = chat.id === null;
        const locked = empty || busy || Boolean(pending || chat.running);
        const cloud = PROVIDERS[provider.value];
        const savedProvider = reviewProvider();
        savedReview.disabled = locked || accountBusy || provider.value !== savedProvider;
        if (savedProvider) savedReview.textContent = "Saved review · " + PROVIDERS[savedProvider]?.name;
        form.hidden = empty;
        chatBar.hidden = empty;
        emptyChat.hidden = !empty;
        const historyHost = empty ? emptyChat : chatBar;
        if (historyButton.parentNode !== historyHost) historyHost.append(historyButton);
        historyButton.hidden = empty && catalog.chats.length === 0;
        $("chat-empty-new").disabled = $("chat-new").disabled = scope === undefined || busy || Boolean(pending) || accountBusy;
        $("conversation-reset-open").disabled = chat.id === null || locked;
        resetSessionsButton.disabled = !canResetSessions();
        prompt.readOnly = locked;
        provider.disabled = locked || accountBusy;
        mode.disabled = locked || Boolean(chat.comments.length);
        modelButton.disabled = locked;
        const modelName = models.find(entry => entry.model === model.value)?.name;
        const modelLabel = cloud ? modelName ?? (connected ? cloud.fallback : cloud.idle) : "Select provider";
        prompt.placeholder = chat.comments[0]?.amend ? "Optional instructions for the amendment" : mode.value === "edit" ? "Describe an edit or a new file." : "Ask a question.";
        mode.textContent = mode.value === "edit" ? "Edit" : "Ask";
        mode.setAttribute("aria-pressed", String(mode.value === "edit"));
        mode.setAttribute("aria-label", mode.value === "edit" ? "Edit mode" : "Ask mode");
        $("conversation-model-current").textContent = cloud && modelLabel !== cloud.name ? `${cloud.name} · ${modelLabel}` : modelLabel;
        updateRouteLabel();
        const destination = $("conversation-destination");
        destination.hidden = !switchingFrom();
        destination.textContent = destination.hidden ? "" :
            "Switching to " + cloud.name + ". Send a text-only question in Ask to preview what carries over.";
        modelButton.title = `Model settings · ${modelLabel}`;
        modelButton.setAttribute("aria-description", modelLabel);
        const choice = selectedModel();
        model.disabled = locked || accountBusy || !models.length;
        effort.disabled = locked || accountBusy || !choice?.efforts.length;
        fast.disabled = locked || accountBusy || !choice?.fast;
        $("document-review-open").disabled = locked || !cloud || !canSendCloud() || fixtureStatus !== null;
        send.disabled = locked || !provider.value || (cloud && !canSendCloud());
        send.hidden = Boolean(chat.running);
        const retry = $("conversation-cursor-retry");
        retry.hidden = !chat.cursorRetry || Boolean(chat.running) || !cloud?.retrySession;
        retry.disabled = locked || !canSendCloud();
        $("conversation-model-options").hidden = !cloud || !connected || !models.length;
        $("conversation-account").hidden = !cloud || fixtureStatus !== null;
        $("conversation-connect").disabled = locked || accountBusy;
        if (cloud) $("conversation-connect").textContent = connected ? cloud.reconnectLabel : cloud.connectLabel;
        $("opencode-public").hidden = !cloud?.publicAccess || connected;
        $("opencode-public").disabled = accountBusy || locked;
        $("conversation-disconnect").textContent = "Disconnect " + (cloud?.accountName ?? cloud?.name);
        $("conversation-disconnect").hidden = !connected || !cloud?.disconnectCommand;
        $("conversation-disconnect").disabled = locked || accountBusy;
        prompt.setAttribute("aria-label", cloud?.label ?? "Message");
        composer.setEditable(!locked);
        $("conversation-target-open").hidden = Boolean(chat.comments.length) ||
            (mode.value !== "edit" && fixtureStatus !== "editing");
        $("fixture-grants").hidden = !cloud?.supportsFixture || fixtureStatus !== "editing";
        $("conversation-target-open").disabled = locked;
        $("conversation-target-clear").disabled = locked;
        $("conversation-cancel").hidden = !chat.running;
        $("conversation-review").hidden = !chat.staged;
        $("conversation-review").textContent = chat.staged?.kind === "group" ? "Review changeset" : "Review proposal";
        $("conversation-review").disabled = locked;
        $("context-approve").disabled = busy;
        $("context-deny").disabled = busy;
        attachmentHooks.editable = () => !locked;
        renderTarget();
    }

    function switchingFrom() {
        const previous = chat.history.at(-1)?.provider ?? reviewProvider();
        return PROVIDERS[previous] && previous !== provider.value && PROVIDERS[provider.value] &&
            fixtureStatus === null ? previous : null;
    }

    async function confirmTransfer(args, source, current) {
        const preview = await invoke("preview_provider_transfer", args);
        const destination = PROVIDERS[args.request.provider];
        if (current !== generation || preview.destination !== args.request.provider) return null;
        $("transfer-title").textContent = "Switch from " + PROVIDERS[source].name + " to " + destination.name;
        $("transfer-details").textContent = destination.destination + " · " +
            (args.request.settings.model || destination.fallback) + ". " +
            (preview.context ? "Send just your question or include the context below." :
                "No eligible context is available from the original account. Only your question can be sent.");
        $("transfer-warning").textContent = preview.skipped_sources ?
            "Some saved sources have changed or are unavailable and were excluded." : "";
        $("transfer-preview").textContent = preview.context ?? args.request.prompt;
        $("transfer-confirm").hidden = !preview.context;
        transferDialog.returnValue = "cancel";
        const decision = await new Promise(resolve => {
            finishTransfer = resolve;
            transferDialog.showModal();
        });
        if (generation !== current) return null;
        if (decision !== "fresh" && !(decision === "confirm" && preview.context)) {
            await invoke("decline_provider_transfer", {scope:args.scope, chatId:args.chatId, token:preview.token});
            status("Switch cancelled. Nothing sent.");
            return null;
        }
        return {token:preview.token, include_context:decision === "confirm"};
    }

    function askDocument() {
        if (mode.value !== "ask" || !PROVIDERS[provider.value] || fixtureStatus !== null ||
            chat.id === null || switchingFrom() || chat.comments.length || composer.mentions().length || composer.selections().length) return null;
        const doc = getActiveDocument?.();
        return doc && !chat.removedDocuments.has(doc.path) ? doc : null;
    }

    function editSheet() {
        if (mode.value !== "edit" || target || fixtureStatus !== null || !PROVIDERS[provider.value] ||
            chat.comments.length || composer.mentions().length || composer.selections().length) return null;
        const doc = getActiveDocument?.();
        return doc && isSheet(doc.path) && !chat.removedDocuments.has(doc.path) ? doc : null;
    }

    function renderTarget() {
        const doc = askDocument() ?? editSheet();
        const editing = mode.value === "edit";
        const path = doc?.path ?? (editing || fixtureStatus === "editing" ? target : null);
        $("conversation-target").hidden = !path;
        if (!path) return;
        const warning = doc && !doc.base ? " · Save or resolve changes before sending" : "";
        $("conversation-target-name").textContent = `${editing ? "Editing" : "Reading"} ${labelForPath(path)}${warning}`;
        $("conversation-target-clear").textContent = editing ? "Clear edit target" : "Remove";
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
        const state = chat.running?.id === message.id ? (message.answer ? "Streaming" : "Waiting") : {
            interrupted: "Interrupted",
            cancelled: "Cancelled",
            stale: "Proposal unavailable",
            failed: "Failed",
        }[message.outcome] ?? "";
        const usage = message.usage;
        if (!usage) return state;
        const parts = [state];
        const count = value => Number.isSafeInteger(value) && value >= 0;
        const format = value => value.toLocaleString("en-US");
        if (count(usage.session)) parts.push(`${format(usage.session)} session tokens`);
        if (count(usage.last)) parts.push(`${format(usage.last)} tokens in last request`);
        if (count(usage.window) && usage.window > 0) {
            parts.push(count(usage.context)
                ? `Context ${format(usage.context)} / ${format(usage.window)} tokens`
                : `${format(usage.window)} token context window`);
        } else if (count(usage.context)) parts.push(`${format(usage.context)} context tokens`);
        return parts.filter(Boolean).join(" · ");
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

    let scrollRequest = null;
    function noteScroll(list) {
        const top = Number(list.scrollTop) || 0;
        if (!scrollRequest || scrollRequest.owner !== chat) {
            const request = {owner: chat, follow: followHistory(list), top};
            scrollRequest = request;
            requestAnimationFrame(() => {
                if (scrollRequest !== request) return;
                scrollRequest = null;
                if (request.owner !== chat || !request.follow || !chat.history.length) return;
                if ((Number(list.scrollTop) || 0) !== request.top) return;
                const height = Number(list.clientHeight) || 0;
                list.scrollTop = height ? Math.max(0, list.scrollHeight - height) : list.scrollHeight;
            });
            return;
        }
        if (top !== scrollRequest.top) scrollRequest.follow = false;
    }

    function copyAnswer(markdown) {
        const button = document.createElement("button");
        button.className = "icon-button copy-answer";
        button.type = "button";
        button.title = "Copy Markdown to clipboard";
        button.setAttribute("aria-label", button.title);
        button.append(icon("copy", 15));
        const feedback = document.createElement("span");
        feedback.setAttribute("role", "status");
        button.append(feedback);
        let timer;
        button.onclick = async () => {
            try {
                await invoke("copy_text", {text: markdown});
                feedback.textContent = "Copied";
            } catch {
                feedback.textContent = "Copy failed";
            }
            clearTimeout(timer);
            timer = setTimeout(() => { feedback.textContent = ""; }, 1800);
        };
        return button;
    }

    function paintHistoryRow(entry, message) {
        const reply = entry.children.item(1);
        const remaining = paintAnswer(reply, message, labelForPath, revealCitation);
        while (entry.children.length > 2) entry.children.item(2).remove();
        if (message.answer && chat.running?.id !== message.id) entry.append(copyAnswer(message.answer));
        if (remaining) entry.append(remaining);
        const status = historyStatus(message);
        if (status) {
            const summary = document.createElement("small");
            summary.className = "conversation-turn-status";
            summary.textContent = status;
            entry.append(summary);
        }
    }

    function historyRow(message) {
        const entry = document.createElement("li");
        entry.turnId = message.id;
        const text = document.createElement("p");
        text.className = "conversation-user-prompt";
        fillFormatted(text, message.prompt);
        entry.append(text, document.createElement("p"));
        paintHistoryRow(entry, message);
        return entry;
    }

    function renderHistory() {
        const list = $("conversation-history");
        if (chat.history.length) noteScroll(list);
        const hasReview = Boolean(reviewProvider());
        list.hidden = !chat.history.length && !hasReview;
        const live = chat.history.at(-1);
        const row = childAt(list.children, chat.history.length - 1);
        if (live && row?.turnId === live.id && list.children.length === chat.history.length + Number(hasReview)) {
            paintHistoryRow(row, live);
            return;
        }
        const rows = chat.history.map(historyRow);
        if (hasReview) rows.push(reviewEntry);
        list.replaceChildren(...rows);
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
    attachmentHooks.onFocus = value => {
        positionTooltip(value);
        renderTarget();
    };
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
                (["root", "folder", "reference", "markdown"].includes(entry.kind) || (pickerPurpose === "target" && entry.kind === "sheet")));
            $("mention-path").textContent = path ? labelForPath(path) : "Workspace roots";
            $("mention-up").hidden = !path;
            $("mention-folder").hidden = pickerPurpose === "target" || !path;
            $("mention-folder").disabled = !path;
            entries.replaceChildren(...rows.map(entry => {
                const child = path ? `${path}/${entry.name}` : entry.name;
                const isFolder = entry.kind === "root" || entry.kind === "folder";
                const editable = pickerPurpose === "target" && !isFolder && ["markdown","sheet"].includes(entry.kind);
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
                        picker.close();
                        renderTarget();
                        render();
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
        if (chat.id === null || busy || pending || chat.running) return;
        pickerPurpose = purpose;
        $("mention-heading").textContent = purpose === "target" ? "Choose a file to edit" : "Add a reference";
        directory = "";
        $("mention-up").hidden = $("mention-folder").hidden = true;
        picker.showModal();
        listFolder("");
    }
    $("conversation-target-open").onclick = () => openPicker("target");
    $("conversation-target-clear").onclick = () => {
        const doc = askDocument() ?? editSheet();
        if (doc) chat.removedDocuments.add(doc.path);
        clearTarget();
        render();
        prompt.focus();
    };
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

    function selectedModel() {
        return catalogDriver === provider.value ? models.find(entry => entry.model === model.value) : null;
    }

    function requestSettings() {
        const choice = selectedModel();
        return {
            model: choice?.model ?? null,
            effort: choice?.efforts.includes(effort.value) ? effort.value : null,
            fast: Boolean(choice?.fast && fast.checked),
        };
    }

    function updateEffort() {
        const choice = selectedModel();
        const defaults = choice?.default_effort;
        effort.replaceChildren(option("", defaults ? `Default (${defaults})` : "Default"),
            ...(choice?.efforts ?? []).map(value => option(value, value)));
        effort.value = "";
        fast.checked = false;
        $("conversation-effort-label").hidden = !choice?.efforts.length;
        $("conversation-fast-label").hidden = !choice?.fast;
    }

    function canSendCloud() {
        if (accountBusy) return false;
        const cloud = PROVIDERS[provider.value];
        if (fixtureStatus === null) return connected && !runtimeUnavailable && (!cloud?.requiresModel || Boolean(selectedModel()));
        if (!cloud?.supportsFixture) return false;
        if (fixtureStatus === "editing") {
            return mode.value === "ask" || Boolean(target);
        }
        return fixtureStatus && mode.value === "ask";
    }

    async function loadModels() {
        const current = generation;
        const driver = provider.value;
        const owner = chat;
        const token = ++catalogRequest;
        const valid = () => token === catalogRequest && current === generation && driver === provider.value && owner === chat;
        runtimeUnavailable = false;
        catalogDriver = driver;
        models = [];
        $("opencode-access").hidden = true;
        $("workspace-tool-route").hidden = true;
        catalogWorkspace = null;
        resolvedRoute = null;
        const cloud = PROVIDERS[provider.value];
        model.replaceChildren(option("", cloud?.fallback ?? "Offline"));
        model.value = "";
        updateEffort();
        if (!cloud || fixtureStatus !== null || !connected) return;
        try {
            const catalog = await invoke("provider_models", {driver});
            if (!valid()) return;
            models = declaredModels(catalog, driver);
            catalogWorkspace = catalog.capabilities?.driver === driver ? catalog.capabilities.workspace : null;
            updateRouteLabel();
            if (!models.length) {
                status(cloud.requiresModel ? "No OpenCode Zen models available. Reopen settings to retry." : "Model options unavailable. Using the provider default.");
                return;
            }
            if (cloud.publicAccess) {
                $("opencode-access").textContent = catalog.account_specific ? "Console connected" : "Public access";
                $("opencode-access").hidden = false;
            }
            model.replaceChildren(option("", cloud.fallback),
                ...models.map(entry => option(entry.model, entry.name)));
            const preferred = chat.controls?.provider === driver ? chat.controls.model : null;
            const fallback = models.find(entry => entry.model === cloud.preferredModel)?.model ?? models[0]?.model ?? "";
            // A missing saved Zen model must never silently select another paid model.
            const needsChoice = cloud.requiresModel && (preferred || catalog.account_specific);
            model.value = models.some(entry => entry.model === preferred) ? preferred : needsChoice ? "" : fallback;
            updateEffort();
            const chosen = models.find(entry => entry.model === model.value);
            const effortOptions = [...(effort.options ?? effort.children ?? [])];
            if (chosen && preferred === model.value) {
                if (effortOptions.some(entry => entry.value === chat.controls.effort)) {
                    effort.value = chat.controls.effort;
                }
                if (chosen.fast) fast.checked = Boolean(chat.controls.fast);
            }
            if (cloud.requiresModel && !chosen) status((preferred ? "Saved model unavailable. " : "") +
                "Choose a Zen model before sending. Usage may incur charges.");
            else if (preferred && preferred !== model.value) status("Saved model unavailable. Selected " + chosen.name + ".");
            else if (chosen && preferred === model.value &&
                ((chat.controls.effort && effort.value !== chat.controls.effort) || (chat.controls.fast && !fast.checked))) {
                status("This model no longer lists all saved options. Unsupported effort or fast settings were cleared.");
            } else if (!catalog.account_specific) status(cloud.catalogNotice);
            else if (cloud.requiresModel) status("OpenCode Console connected. Usage may incur charges.");
        } catch (error) {
            if (!valid()) return;
            if (typeof error?.runtime_unavailable === "string") {
                runtimeUnavailable = true;
                status(cloud.name + " cannot start on this machine. " + error.runtime_unavailable);
            } else {
                status((cloud.requiresModel ? "OpenCode models unavailable. " :
                    "Model options unavailable. Using the provider default. ") + String(error));
            }
        }
    }

    model.onchange = () => {
        updateEffort();
        render();
        persistSettings();
    };
    effort.onchange = () => persistSettings();
    fast.onchange = () => persistSettings();
    mode.onclick = () => {
        mode.value = mode.value === "edit" ? "ask" : "edit";
        mode.onchange();
    };
    mode.onchange = () => {
        if (mode.value !== "edit") {
            if (fixtureStatus !== "editing") clearTarget();
        }
        prompt.placeholder = mode.value === "edit" ? "Describe an edit or a new file." : "Ask a question.";
        renderTarget();
        render();
        persistSettings();
    };
    settings.addEventListener("toggle", event => {
        if (event.newState === "open" && !accountBusy && !busy && PROVIDERS[provider.value] &&
            (catalogDriver !== provider.value || (connected && !models.length))) provider.onchange();
    });
    let providerRequest = 0;
    provider.onchange = async event => {
        const current = generation;
        const token = ++providerRequest;
        const valid = () => token === providerRequest && current === generation;
        status("");
        const cloud = PROVIDERS[provider.value];
        if (!cloud) {
            connected = false;
            accountBusy = false;
            catalogDriver = null;
            catalogWorkspace = null;
            resolvedRoute = null;
            models = [];
            updateEffort();
            if (event) persistSettings();
            render();
            return;
        }
        render();
        accountBusy = true;
        render();
        try {
            const fixture = await invoke("native_fixture_status");
            if (!valid()) return;
            fixtureStatus = fixture;
            connected = false;
            if (fixtureStatus === null) {
                const available = await invoke(cloud.connectedCommand);
                if (!valid()) return;
                connected = available;
            } else if (!fixtureStatus) {
                status("This workspace is unavailable in native session fixture mode.");
            }
            await loadModels();
        } catch (error) {
            if (valid()) {
                connected = false;
                status(String(error));
            }
        } finally {
            if (valid()) {
                accountBusy = false;
                render();
                if (PROVIDERS[provider.value]) persistSettings();
            }
        }
    };

    function controlsFrom(settings = {}) {
        return {
            provider: PROVIDERS[settings.provider] ? settings.provider : "",
            mode: settings.mode === "edit" ? "edit" : "ask",
            model: settings.model || "",
            effort: settings.effort || "",
            fast: Boolean(settings.fast),
            target: settings.target ?? null,
        };
    }

    function currentSettings() {
        const selected = requestSettings();
        return {
            provider: PROVIDERS[provider.value] ? provider.value : "",
            mode: mode.value === "edit" ? "edit" : "ask",
            model: selected.model ?? "",
            effort: selected.effort ?? "",
            fast: selected.fast,
        };
    }

    let settingsWrite = 0;
    function persistSettings() {
        if (chat.id === null || !chat.preferencesLoaded) return;
        chat.preferencesDirty = true;
        chat.controls = {...currentSettings(), target: chat.controls?.target ?? target};
        const settings = currentSettings();
        const id = chat.id;
        const current = generation;
        const token = ++settingsWrite;
        Promise.resolve(invoke("save_chat_settings", {scope, chatId: id, settings})).catch(error => {
            if (token === settingsWrite && current === generation && chats.get(id) === chat) status(String(error));
        });
    }

    const login = $("opencode-login");
    let challenge = null;
    async function cancelLogin() {
        const id = challenge;
        if (id === null) return;
        challenge = null;
        $("opencode-login-code").textContent = "";
        if (login.open) login.close();
        await invoke("cancel_opencode_login", {id});
    }
    $("opencode-login-cancel").onclick = cancelLogin;
    login.addEventListener("cancel", event => {
        event.preventDefault();
        cancelLogin();
    });

    async function consoleLogin(current) {
        const {id, code} = await invoke("connect_opencode");
        if (current !== generation) {
            await invoke("cancel_opencode_login", {id});
            return false;
        }
        challenge = id;
        $("opencode-login-code").textContent = code;
        login.showModal();
        try {
            while (current === generation && challenge === id) {
                if (await invoke("poll_opencode_login", {id})) {
                    challenge = null;
                    $("opencode-login-code").textContent = "";
                    if (login.open) login.close();
                    return true;
                }
            }
        } catch (error) {
            if (challenge === id) throw error;
        } finally {
            if (challenge === id) await cancelLogin();
        }
        return false;
    }

    async function manageAccount(connect, usePublic = false) {
        const cloud = PROVIDERS[provider.value];
        if (!cloud || fixtureStatus !== null || chat.id === null || busy || pending || chat.running || accountBusy) return;
        if (usePublic && (!cloud?.publicAccess || connected)) return;
        const current = generation;
        accountBusy = true;
        if (connect && !usePublic) status(cloud.signingIn);
        render();
        try {
            if (usePublic) await invoke("use_public_opencode");
            else if (connect && cloud.publicAccess) {
                if (!await consoleLogin(current)) {
                    if (current === generation) status("OpenCode sign-in cancelled.");
                    return;
                }
            } else await invoke(connect ? cloud.connectCommand : cloud.disconnectCommand);
            if (current !== generation) return;
            connected = connect;
            status(usePublic ? cloud.catalogNotice : connect ? cloud.connectedStatus : cloud.disconnectedStatus);
            await loadModels();
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                accountBusy = false;
                render();
            }
        }
    }

    $("opencode-public").onclick = () => manageAccount(true, true);
    $("conversation-connect").onclick = () => manageAccount(true);
    $("conversation-disconnect").onclick = () => manageAccount(false);

    async function revokeFixtureAccess(grant) {
        if (fixtureStatus !== "editing" || chat.id === null) return;
        const owner = chat;
        const workspaceScope = scope;
        try {
            await invoke("revoke_native_fixture_access", {scope, chatId: owner.id, grant});
            if (scope === workspaceScope && chat === owner) {
                status("Document access revoked. Prepare a new turn to grant access again.");
            }
        } catch (error) {
            if (scope === workspaceScope && chat === owner) status(String(error));
        }
    }

    $("fixture-revoke-session").onclick = () => revokeFixtureAccess("session");
    $("fixture-revoke-workspace").onclick = () => revokeFixtureAccess("workspace");
    fixtureScope.onchange = () => {
        fixtureRetain.disabled = fixtureScope.value === "reuse";
        fixtureRetain.checked = fixtureRetain.disabled && Boolean(pending?.fixtureAccess?.retained);
    };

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
        if (chat.id === null || busy || pending || chat.running || composer.isChoosing()) return;
        const cloud = PROVIDERS[provider.value];
        if (!provider.value || (cloud && !canSendCloud())) return;
        const modeValue = mode.value;
        const source = switchingFrom();
        const amendment = chat.comments[0]?.amend;
        if (amendment && (composer.selections().length || confirmSelection?.(chat.comments[0]))) {
            return status("Save the document, remove other passages and reopen the review.");
        }
        if (chat.comments.length && (modeValue !== (amendment ? "edit" : "ask") || composer.mentions().length ||
            chat.comments.some(c => c.provider !== provider.value))) {
            return status("Use the original provider and attachment mode without file mentions.");
        }
        const doc = askDocument();
        if (doc && !doc.base) {
            renderTarget();
            status("Save or reopen the active document, or remove it from Ask before sending.");
            return;
        }
        if (!doc && modeValue === "ask" && cloud && fixtureStatus === null && composer.mentions().length) {
            const active = getActiveDocument?.();
            if (active && !active.base && composer.mentions().some(item => item.path === active.path)) {
                status("Save or reopen the active document, or remove its file mention before sending.");
                return;
            }
        }
        const attachments = composer.selections();
        for (const attached of attachments) {
            const stale = attached.stale || confirmSelection?.(attached);
            if (stale) {
                composer.markSelectionStale(attached.id);
                status(typeof stale === "string" ? stale : "The attached selection is stale. Remove it or reattach it from the saved file.");
                return;
            }
        }
        let selection = doc && isSheet(doc.path) ? {path: doc.path, base: doc.base} : null;
        if (modeValue === "ask" && fixtureStatus === "editing" && target) {
            selection = getEditTarget(target);
            if (!selection) {
                status("Save the selected document before requesting context.");
                return;
            }
        }
        if (modeValue === "edit" && !amendment) {
            if (!target && attachments.length > 1) {
                status("Choose one file to edit when attaching several passages.");
                return;
            }
            const [attached] = attachments;
            const editPath = target || attached?.path || editSheet()?.path;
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
            const request = {
                ...composer.requestContent(), selection, mentions: [], provider: provider.value, mode: modeValue,
                folder: modeValue === "edit" && !selection && !amendment ? getFolder() : null,
                settings: cloud ? requestSettings() : {},
            };
            if (amendment && !request.prompt.trim()) {
                request.prompt = "Revise each selected clause to address its review finding. Follow any attached comments and preserve the document’s terminology and style.";
            }
            if (chat.comments.length) request.review = chat.comments.map(({review_id, finding_id, comment, base}) =>
                ({review_id, finding_id, comment, base}));
            if (doc && !isSheet(doc.path)) request.inline.push({kind: "active_document", path: doc.path, base: doc.base});
            const args = {scope, chatId: chat.id, request};
            if (fixtureStatus === null) {
                let message;
                try {
                    if (source && modeValue === "ask" && !request.inline.length && !request.review) {
                        args.transfer = await confirmTransfer(args, source, current);
                        if (!args.transfer || current !== generation) return;
                    }
                    message = await invoke("send_workspace_turn", args);
                } catch (error) {
                    if (current === generation) status(`Offish could not prepare the turn. ${error}`);
                    return;
                }
                if (current !== generation) return;
                updateRouteLabel(message.workspace_route);
                startMessage(message, modeValue === "edit" ? selection?.path : undefined, doc);
                return;
            }
            const prepared = await invoke("prepare_agent_turn", args);
            if (current !== generation) return;
            pending = {id: prepared.id, editPath: prepared.mode === "edit" ? prepared.selection?.path : undefined,
                fixtureAccess: prepared.fixture_access};
            $("fixture-access").hidden = !prepared.fixture_access;
            if (prepared.fixture_access) {
                const {scope: existingScope} = prepared.fixture_access;
                const reusable = existingScope !== "turn";
                fixtureScope.options[0].disabled = !reusable;
                fixtureScope.options[0].textContent = reusable ? `Use existing ${existingScope} access` : "Use existing access";
                fixtureScope.value = reusable ? "reuse" : "turn";
                fixtureScope.onchange();
            }
            const preparedCloud = PROVIDERS[prepared.provider];
            $("context-intro").textContent = "The native session fixture uses the synthetic context shown here.";
            const task = [prepared.mode === "edit" ? "Edit" : "Ask"];
            if (preparedCloud) {
                const settings = prepared.settings;
                task.push(models.find(entry => entry.model === settings?.model)?.name ??
                    settings?.model ?? preparedCloud.fallback);
                if (settings?.effort) task.push(`Effort ${settings.effort}`);
                if (settings?.fast) task.push("Fast mode");
            }
            $("context-task").textContent = task.join(" · ");
            const items = $("context-items");
            items.replaceChildren();
            appendExcerpt(items, "Message", prepared.prompt);
            for (const [index, turn] of (prepared.followup ?? []).entries()) {
                appendExcerpt(items, `Earlier message ${index + 1} in this chat`, turn.prompt);
                appendExcerpt(items, `Earlier answer ${index + 1} in this chat`, turn.answer);
            }
            if (prepared.selection) {
                const label = isSheet(prepared.selection.path) ? "Worksheet overview" : prepared.selection.whole ?
                    (prepared.mode === "edit" ? "Document body" : "Whole document") : "Selection";
                appendExcerpt(items, `${label} in ${labelForPath(prepared.selection.path)}`, prepared.selection.text);
            }
            if (prepared.creation_folder) {
                appendExcerpt(items, "Default folder for new files", prepared.creation_folder.label);
            }
            for (const file of prepared.files) appendExcerpt(items, file.label || labelForPath(file.path), file.text);
            $("context-limit").hidden = !prepared.limited;
            $("context-continuity").hidden = prepared.continuity !== "new_session";
            status("");
            context.showModal();
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
                if (chat.running) $("conversation-cancel").focus();
            }
        }
    };

    $("conversation-cursor-retry").onclick = () => {
        if ($("conversation-cursor-retry").disabled || $("conversation-cursor-retry").hidden) return;
        const content = composer.requestContent();
        if (chat.comments.length || content.prompt.trim() || content.inline.length) {
            status("Clear your draft before retrying the previous message.");
            return;
        }
        const retry = chat.cursorRetry;
        composer.restoreDraft(retry.draft);
        chat.comments = retry.comments;
        paintComments();
        mode.value = retry.mode;
        target = retry.target;
        renderTarget();
        const doc = askDocument();
        if (retry.doc?.path !== doc?.path || retry.doc?.base !== doc?.base) {
            status("The active document changed. Check the restored message and its context before sending.");
            prompt.focus();
            return;
        }
        return form.onsubmit({preventDefault() {}});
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
            await invoke("cancel_agent_turn", {scope, chatId: chat.id, id});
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

    function schedulePoll(owner, message, workspaceScope = scope) {
        const current = () => scope === workspaceScope && chats.get(owner.id) === owner && owner.running === message;
        setTimeout(async () => {
            if (!current()) return;
            try {
                const update = await invoke("poll_agent_turn", {scope: workspaceScope, chatId: owner.id, id: message.id});
                if (!current()) return;
                if (update.type === "waiting" || update.type === "delta") {
                    if (update.type === "delta") {
                        message.answer += update.text;
                        if (update.activity) {
                            owner.status = update.activity;
                            if (owner === chat) status(update.activity);
                        }
                        if (update.usage) message.usage = update.usage;
                        if (owner === chat) renderHistory();
                    }
                    schedulePoll(owner, message, workspaceScope);
                    return;
                }
                owner.running = null;
                if (update.type !== "failed") owner.cursorRetry = null;
                if (update.message) owner.history[owner.history.indexOf(message)] = update.message;
                if (update.type === "done") {
                    const tab = catalog.chats.find(entry => entry.id === owner.id);
                    if (tab && update.title) {
                        tab.title = update.title;
                        renderChats();
                    }
                    owner.staged = update.staged;
                    owner.status = owner.staged ? "Proposal ready." :
                        update.message.outcome === "complete" ? "Answer ready." :
                        "No change proposal was available. Check the reply or try again.";
                } else {
                    if (!update.message) message.outcome = "interrupted";
                    owner.status = update.type === "failed"
                        ? (owner.cursorRetry ? `${update.error} Nothing was sent again. Retry starts a new provider session.` : update.error)
                        : "The turn was interrupted.";
                }
                if (owner !== chat) {
                    render();
                    return;
                }
                const wasFocused = document.activeElement === $("conversation-cancel");
                status(owner.status);
                renderHistory();
                render();
                if (owner.staged && !busy) await showStaged();
                if (wasFocused && owner === chat) (owner.staged ? $("conversation-review") : prompt).focus();
            } catch (error) {
                if (!current()) return;
                owner.running = null;
                owner.cursorRetry = null;
                message.outcome = "interrupted";
                invoke("cancel_agent_turn", {scope: workspaceScope, chatId: owner.id, id: message.id}).catch(() => {});
                owner.status = String(error);
                if (owner !== chat) {
                    render();
                    return;
                }
                status(owner.status);
                renderHistory();
                render();
                prompt.focus();
            }
        }, POLL_DELAY);
    }

    function startMessage(message, editPath, doc = null) {
        if (editPath) onEditApproved(editPath);
        chat.running = message;
        chat.cursorRetry = message.provider === "cursor" ? {
            draft: composer.saveDraft(), comments:chat.comments, mode: mode.value, target, doc,
        } : null;
        chat.staged = null;
        chat.history = [...chat.history, message].slice(-HISTORY_LIMIT);
        if (chat.history.length === 1) {
            const entry = catalog.chats.find(entry => entry.id === chat.id);
            if (entry && message.prompt) {
                const chars = Array.from(message.prompt.trim().replace(/\s+/g, " "));
                entry.title = chars.slice(0, 32).join("") + (chars.length > 32 ? "…" : "");
                renderChats();
            }
        }
        chat.comments = [];
        paintComments();
        prompt.value = "";
        clearTarget();
        status(`Waiting for ${providerName(message.provider)}…`);
        renderHistory();
        schedulePoll(chat, message);
    }

    $("context-approve").onclick = async () => {
        if (!pending || busy) return;
        const current = generation;
        const {id, editPath, fixtureAccess} = pending;
        busy = true;
        render();
        try {
            const args = {scope, chatId: chat.id, id};
            if (fixtureAccess) args.fixtureAccess = {scope: fixtureScope.value,
                retain: !fixtureRetain.disabled && fixtureRetain.checked};
            const message = await invoke("approve_agent_turn", args);
            if (current !== generation) return;
            startMessage(message, editPath);
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                pending = null;
                busy = false;
                context.close();
                render();
                (chat.running ? $("conversation-cancel") : prompt).focus();
            }
        }
    };

    $("conversation-cancel").onclick = async () => {
        if (!chat.running) return;
        const message = chat.running;
        const current = generation;
        chat.running = null;
        chat.cursorRetry = null;
        busy = true;
        render();
        try {
            const result = await invoke("cancel_agent_turn", {scope, chatId: chat.id, id: message.id});
            if (current !== generation) return;
            if (result) chat.history[chat.history.indexOf(message)] = result;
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
        const proposal = chat.staged;
        const current = generation;
        if (!proposal || busy) return;
        busy = true;
        render();
        try {
            await reviewProposal({...proposal, chatId: chat.id});
            if (current === generation) {
                chat.staged = null;
                status(proposal.kind === "edit" ? "Proposal opened in the editor." : "");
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

    function newChat(id) {
        return {id, comments:[], removedDocuments: new Set(), history: [], running: null, cursorRetry: null, staged: null, status: "", loaded: false,
            draft: null, controls: null, preferencesLoaded: false, preferencesDirty: false};
    }

    function chatButton(label, text, action) {
        const button = document.createElement("button");
        button.type = "button";
        button.textContent = text;
        button.setAttribute("aria-label", label);
        button.onclick = action;
        return button;
    }

    function renderChats() {
        const open = catalog.chats.filter(entry => entry.open);
        tabs.replaceChildren(...open.map((entry, index) => {
            const item = document.createElement("div");
            item.className = entry.id === catalog.active ? "tab active" : "tab";
            const tab = chatButton(entry.title, entry.title, () => changeChat("open", entry.id));
            tab.className = "tab-title";
            tab.id = `chat-tab-${entry.id}`;
            tab.title = entry.title;
            tab.setAttribute("role", "tab");
            tab.setAttribute("aria-controls", "chat-panel");
            tab.setAttribute("aria-selected", String(entry.id === catalog.active));
            tab.tabIndex = entry.id === catalog.active ? 0 : -1;
            tab.onkeydown = event => {
                if (event.altKey || event.ctrlKey || event.metaKey || event.isComposing) return;
                const keys = ["ArrowLeft", "ArrowRight", "Home", "End", "Delete"];
                if (!keys.includes(event.key)) return;
                event.preventDefault();
                if (event.key === "Delete") {
                    changeChat("close", entry.id);
                    return;
                }
                const destination = event.key === "Home" ? 0 : event.key === "End" ? open.length - 1 :
                    (index + (event.key === "ArrowRight" ? 1 : -1) + open.length) % open.length;
                changeChat("open", open[destination].id);
            };
            const close = chatButton(`Close chat ${entry.title}`, "", () => changeChat("close", entry.id));
            close.className = "tab-close";
            close.title = `Close chat ${entry.title}`;
            close.append(icon("x"));
            close.tabIndex = -1;
            item.append(tab, close);
            return item;
        }));
        $("chat-library-list").replaceChildren(...catalog.chats.map(entry => {
            const item = document.createElement("li");
            const open = chatButton(`${entry.open ? "Open" : "Reopen"} chat ${entry.title}`, entry.title, () => {
                library.hidePopover();
                changeChat("open", entry.id);
            });
            open.title = entry.title;
            item.append(open, chatButton(`Delete chat ${entry.title}`, "Delete", () => {
                if (busy || pending || accountBusy) return;
                library.hidePopover();
                confirmHistoryDeletion(entry);
            }));
            return item;
        }));
        $("chat-library-empty").hidden = catalog.chats.length !== 0;
    }

    function saveActiveChat() {
        if (chats.get(chat.id) !== chat) return;
        chat.draft = composer.saveDraft();
        chat.controls = {
            ...currentSettings(), provider: provider.value,
            target,
        };
        chat.scrollTop = $("conversation-history").scrollTop || 0;
    }

    function mountChat(next) {
        if (chat === next) return;
        saveActiveChat();
        chat = next;
        settings.hidePopover();
        const controls = chat.controls;
        provider.value = controls?.provider ?? "";
        mode.value = controls?.mode === "edit" ? "edit" : "ask";
        model.value = controls?.model ?? "";
        updateEffort();
        const choice = selectedModel();
        effort.value = choice?.efforts.includes(controls?.effort) ? controls.effort : "";
        fast.checked = Boolean(choice?.fast && controls?.fast);
        target = controls?.target ?? null;
        composer.restoreDraft(chat.draft);
        paintComments();
        const transcript = $("conversation-history");
        transcript.replaceChildren();
        renderHistory();
        transcript.scrollTop = chat.scrollTop ?? 0;
        status(chat.status);
        renderTarget();
        render();
    }

    async function applyCatalog(next, current) {
        catalog = next;
        if (next.active !== null && !chats.has(next.active)) chats.set(next.active, newChat(next.active));
        mountChat(chats.get(next.active) ?? newChat(null));
        renderChats();
        if (chat.id === null) return;
        if (chat.loaded) {
            if ((catalogDriver ?? "") !== provider.value) await provider.onchange();
            return;
        }
        const stored = await invoke("conversation_history", {scope, chatId: chat.id});
        if (current !== generation) return;
        chat.history = stored;
        chat.loaded = true;
        if (!chat.preferencesLoaded) {
            let saved = {};
            try {
                saved = await invoke("chat_settings", {scope, chatId: chat.id}) ?? {};
            } catch (error) {
                if (current === generation) status(String(error));
            }
            if (current !== generation || chats.get(chat.id) !== chat) return;
            if (!chat.preferencesDirty) {
                const applied = controlsFrom({...saved, target: chat.controls?.target ?? null});
                chat.controls = applied;
            }
            chat.preferencesLoaded = true;
            if (chat.preferencesDirty) persistSettings();
            else if (chats.get(chat.id) === chat) {
                const applied = chat.controls;
                provider.value = applied.provider;
                mode.value = applied.mode;
                target = applied.target;
                const needsModels = Boolean(applied.provider || catalogDriver);
                if (needsModels) await provider.onchange();
                else {
                    renderTarget();
                    render();
                }
            }
        }
        renderHistory();
        const transcript = $("conversation-history");
        transcript.scrollTop = Number(transcript.scrollHeight) || 0;
    }

    function focusActiveTab() {
        const tab = chat.id === null ? null : $(`chat-tab-${chat.id}`);
        (tab ?? $("chat-empty-new")).focus();
        tab?.scrollIntoView?.({block: "nearest", inline: "nearest"});
    }

    async function changeChat(action, id = null) {
        if (scope === undefined || busy || pending || accountBusy || document.querySelector?.("dialog[open]")) return;
        if (action === "open" && chat.id === id && chat.loaded) {
            focusActiveTab();
            return;
        }
        const current = generation;
        busy = true;
        render();
        let changed = false;
        try {
            const next = await invoke("change_chat", {scope, chatId: id, action});
            if (current !== generation) return;
            if (action === "delete") chats.delete(id);
            await applyCatalog(next, current);
            changed = true;
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
                if (changed) {
                    if (action === "new") prompt.focus();
                    else if (typeof action === "string") focusActiveTab();
                }
            }
        }
    }

    $("chat-new").onclick = () => changeChat("new");
    $("chat-empty-new").onclick = () => changeChat("new");
    function canResetSessions() {
        return scope !== undefined && catalog.chats.length !== 0 && !busy && !pending &&
            !accountBusy && ![...chats.values()].some(entry => entry.running);
    }

    resetSessionsButton.onclick = () => {
        if (!canResetSessions()) return;
        library.hidePopover();
        resetSessionsDialog.returnValue = "cancel";
        resetSessionsDialog.showModal();
    };

    resetSessionsDialog.addEventListener("close", async () => {
        if (resetSessionsDialog.returnValue !== "reset" || !canResetSessions()) return;
        const current = generation;
        busy = true;
        render();
        try {
            await invoke("rollback_provider_sessions", {scope});
            if (current !== generation) return;
            for (const entry of chats.values()) entry.cursorRetry = null;
            status("Provider sessions reset.");
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
                historyButton.focus();
            }
        }
    });

    $("conversation-reset-open").onclick = () => {
        library.hidePopover();
        resetDialog.returnValue = "";
        resetDialog.showModal();
    };
    resetDialog.addEventListener("close", async () => {
        if (resetDialog.returnValue !== "clear" || chat.id === null || busy || pending || chat.running) return;
        const owner = chat;
        const current = generation;
        busy = true;
        render();
        try {
            const next = await invoke("clear_conversation", {scope, chatId: owner.id});
            if (current !== generation) return;
            owner.history = [];
            owner.comments = [];
            paintComments();
            owner.staged = owner.cursorRetry = null;
            owner.status = "";
            await applyCatalog(next, current);
            renderHistory();
            status("Chat cleared.");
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
    library.addEventListener("beforetoggle", event => {
        if (event.newState !== "open" || !composer.contentDOM()) return;
        const box = historyButton.getBoundingClientRect();
        library.style.right = `${Math.max(4, window.innerWidth - box.right)}px`;
        library.style.top = `${box.bottom + 4}px`;
        library.style.maxHeight = `${Math.max(0, window.innerHeight - box.bottom - 8)}px`;
    });

    function confirmHistoryDeletion(entry) {
        deletion = {id: entry.id, generation};
        $("conversation-delete-title").textContent = `Delete chat “${entry.title}”?`;
        confirmDelete.returnValue = "cancel";
        confirmDelete.showModal();
    }

    confirmDelete.addEventListener("close", async () => {
        const requested = deletion;
        deletion = null;
        if (requested && confirmDelete.returnValue === "delete" && requested.generation === generation) {
            await changeChat("delete", requested.id);
        }
    });

    async function reset(enabled, workspaceId) {
        if (challenge !== null) await cancelLogin();
        resetReview();
        const current = ++generation;
        listing++;
        scope = undefined;
        catalog = {active: null, chats: []};
        chats.clear();
        pending = null;
        accountBusy = false;
        connected = false;
        fixtureStatus = null;
        models = [];
        catalogDriver = null;
        model.replaceChildren(option("", "Pilot default"));
        deletion = null;
        busy = Boolean(enabled);
        settings.hidePopover();
        library.hidePopover();
        for (const dialog of [picker, context, transferDialog, confirmDelete, resetDialog, resetSessionsDialog]) {
            if (dialog.open) dialog.close();
        }
        $("context-items").replaceChildren();
        mountChat(newChat(null));
        renderChats();
        if (!enabled) return;
        try {
            const next = await invoke("list_chats", {workspaceId});
            if (current !== generation) return;
            scope = next.scope;
            await applyCatalog(next, current);
        } catch (error) {
            if (current === generation) status(String(error));
        } finally {
            if (current === generation) {
                busy = false;
                render();
            }
        }
    }

    reset.refreshDocument = renderTarget;
    reset.activeChatId = () => chat.id;
    reset.getPdfCorrectionState = () => {
        const selectedId = model.value || PROVIDERS.codex.preferredModel;
        const choice = models.find(entry => entry.model === selectedId) ?? null;
        return {
            provider: provider.value,
            connected,
            fixture: fixtureStatus !== null,
            activeChat: chat.id !== null,
            busy: Boolean(busy || pending || chat.running || accountBusy),
            modelId: model.value || null,
            modelName: choice?.name || model.value || PROVIDERS.codex.fallback,
            destination: PROVIDERS.codex.destination,
            modelsLoaded: models.length > 0,
            imageSupported: Boolean(choice?.image_input),
        };
    };

    reset.ensureCodexModels = async () => {
        if (provider.value !== "codex" || !connected || fixtureStatus !== null || models.length > 0 || accountBusy) {
            return;
        }
        await loadModels();
        render();
    };

    reset.requestPdfCorrection = async ({path, base, page, sourcePath, sourceSha256, prompt: instruction}) => {
        const text = String(instruction ?? "").trim();
        if (!text) throw new Error("Enter a correction instruction.");
        if (!path || !base || !Number.isInteger(page) || page < 1 || !sourcePath ||
            !/^[0-9a-f]{64}$/.test(sourceSha256 ?? "")) throw new Error("Render the selected PDF page before sending.");
        if (chat.id === null || scope === undefined) throw new Error("Open a chat first.");
        if (busy || pending || chat.running || accountBusy) {
            throw new Error("Finish or cancel the active turn first.");
        }
        if (provider.value !== "codex") {
            throw new Error("Select Codex in the chat pane to request a PDF page correction.");
        }
        if (fixtureStatus !== null) {
            throw new Error("Reviewed PDF page correction is unavailable in synthetic fixture mode.");
        }
        if (!connected) {
            throw new Error("Connect your ChatGPT account in the chat pane first.");
        }
        const current = generation;
        busy = true;
        status("Rendering PDF page and contacting Codex…");
        render();
        try {
            const request = {
                provider: "codex",
                mode: "edit",
                prompt: text,
                selection: null,
                folder: null,
                mentions: [],
                inline: [],
                settings: requestSettings(),
                pdf_correction: {path, base, page, source_path: sourcePath, source_sha256: sourceSha256},
            };
            const message = await invoke("send_workspace_turn", {scope, chatId: chat.id, request});
            if (current !== generation) return;
            updateRouteLabel(message.workspace_route);
            startMessage(message, path);
        } catch (error) {
            if (current === generation) status(String(error));
            throw error;
        } finally {
            if (current === generation) {
                busy = false;
                render();
                if (chat.running) $("conversation-cancel").focus();
            }
        }
    };

    return reset;
}
