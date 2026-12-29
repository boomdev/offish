import {isolateHistory} from "@codemirror/commands";
import {syntaxTree} from "@codemirror/language";
import {
    formatCursor, formatSelection, headingChanges, linkAt, linkChanges, listChanges, selectionFormat,
    selectionHeading, selectionList, tableInsertion, unlinkChanges,
} from "./markdown-format.mjs";
import {commentChange, commentGroupsIn, editCommentChange, resolveReviewRange, reviewGroupsAt} from "./markdown-review.mjs";
import {icon} from "./icons.mjs";
import {highlightWorkspaceOption, workspaceOption} from "./workspace-options.mjs";

function button(label, run, symbol) {
    const control = document.createElement("button");
    control.type = "button";
    control.onclick = run;
    if (symbol) {
        control.title = control.ariaLabel = label;
        const glyph = typeof symbol === "string" ? document.createElement("span") : symbol;
        if (typeof symbol === "string") glyph.textContent = symbol;
        glyph.setAttribute("aria-hidden", "true");
        control.append(glyph);
    } else {
        control.textContent = label;
    }
    return control;
}

export function markdownControls({toolbar, review, popup, current, parser, status, findDocuments, documentLink, openLink, author, pendingRanges, resolveAI}) {
    let form, reviewState, clickedPosition, showSelectedComment, dismissed;
    const available = ({view, item}) => view && item?.markdownReview && (!item.review || item.pendingAI) && !item.reviewBusy;
    const editable = context => available(context) && !context.view.state.readOnly;
    const reviewRanges = ({view, item}) => item.pendingAI ? pendingRanges(item, view.state) : view.state.field(item.markdownReview.field);
    let parsedDoc, tree;
    const syntax = state => {
        if (parsedDoc !== state.doc) {
            parsedDoc = state.doc;
            tree = parser.parse(parsedDoc.toString());
        }
        return tree;
    };
    const chat = toolbar.querySelector("#add-to-chat");
    const formatting = toolbar.querySelector(".markdown-formatting");
    const linkButton = button("Add link", () => open("link"), icon("chain"));
    linkButton.className = "markdown-link-action";
    const openLinkButton = button("Open link", () => {
        const {view, item} = current();
        if (!view) return;
        const link = linkAt(syntax(view.state), view.state, view.state.selection.main);
        if (link?.destination) openLink(item, link.destination);
    }, "↗");
    openLinkButton.className = "markdown-link-action";
    openLinkButton.hidden = true;
    const headingButton = button("Heading", () => open("heading"), "H");
    headingButton.setAttribute("aria-haspopup", "dialog");
    linkButton.setAttribute("aria-haspopup", "dialog");
    const listButtons = [
        ["bullet", button("Bulleted list", () => formatList("bullet"), "• ☰")],
        ["number", button("Numbered list", () => formatList("number"), "1 ☰")],
    ];
    const inlineButtons = [
        ["bold", "Bold", "𝐁", "B"],
        ["italic", "Italic", "𝐼", "I"],
        ["underline", "Underline", "U̲", "U"],
        ["strike", "Strikethrough", "S̶"],
        ["code", "Inline code", "</>"],
    ].map(([kind, label, symbol, shortcut]) => {
        const control = button(label, () => format(kind), symbol);
        control.setAttribute("aria-pressed", "false");
        if (shortcut) {
            control.setAttribute("aria-keyshortcuts", `Control+${shortcut}`);
            control.title = `${label} (Ctrl+${shortcut})`;
        }
        return [kind, control];
    });
    const commentButton = button("Add comment", commentSelection, icon("comment"));
    commentButton.setAttribute("aria-haspopup", "dialog");
    formatting.append(
        headingButton,
        ...inlineButtons.map(([, control]) => control),
        linkButton, openLinkButton, ...listButtons.map(([, control]) => control), commentButton,
    );
    toolbar.onmousedown = event => {
        if (event.target.closest("button")) event.preventDefault();
    };

    function apply(view, changes, userEvent = "input.format", anchor) {
        const edits = view.state.changes(changes);
        const selection = anchor == null ? undefined : {anchor: edits.mapPos(anchor, 1)};
        view.dispatch({changes: edits, selection, userEvent, annotations: isolateHistory.of("full")});
        view.focus();
    }

    function format(kind) {
        const context = current();
        if (!editable(context) || context.view.composing) return false;
        const {view} = context;
        const tree = syntax(view.state);
        const changes = formatSelection(view.state, tree, kind);
        if (changes.length) apply(view, changes);
        else {
            const insertion = formatCursor(view.state, tree, kind);
            if (insertion) {
                view.dispatch({...insertion, userEvent: "input.format", annotations: isolateHistory.of("full")});
                view.focus();
            }
        }
        return true;
    }

    function formatList(kind) {
        const context = current();
        if (!editable(context)) return;
        const {view} = context;
        apply(view, listChanges(view.state, syntax(view.state), kind));
    }

    function addDocumentPicker(actions, text, url, item) {
        const picker = document.createElement("section");
        picker.className = "markdown-document-picker";
        picker.hidden = true;
        const label = document.createElement("label");
        label.textContent = "Find a workspace document";
        const query = document.createElement("input");
        query.type = "search";
        query.autocomplete = "off";
        query.setAttribute("role", "combobox");
        query.setAttribute("aria-autocomplete", "list");
        query.setAttribute("aria-controls", "markdown-document-results");
        query.setAttribute("aria-expanded", "true");
        label.append(query);
        const message = document.createElement("div");
        message.setAttribute("role", "status");
        const results = document.createElement("div");
        results.id = "markdown-document-results";
        results.className = "workspace-options markdown-document-results";
        results.setAttribute("role", "listbox");
        results.setAttribute("aria-label", "Matching files");
        picker.append(label, message, results);
        let request = 0, selected = 0, timer;
        const toggle = button("Find a workspace document", () => showPicker(picker.hidden), icon("folder-open"));
        toggle.setAttribute("aria-expanded", "false");
        const row = document.createElement("div");
        row.className = "markdown-link-destination";
        const urlLabel = url.parentElement;
        urlLabel.replaceWith(row);
        row.append(urlLabel, toggle);
        actions.append(picker);

        function showPicker(show) {
            picker.hidden = !show;
            toggle.setAttribute("aria-expanded", String(show));
            position();
            if (show) {
                query.focus();
                search();
            } else {
                request++;
                clearTimeout(timer);
                url.focus();
            }
        }

        function search() {
            const latest = ++request;
            const name = query.value.trim();
            clearTimeout(timer);
            selected = 0;
            query.removeAttribute("aria-activedescendant");
            results.replaceChildren();
            message.textContent = name ? "Searching…" : "";
            timer = setTimeout(async () => {
                try {
                    const hits = await findDocuments(name);
                    if (latest !== request || !picker.isConnected) return;
                    const files = hits.filter(hit => !hit.directory);
                    message.textContent = files.length ? "" : name ? "No matching documents." : "No open documents.";
                    results.replaceChildren(...files.map((hit, index) =>
                        workspaceOption(hit, `markdown-document-option-${index}`, index === selected, target => {
                            url.value = documentLink(item.path, target.path);
                            if (!text.value.trim()) text.value = target.name;
                            showPicker(false);
                        }, {folderOnly: true})));
                    results.scrollTop = 0;
                    highlightWorkspaceOption(results, query, selected);
                } catch (error) {
                    if (latest === request && picker.isConnected) message.textContent = String(error);
                }
            }, name ? 180 : 0);
        }
        query.oninput = search;
        query.onkeydown = event => {
            if (event.isComposing) return;
            const count = results.children.length;
            if (event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                showPicker(false);
            } else if (event.key === "Enter") {
                event.preventDefault();
                results.children[selected]?.click();
            } else if (count && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
                event.preventDefault();
                selected = (selected + (event.key === "ArrowDown" ? 1 : -1) + count) % count;
                highlightWorkspaceOption(results, query, selected);
            }
        };
    }

    function place(element, view, position, end, clearance = 0) {
        const start = view.coordsAtPos(position);
        const finish = end == null ? start : view.coordsAtPos(end, -1);
        const viewport = view.scrollDOM.getBoundingClientRect();
        const host = toolbar.parentElement.getBoundingClientRect();
        element.hidden = (!start && !finish) || start?.top >= viewport.bottom || finish?.bottom <= viewport.top;
        if (element.hidden) return;
        const left = Math.min(start?.left ?? viewport.left, host.right - element.offsetWidth);
        const above = Math.max(start?.top ?? viewport.top, viewport.top) - element.offsetHeight - 4 - clearance;
        const below = (start?.bottom ?? viewport.top) + 4;
        const top = above >= 4 ? above : Math.min(below, window.innerHeight - element.offsetHeight - 4);
        element.style.left = `${Math.max(host.left, left)}px`;
        element.style.top = `${Math.max(4, top)}px`;
    }

    function closeForm(focus = true) {
        const view = form?.view;
        form = null;
        popup.hidden = true;
        if (focus) view?.focus();
        position();
    }

    function commentSelection() {
        const context = current();
        if (!editable(context)) return;
        const range = context.view.state.selection.main;
        if (range.empty) return;
        const groups = commentGroupsIn(reviewRanges(context), range);
        if (groups.length === 0) open("comment", range);
        else if (groups.length === 1) {
            showSelectedComment = true;
            position();
            if (!review.hidden) review.querySelector("button")?.focus();
        }
    }

    function open(kind, range = current().view?.state.selection.main, {slash = false, comment, reply = false} = {}) {
        const context = current();
        if (!editable(context) || !range) return false;
        if (kind === "comment" && !comment && !reply && reviewRanges(context).some(marker =>
            [range.from, range.to].some(pos => (pos > marker.from && pos < marker.contentFrom) ||
                (pos > marker.contentTo && pos < marker.to)))) {
            status("Select text outside the review markers.");
            return false;
        }
        const {view, item} = context;
        const state = view.state;
        const link = kind === "link" && !slash ? linkAt(syntax(state), state, range) : null;
        form = {view, doc: state.doc, position: range.from};
        popup.replaceChildren();
        const actions = document.createElement("form");
        const title = {heading: "Heading level", table: "Insert table", comment: comment ? "Edit comment" : "Add comment"}[kind] ??
            (link ? "Edit link" : "Add link");
        popup.ariaLabel = title;
        popup.append(actions);
        const cancel = button("Cancel", () => closeForm());
        if (kind === "heading") {
            const selectedLevel = selectionHeading(state, syntax(state));
            for (const level of [1, 2, 3, 4, 5, 6, 0]) {
                const option = button(level === 0 ? "Normal text" : "Level " + level, () => {
                    closeForm(false);
                    if (view === current().view && view.state.doc === state.doc && editable(current())) {
                        apply(view, headingChanges(view.state, syntax(view.state), level));
                    }
                });
                option.setAttribute("aria-pressed", String(selectedLevel === level));
                actions.append(option);
            }
        } else if (kind === "comment") {
            const label = document.createElement("label");
            label.textContent = comment ? "Comment text" : "Comment on selected text";
            const body = document.createElement("textarea");
            body.rows = 3;
            body.maxLength = 16000;
            body.required = true;
            body.value = comment?.metadata.text ?? "";
            body.title = "Enter to save. Shift+Enter for a new line.";
            body.onkeydown = event => {
                if (event.key !== "Enter" || event.shiftKey || event.isComposing || event.keyCode === 229) return;
                event.preventDefault();
                actions.requestSubmit();
            };
            label.append(body);
            const controls = document.createElement("div");
            controls.className = "entry-buttons";
            const submit = document.createElement("button");
            submit.textContent = comment ? "Save comment" : title;
            controls.append(submit, cancel);
            actions.append(label, controls);
            actions.onsubmit = event => {
                event.preventDefault();
                const context = current();
                const text = body.value.trim();
                if (!text || context.view !== view || view.state.doc !== state.doc || !editable(context)) return;
                closeForm(false);
                if (comment) {
                    if (text !== comment.metadata.text) apply(view, editCommentChange(comment, text), "input.review", range.from);
                    else view.focus();
                } else {
                    const id = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`;
                    apply(view, commentChange(range.from, range.to, text, id, new Date().toISOString(), state, parser, author()),
                        "input.review", range.from);
                }
            };
        } else {
            const field = (label, type, value) => {
                const wrapper = document.createElement("label");
                wrapper.textContent = label;
                const input = document.createElement("input");
                input.type = type;
                input.value = value;
                input.required = true;
                wrapper.append(input);
                actions.append(wrapper);
                return input;
            };
            const text = kind === "link" ? field("Text", "text", link?.text ?? (slash ? "" : state.sliceDoc(range.from, range.to))) : field("Rows (including header)", "number", "3");
            const url = kind === "link" ? field("URL", "text", link?.destination ?? "") : field("Columns", "number", "2");
            if (kind === "link") {
                const close = button("Close link editor", () => closeForm(), icon("x"));
                close.className = "icon-button markdown-link-close";
                actions.prepend(close);
                url.inputMode = "url";
                addDocumentPicker(actions, text, url, item);
            } else {
                text.min = url.min = "1";
                text.max = "100";
                url.max = "30";
            }
            const controls = document.createElement("div");
            controls.className = "entry-buttons";
            const submit = document.createElement("button");
            submit.textContent = link ? "Save link" : title;
            controls.append(submit);
            if (link) {
                const remove = button("Delete link", () => {
                    if (view !== current().view || view.state.doc !== state.doc || !editable(current())) return;
                    closeForm(false);
                    apply(view, unlinkChanges(link));
                }, icon("trash-simple"));
                controls.append(remove);
            } else if (kind !== "link") {
                controls.append(cancel);
            }
            actions.append(controls);
            actions.onsubmit = event => {
                event.preventDefault();
                if (!text.value.trim() || !url.value.trim()) return;
                closeForm(false);
                if (view !== current().view || view.state.doc !== state.doc || !editable(current())) return;
                if (kind === "link") {
                    apply(view, linkChanges(range, link, text.value, url.value));
                } else {
                    const insertion = tableInsertion(state, range, text.valueAsNumber, url.valueAsNumber);
                    view.dispatch({changes: insertion, selection: {anchor: insertion.cursor},
                        scrollIntoView: true, userEvent: "input.table", annotations: isolateHistory.of("full")});
                    view.focus();
                }
            };
        }
        position();
        const initial = actions.querySelector('[aria-pressed="true"]') ??
            (link ? actions.querySelectorAll("input")[1] :
                actions.querySelector("input, textarea") ?? actions.querySelector("button"));
        initial?.focus();
        return true;
    }

    function updateReview(context, selectionComments) {
        const {view, item} = context;
        if (!available(context)) {
            review.hidden = true;
            reviewState = null;
            return;
        }
        const {head, empty} = view.state.selection.main;
        const selectedThread = showSelectedComment && selectionComments.length === 1 ? selectionComments[0] : null;
        const position = selectedThread ? selectedThread[0].contentFrom : clickedPosition ?? head;
        const ranges = reviewRanges(context);
        if (!view.hasFocus && !review.contains(document.activeElement) &&
            !(selectedThread && toolbar.contains(document.activeElement))) {
            review.hidden = true;
            return;
        }
        const groups = dismissed ? [] : selectedThread ? [selectedThread] : empty ? reviewGroupsAt(ranges, position) : [];
        if (!groups.length) {
            review.hidden = true;
            reviewState = null;
            return;
        }
        const anchor = selectedThread?.[0].commentAnchor;
        if (reviewState?.position !== position || reviewState?.ranges !== ranges || reviewState?.anchor !== anchor) {
            review.replaceChildren();
            reviewState = {position, ranges, anchor};
            const stillCurrent = () => current().view === view && reviewRanges(context) === ranges;
            for (const group of groups) renderReviewGroup(group, ranges, view, stillCurrent);
        }
        place(review, view, position, undefined, toolbar.hidden ? 0 : toolbar.offsetHeight + 4);
    }

    function renderReviewGroup(group, ranges, view, stillCurrent) {
        const section = document.createElement("section");
        const isComment = group[0].kind === "comment";
        const target = {
            from: Math.max(...group.map(range => range.contentFrom)),
            to: Math.min(...group.map(range => range.contentTo)),
        };
        section.className = isComment ? "markdown-comment-group" : "markdown-revision";
        for (const range of group) {
            const entry = document.createElement("article");
            const header = isComment ? document.createElement("div") : entry;
            const details = isComment ? document.createElement("div") : entry;
            if (isComment) {
                header.className = "markdown-comment-header";
                header.append(details);
                entry.append(header);
            }
            const title = document.createElement("strong");
            const {author, date, text} = range.metadata;
            const kind = {comment: "Comment", insertion: "Insertion", deletion: "Deletion", replacement: "Replacement"}[range.kind];
            title.textContent = isComment && author ? kind + " by " + author : kind;
            details.append(title);
            if (!isComment && author) {
                const byline = document.createElement("span");
                byline.className = "markdown-revision-author";
                byline.title = byline.textContent = author;
                details.append(byline);
            }
            if (date && Number.isFinite(Date.parse(date))) {
                const time = document.createElement("time");
                time.dateTime = date;
                time.textContent = new Date(date).toLocaleString();
                details.append(time);
            }
            if (isComment) {
                const message = document.createElement("p");
                message.className = "markdown-comment-text";
                message.textContent = text;
                entry.append(message);
            }
            if (!view.state.readOnly || range.ai) {
                const actions = document.createElement("div");
                actions.className = "entry-buttons";
                const resolve = accept => {
                    if (!stillCurrent()) return;
                    if (range.ai) return resolveAI(range, accept);
                    const changes = resolveReviewRange(range, accept, ranges);
                    if (!changes) return status("Resolve the overlapping comment or change first.");
                    apply(view, changes, "input.review", isComment ? target.from : undefined);
                };
                if (isComment) {
                    const edit = button("Edit comment", () => {
                        if (stillCurrent()) open("comment", target, {comment: range});
                    }, icon("pencil-simple"));
                    const remove = button("Delete comment", () => resolve(true), icon("trash-simple"));
                    edit.className = remove.className = "icon-button";
                    actions.append(edit, remove);
                    header.append(actions);
                } else {
                    const accept = button(`Accept ${kind.toLowerCase()}`, () => resolve(true), icon("check"));
                    const reject = button(`Reject ${kind.toLowerCase()}`, () => resolve(false), icon("x"));
                    accept.className = reject.className = "icon-button";
                    actions.append(accept, reject);
                    entry.prepend(actions);
                }
            }
            section.append(entry);
        }
        if (isComment && target.from < target.to && !view.state.readOnly) {
            section.append(button("Add comment", () => {
                if (stillCurrent()) open("comment", target, {reply: true});
            }));
        }
        review.append(section);
    }

    function position() {
        const context = current();
        const {view, item} = context;
        if (form && (form.view !== view || form.doc !== view?.state.doc || (!form.feedback && !editable(context)))) {
            form = null;
            popup.hidden = true;
        }
        if (!view || !item?.markdownReview || form) {
            toolbar.hidden = true;
            review.hidden = true;
            if (form) place(popup, view, form.position, form.end);
            return;
        }
        const selection = view.state.selection.main;
        const canFormat = editable(context);
        const selectionComments = canFormat ? commentGroupsIn(reviewRanges(context), selection) : [];
        const activeLink = !dismissed && canFormat && (!selection.empty || view.hasFocus || toolbar.contains(document.activeElement))
            ? linkAt(selection.empty ? syntaxTree(view.state) : syntax(view.state), view.state, selection) : null;
        toolbar.toggleAttribute("data-link-only", selection.empty);
        if (!dismissed && (!selection.empty || activeLink)) {
            formatting.hidden = !canFormat;
            if (!formatting.hidden) {
                linkButton.title = linkButton.ariaLabel = activeLink ? "Edit link" : "Add link";
                linkButton.setAttribute("aria-pressed", String(Boolean(activeLink)));
                openLinkButton.hidden = !activeLink?.destination;
                if (!selection.empty) {
                    const tree = syntax(view.state);
                    for (const [kind, control] of inlineButtons) {
                        control.setAttribute("aria-pressed", String(selectionFormat(view.state, tree, kind)));
                    }
                    const level = selectionHeading(view.state, tree);
                    headingButton.setAttribute("aria-pressed", String(Boolean(level)));
                    headingButton.firstElementChild.textContent = level ? `H${level}` : "H";
                    headingButton.title = headingButton.ariaLabel = level ? `Heading, level ${level}` : "Heading";
                    const list = selectionList(view.state, tree);
                    for (const [kind, control] of listButtons) control.setAttribute("aria-pressed", String(list === kind));
                    commentButton.disabled = selectionComments.length > 1;
                    commentButton.setAttribute("aria-pressed", String(selectionComments.length === 1));
                    commentButton.ariaLabel = selectionComments.length ? "View comments" : "Add comment";
                    commentButton.title = commentButton.disabled ? "Selection contains multiple comment threads" : commentButton.ariaLabel;
                }
            }
            place(toolbar, view, selection.from, selection.empty ? undefined : selection.to);
        } else toolbar.hidden = true;
        updateReview(context, selectionComments);
    }

    function chatFeedback({from, to}, message, saveAndAttach) {
        const {view} = current();
        form = {view, doc: view.state.doc, position: from, end: to, feedback: true};
        popup.ariaLabel = "Add to chat";
        const detail = document.createElement("p");
        detail.textContent = message;
        const buttons = document.createElement("div");
        buttons.className = "entry-buttons";
        if (saveAndAttach) {
            buttons.append(button("Save and add to chat", () => {
                closeForm();
                saveAndAttach();
            }));
        }
        buttons.append(button(saveAndAttach ? "Cancel" : "Close", () => closeForm()));
        popup.replaceChildren(detail, buttons);
        position();
        buttons.firstElementChild.focus();
    }

    document.addEventListener("pointerdown", event => {
        if (form && !popup.contains(event.target) && !toolbar.contains(event.target)) closeForm(false);
    });
    function escape(view) {
        if (form) closeForm();
        else if (!review.hidden || !toolbar.hidden) {
            dismissed = true;
            position();
            view.focus();
        } else return false;
        return true;
    }
    for (const element of [toolbar, popup, review]) {
        element.addEventListener("keydown", event => {
            if (event.key === "Escape" && escape(current().view)) {
                event.preventDefault();
            } else if ((event.key === "ArrowLeft" || event.key === "ArrowRight") &&
                !event.isComposing && !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
                const buttons = [...element.querySelectorAll("button:not(:disabled)")]
                    .filter(control => control.tabIndex >= 0 && control.getClientRects().length);
                const index = buttons.indexOf(event.target);
                if (index < 0) return;
                event.preventDefault();
                const step = event.key === "ArrowLeft" ? -1 : 1;
                buttons[(index + step + buttons.length) % buttons.length].focus();
            }
        });
    }
    return {
        position,
        format,
        chatFeedback,
        reset() {
            form = reviewState = clickedPosition = showSelectedComment = dismissed = null;
            popup.hidden = toolbar.hidden = review.hidden = true;
        },
        selectionChanged() { clickedPosition = showSelectedComment = dismissed = null; },
        click(view, event) {
            if (!event.target.closest(".cm-markdown-comment, .cm-markdown-insertion, .cm-markdown-deletion")) return;
            const addition = event.target.closest("[data-ai-change]");
            clickedPosition = addition ? Number(addition.dataset.aiChange) :
                view.posAtCoords({x: event.clientX, y: event.clientY});
            dismissed = false;
            position();
        },
        slash(view, command, match) {
            return view === current().view && ["link", "table"].includes(command.match) && open(command.match, match, {slash: true});
        },
        focus() {
            position();
            const target = !popup.hidden ? popup : !review.hidden ? review : !toolbar.hidden ? toolbar : null;
            const first = target !== toolbar ? target?.querySelector("button:not([disabled]), input, textarea") :
                formatting.hidden ? chat : toolbar.hasAttribute("data-link-only") ? linkButton : formatting.firstElementChild;
            first?.focus();
            return Boolean(first);
        },
        escape,
    };
}
