import {isolateHistory} from "@codemirror/commands";
import {formatSelection, headingChanges, linkAt, linkChanges, tableInsertion} from "./markdown-format.mjs";
import {commentChange, resolveReviewRange} from "./markdown-review.mjs";
import {icon} from "./icons.mjs";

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

export function markdownControls({toolbar, review, popup, current, parser, status}) {
    let form, reviewState, clickedPosition, dismissed;
    const available = ({view, item}) => view && item?.markdownReview && !item.review && !item.reviewBusy;
    const editable = context => available(context) && !context.view.state.readOnly;
    const canComment = ({view, item}, {from, to}) => from < to &&
        !view.state.field(item.markdownReview.field).some(range =>
            (from < range.contentFrom && to > range.from) ||
            (from < range.to && to > range.contentTo));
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
    const headingButton = button("Heading", () => open("heading"), "H⌄");
    headingButton.setAttribute("aria-haspopup", "dialog");
    linkButton.setAttribute("aria-haspopup", "dialog");
    const tableButton = button("Insert table", () => open("table"), icon("file-sheet"));
    tableButton.setAttribute("aria-haspopup", "dialog");
    const commentButton = button("Add comment", () => open("comment"), icon("chats-circle"));
    commentButton.setAttribute("aria-haspopup", "dialog");
    formatting.append(
        button("Bold", () => format("bold"), "𝐁"),
        button("Italic", () => format("italic"), "𝐼"),
        headingButton,
        button("Strikethrough", () => format("strike"), "S̶"),
        button("Inline code", () => format("code"), "‹/›"),
        linkButton, tableButton, commentButton,
    );
    toolbar.onmousedown = event => {
        if (event.target.closest("button")) event.preventDefault();
    };

    function apply(view, changes, userEvent = "input.format") {
        view.dispatch({changes, userEvent, annotations: isolateHistory.of("full")});
        view.focus();
    }

    function format(kind) {
        const context = current();
        if (!editable(context)) return;
        const {view} = context;
        apply(view, formatSelection(view.state, syntax(view.state), kind));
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

    function open(kind, range = current().view?.state.selection.main, slash = false) {
        const context = current();
        if (!editable(context) || !range || (kind === "comment" && !canComment(context, range))) return false;
        const {view} = context;
        const state = view.state;
        const link = kind === "link" && !slash ? linkAt(syntax(state), state, range) : null;
        form = {view, doc: state.doc, position: range.from};
        popup.replaceChildren();
        const actions = document.createElement("form");
        const title = {heading: "Heading level", table: "Insert table", comment: "Add comment"}[kind] ??
            (link ? "Edit link" : "Add link");
        popup.ariaLabel = title;
        popup.append(actions);
        const cancel = button("Cancel", () => closeForm());
        if (kind === "heading") {
            for (let level = 1; level <= 6; level++) {
                actions.append(button("Level " + level, () => {
                    closeForm(false);
                    if (view.state.doc === state.doc && editable(current())) {
                        apply(view, headingChanges(view.state, syntax(view.state), level));
                    }
                }));
            }
            actions.append(cancel);
        } else if (kind === "comment") {
            const label = document.createElement("label");
            label.textContent = "Comment on selected text";
            const body = document.createElement("textarea");
            body.rows = 3;
            body.maxLength = 16000;
            body.required = true;
            label.append(body);
            const controls = document.createElement("div");
            controls.className = "entry-buttons";
            const submit = document.createElement("button");
            submit.textContent = title;
            controls.append(submit, cancel);
            actions.append(label, controls);
            actions.onsubmit = event => {
                event.preventDefault();
                const context = current();
                const text = body.value.trim();
                if (!text || context.view !== view || view.state.doc !== state.doc || !editable(context)) return;
                closeForm(false);
                const id = globalThis.crypto?.randomUUID?.() ?? `${Date.now()}-${Math.random()}`;
                apply(view, commentChange(range.from, range.to, text, id, new Date().toISOString(), state, parser), "input.review");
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
            if (kind === "link") url.inputMode = "url";
            else {
                text.min = url.min = "1";
                text.max = "100";
                url.max = "30";
            }
            const controls = document.createElement("div");
            controls.className = "entry-buttons";
            const submit = document.createElement("button");
            submit.textContent = link ? "Save link" : title;
            controls.append(submit, cancel);
            actions.append(controls);
            actions.onsubmit = event => {
                event.preventDefault();
                if (!text.value.trim() || !url.value.trim()) return;
                closeForm(false);
                if (view.state.doc !== state.doc || !editable(current())) return;
                if (kind === "link") {
                    apply(view, linkChanges(range, link, text.value, url.value));
                } else {
                    // A selection anchors insertion at the end of its line.
                    const end = state.doc.lineAt(Math.max(range.from, range.to - 1)).to;
                    const target = slash ? range : {from: end, to: end};
                    const insertion = tableInsertion(state, target, text.valueAsNumber, url.valueAsNumber);
                    view.dispatch({changes: insertion, selection: {anchor: insertion.cursor},
                        scrollIntoView: true, userEvent: "input.table", annotations: isolateHistory.of("full")});
                    view.focus();
                }
            };
        }
        position();
        (link ? actions.querySelectorAll("input")[1] : actions.querySelector("input, textarea, button"))?.focus();
        return true;
    }

    function updateReview(context) {
        const {view, item} = context;
        if (!available(context)) {
            review.hidden = true;
            reviewState = null;
            return;
        }
        const {head, empty} = view.state.selection.main;
        const position = clickedPosition ?? head;
        const ranges = view.state.field(item.markdownReview.field);
        if (!view.hasFocus && !review.contains(document.activeElement)) {
            review.hidden = true;
            return;
        }
        const selected = dismissed || (!empty && clickedPosition == null) ? [] :
            ranges.filter(range => position >= range.contentFrom && position <= range.contentTo);
        if (!selected.length) {
            review.hidden = true;
            reviewState = null;
            return;
        }
        if (reviewState?.position !== position || reviewState?.ranges !== ranges) {
            review.replaceChildren();
            reviewState = {position, ranges};
            for (const range of selected) {
                const title = document.createElement("strong");
                const {author, date, text} = range.metadata;
                const kind = {comment: "Comment", insertion: "Insertion", deletion: "Deletion"}[range.kind];
                title.textContent = author ? kind + " by " + author : kind;
                const section = document.createElement("section");
                section.append(title);
                if (date && Number.isFinite(Date.parse(date))) {
                    const time = document.createElement("time");
                    time.dateTime = date;
                    time.textContent = new Date(date).toLocaleString();
                    section.append(time);
                }
                if (range.kind === "comment") {
                    const message = document.createElement("p");
                    message.className = "markdown-comment-text";
                    message.textContent = text;
                    section.append(message);
                }
                if (!view.state.readOnly) {
                    const actions = document.createElement("div");
                    actions.className = "entry-buttons";
                    const resolve = accept => {
                        if (current().view !== view || view.state.field(item.markdownReview.field) !== ranges) return;
                        const changes = resolveReviewRange(range, accept, ranges);
                        if (!changes) return status("Resolve the overlapping comment or change first.");
                        apply(view, changes, "input.review");
                    };
                    if (range.kind === "comment") actions.append(button("Delete comment", () => resolve(true)));
                    else actions.append(button("Accept", () => resolve(true)), button("Reject", () => resolve(false)));
                    section.append(actions);
                }
                review.append(section);
            }
            review.append(button("Close", () => { dismissed = true; review.hidden = true; view.focus(); }));
        }
        place(review, view, position, undefined, toolbar.hidden ? 0 : toolbar.offsetHeight + 4);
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
        if (!selection.empty && !dismissed) {
            formatting.hidden = !editable(context);
            if (!formatting.hidden) {
                commentButton.disabled = !canComment(context, selection);
                const label = linkAt(syntax(view.state), view.state, selection) ? "Edit link" : "Add link";
                if (linkButton.title !== label) {
                    linkButton.title = linkButton.ariaLabel = label;
                    linkButton.replaceChildren(icon(label === "Edit link" ? "pencil-simple" : "chain"));
                }
            }
            place(toolbar, view, selection.from, selection.to);
        } else toolbar.hidden = true;
        updateReview(context);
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
            if (event.key === "Escape" && escape(current().view)) event.preventDefault();
        });
    }
    return {
        position,
        chatFeedback,
        reset() {
            form = reviewState = clickedPosition = dismissed = null;
            popup.hidden = toolbar.hidden = review.hidden = true;
        },
        selectionChanged() { clickedPosition = dismissed = null; },
        click(view, event) {
            if (!event.target.closest(".cm-markdown-comment, .cm-markdown-insertion, .cm-markdown-deletion")) return;
            clickedPosition = view.posAtCoords({x: event.clientX, y: event.clientY});
            dismissed = false;
            position();
        },
        slash(view, command, match) {
            return view === current().view && ["link", "table"].includes(command.match) && open(command.match, match, true);
        },
        focus() {
            position();
            const target = !review.hidden ? review : !toolbar.hidden ? toolbar : null;
            const first = target === toolbar && formatting.hidden ? chat : target?.querySelector("button:not([disabled])");
            first?.focus();
            return Boolean(first);
        },
        escape,
    };
}
