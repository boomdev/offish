import {Prec, Transaction} from "@codemirror/state";
import {keymap, ViewPlugin} from "@codemirror/view";

export const slashCommands = [
    {label: "Heading 1", group: "Headings", match: "h1", insert: "# ", block: "line"},
    {label: "Heading 2", group: "Headings", match: "h2", insert: "## ", block: "line"},
    {label: "Heading 3", group: "Headings", match: "h3", insert: "### ", block: "line"},
    {label: "Heading 4", group: "Headings", match: "h4", insert: "#### ", block: "line"},
    {label: "Heading 5", group: "Headings", match: "h5", insert: "##### ", block: "line"},
    {label: "Heading 6", group: "Headings", match: "h6", insert: "###### ", block: "line"},
    {label: "Bold", group: "Formatting", match: "bold", insert: "****", cursor: 2},
    {label: "Italic", group: "Formatting", match: "italic", insert: "**", cursor: 1},
    {label: "Strikethrough", group: "Formatting", match: "strike", insert: "~~~~", cursor: 2},
    {label: "Inline code", group: "Formatting", match: "code", insert: "``", cursor: 1},
    {label: "Link", group: "Insert", match: "link", insert: "[text](url)", cursor: 1},
    {label: "Table", group: "Insert", match: "table", insert: "| Column 1 | Column 2 |\n| --- | --- |\n|  |  |", cursor: 38, block: "multi"},
    {label: "Bulleted list", group: "Blocks", match: "bullet", insert: "- ", block: "line"},
    {label: "Numbered list", group: "Blocks", match: "number", insert: "1. ", block: "line"},
    {label: "Blockquote", group: "Blocks", match: "quote", insert: "> ", block: "line"},
    {label: "Code block", group: "Blocks", match: "fence", insert: "```\n\n```", cursor: 4, block: "multi"},
    {label: "Table of contents", group: "Insert", match: "toc", insert: "<!-- offish:toc -->", block: "standalone"},
];

export function matchingSlashCommands(query) {
    const needle = query.trim().toLocaleLowerCase();
    if (!needle) return slashCommands;
    return slashCommands.map(command => {
        const label = command.label.toLocaleLowerCase();
        const keys = [label, command.match];
        const rank = keys.includes(needle) ? 0 : keys.some(key => key.startsWith(needle)) ? 1 :
            [...keys, command.group.toLocaleLowerCase()].some(key => key.includes(needle)) ? 2 : 3;
        return {command, rank};
    }).filter(({rank}) => rank < 3).sort((a, b) => a.rank - b.rank).map(({command}) => command);
}

const headings = slashCommands.filter(command => command.group === "Headings");
const headingMenu = {label: "Heading"};
const rootCommands = [headingMenu, ...slashCommands.filter(command => !headings.includes(command))];

export function slashMatch(state) {
    const selection = state.selection.main;
    if (!selection.empty) return null;
    const line = state.doc.lineAt(selection.head);
    const before = state.sliceDoc(line.from, selection.head);
    const match = /(?:^|\s|-->)\/([^\s/]*)$/.exec(before);
    if (!match) return null;
    return {from: selection.head - match[0].length + match[0].indexOf("/"), to: selection.head, query: match[1]};
}

export function slashInsertion(state, command, match) {
    const newline = state.lineBreak;
    const line = state.doc.lineAt(match.from);
    const prefix = state.sliceDoc(line.from, match.from);
    const suffix = state.sliceDoc(match.to, line.to);
    const insert = command.insert;
    let to = match.to;
    let before = "";
    let after = "";
    let cursor = command.cursor == null ? insert.length : command.cursor;
    const from = match.from;
    if (command.block === "line" && prefix.trim()) {
        before = newline;
        cursor++;
    } else if (command.block === "multi" && prefix.trim()) {
        before = `${newline}${newline}`;
        cursor += 2;
    } else if (command.block === "multi" && line.from > 0 && state.doc.lineAt(line.from - 1).text.trim()) {
        before = newline;
        cursor++;
    } else if (command.block === "standalone") {
        const startsNewBlock = Boolean(prefix.trim() || prefix.length >= 4 || prefix.includes("\t"));
        before = startsNewBlock ? `${newline}${newline}` : "";
        let beforeLength = startsNewBlock ? 2 : 0;
        if (line.from > 0) {
            const previous = state.doc.lineAt(line.from - 1);
            if (previous.text.trim() && !startsNewBlock) {
                before = newline;
                beforeLength = 1;
            }
        }
        cursor = beforeLength + insert.length;
        after = `${newline}${newline}`;
    }
    if (command.block === "line" && insert.endsWith(" ") && suffix.startsWith(" ")) {
        to++;
    } else if (command.block === "multi" && suffix.trim()) after = `${newline}${newline}`;
    const text = before + insert + after;
    return {from, to, insert: text, cursor: from + cursor};
}

function apply(view, command, match) {
    const insertion = slashInsertion(view.state, command, match);
    view.dispatch({
        changes: {from: insertion.from, to: insertion.to, insert: insertion.insert},
        selection: {anchor: insertion.cursor},
        annotations: Transaction.userEvent.of("input.slash"),
    });
    view.focus();
}

export function markdownSlashCommands(isEnabled = () => true, openForm = () => false) {
    const run = (view, command, match) => {
        if (!openForm(view, command, match)) apply(view, command, match);
    };
    const slashPlugin = ViewPlugin.fromClass(class {
        constructor(view) {
            this.view = view;
            this.menu = document.createElement("div");
            this.menu.className = "cm-slash-menu";
            this.menu.setAttribute("role", "listbox");
            this.selected = 0;
            this.dismissed = false;
            this.hadMatch = false;
            this.reposition = () => this.scheduleMeasure();
            view.scrollDOM.addEventListener("scroll", this.reposition, {passive: true});
            window.addEventListener("resize", this.reposition);
            this.resizeObserver = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(this.reposition);
            this.resizeObserver?.observe(view.dom);
            view.dom.append(this.menu);
            this.updateMenu();
        }

        update(update) {
            if (update.docChanged || update.selectionSet || update.focusChanged ||
                update.transactions.some(transaction => transaction.reconfigured)) this.updateMenu();
            else if (update.geometryChanged || update.viewportChanged) this.scheduleMeasure();
        }

        updateMenu() {
            const match = slashMatch(this.view.state);
            if (!match && this.hadMatch) {
                this.dismissed = false;
                this.hadMatch = false;
            }
            if (match && (!this.hadMatch || this.lastFrom !== match.from)) {
                this.selected = 0;
                this.dismissed = false;
                this.hadMatch = true;
                this.lastFrom = match.from;
                this.submenu = false;
            }
            if (match?.query !== this.query) {
                this.selected = 0;
                this.submenu = false;
                this.query = match?.query;
            }
            const commands = !match ? [] : this.submenu ? headings :
                match.query ? matchingSlashCommands(match.query) : rootCommands;
            this.match = commands.length ? match : null;
            this.commands = commands;
            this.selected = Math.min(this.selected, Math.max(0, commands.length - 1));
            this.menu.replaceChildren();
            this.menu.hidden = !commands.length || !this.view.hasFocus || this.dismissed || !isEnabled() || this.view.state.readOnly;
            if (!commands.length) return;
            if (this.submenu) {
                const back = document.createElement("button");
                back.type = "button";
                back.textContent = "←";
                back.title = back.ariaLabel = "Back to Markdown commands";
                back.addEventListener("mousedown", event => event.preventDefault());
                back.addEventListener("click", () => this.navigate(false));
                this.menu.append(back);
            }
            commands.forEach((command, index) => {
                const button = document.createElement("button");
                button.type = "button";
                button.setAttribute("role", "option");
                button.setAttribute("aria-selected", String(index === this.selected));
                button.textContent = command === headingMenu ? "Heading ›" : command.label;
                if (command === headingMenu) button.ariaLabel = command.label;
                button.addEventListener("mousedown", event => event.preventDefault());
                button.addEventListener("click", () => this.activate(command));
                this.menu.append(button);
            });
            this.scheduleMeasure();
        }

        scheduleMeasure() {
            this.view.requestMeasure({
                key: this,
                read: view => {
                    if (!this.match || this.dismissed || !view.hasFocus || !isEnabled() || view.state.readOnly) return null;
                    const coords = view.coordsAtPos(this.match.to);
                    if (!coords) return null;
                    return {
                        coords,
                        rect: view.dom.getBoundingClientRect(),
                        menuWidth: this.menu.offsetWidth,
                        menuHeight: this.menu.offsetHeight,
                    };
                },
                write: (measure, view) => {
                    if (!measure || !this.match || !view.hasFocus || !isEnabled()) {
                        this.menu.hidden = true;
                        return;
                    }
                    const {coords, rect, menuWidth, menuHeight} = measure;
                    const left = Math.max(0, Math.min(coords.left - rect.left, Math.max(0, rect.width - menuWidth)));
                    let top = coords.bottom - rect.top + 5;
                    if (top + menuHeight > rect.height) top = Math.max(0, coords.top - rect.top - menuHeight - 5);
                    this.menu.style.left = `${left}px`;
                    this.menu.style.top = `${top}px`;
                    this.menu.hidden = false;
                },
            });
        }

        moveSelection(event) {
            if (!this.match || this.menu.hidden || this.view.composing) return false;
            const delta = event.key === "ArrowDown" ? 1 : -1;
            this.selected = (this.selected + delta + this.commands.length) % this.commands.length;
            this.menu.querySelectorAll('[role="option"]').forEach((button, index) => {
                button.setAttribute("aria-selected", String(index === this.selected));
                if (index === this.selected) button.scrollIntoView({block: "nearest"});
            });
            return true;
        }

        choose() {
            if (!this.match || this.menu.hidden || this.view.composing) return false;
            return this.activate(this.commands[this.selected]);
        }

        activate(command) {
            if (command === headingMenu) return this.navigate(true);
            run(this.view, command, this.match);
            return true;
        }

        navigate(entering) {
            if (!this.match || this.menu.hidden || this.view.composing) return false;
            if (entering === this.submenu) return false;
            this.submenu = entering;
            this.selected = 0;
            this.updateMenu();
            return true;
        }

        escape() {
            if (!this.match || this.menu.hidden || this.view.composing) return false;
            this.dismissed = true;
            this.menu.hidden = true;
            return true;
        }

        destroy() {
            this.view.scrollDOM.removeEventListener("scroll", this.reposition);
            window.removeEventListener("resize", this.reposition);
            this.resizeObserver?.disconnect();
            this.menu.remove();
        }
    });
    return [slashPlugin, Prec.highest(keymap.of([
        {key: "ArrowDown", run: view => view.plugin(slashPlugin)?.moveSelection({key: "ArrowDown"}) ?? false},
        {key: "ArrowUp", run: view => view.plugin(slashPlugin)?.moveSelection({key: "ArrowUp"}) ?? false},
        {key: "ArrowRight", run: view => {
            const menu = view.plugin(slashPlugin);
            return menu?.commands[menu.selected] === headingMenu && menu.navigate(true);
        }},
        {key: "ArrowLeft", run: view => view.plugin(slashPlugin)?.navigate(false) ?? false},
        {key: "Tab", run: view => view.plugin(slashPlugin)?.choose() ?? false},
        {key: "Enter", run: view => view.plugin(slashPlugin)?.choose() ?? false},
        {key: "Escape", run: view => view.plugin(slashPlugin)?.escape() ?? false},
    ]))];
}
