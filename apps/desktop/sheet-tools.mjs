import {icon} from "./icons.mjs";

const styleKeys = ["background", "color", "bold", "fontSize", "align", "numberFormat"];
function element(parent, tag, text = "") {
    const node = document.createElement(tag);
    node.textContent = text;
    parent.append(node);
    return node;
}

export function sheetStyleTools(bar, selected, apply) {
    const toggle = element(bar, "button");
    toggle.type = "button";
    toggle.className = "icon-button sheet-style-toggle";
    toggle.title = toggle.ariaLabel = "Cell styles";
    toggle.setAttribute("aria-expanded", "false");
    toggle.setAttribute("aria-controls", "sheet-style-tools");
    toggle.append(icon("sliders"));
    const tools = element(bar, "div");
    tools.id = "sheet-style-tools";
    tools.className = "sheet-bar-popup sheet-style-tools";
    tools.setAttribute("role", "group");
    tools.ariaLabel = "Cell styles";
    tools.hidden = true;
    const controls = new Map();
    let working = false, locked = false;
    async function change(style) {
        if (working || locked) return;
        working = true;
        refresh();
        try { await apply(style); }
        finally { working = false; refresh(); }
    }

    const field = (key, label, tag = "input") => {
        const input = element(element(tools, "label", label), tag);
        controls.set(key, input);
        return input;
    };
    const bold = element(tools, "button", "B");
    bold.type = "button";
    bold.className = "sheet-style-bold";
    bold.title = bold.ariaLabel = "Bold";
    bold.onclick = () => change({bold: bold.getAttribute("aria-pressed") === "true" ? null : true});
    controls.set("bold", bold);
    for (const [key, title] of [["color", "Text"], ["background", "Fill"]]) {
        const input = field(key, title);
        input.type = "color";
        input.ariaLabel = title + " color";
        input.onchange = () => change({[key]: input.value});
    }
    const size = field("fontSize", "Size (pt)");
    Object.assign(size, {type: "number", min: "0", max: "72", step: "any", placeholder: "Default"});
    size.onchange = () => size.validity.valid ? change({fontSize: size.value ? Number(size.value) : null}) : refresh();
    const align = field("align", "Alignment", "select");
    for (const [value, label] of [["", "Default"], ["left", "Left"], ["center", "Center"], ["right", "Right"], ["mixed", "Mixed"]]) {
        const option = element(align, "option", label);
        option.value = value;
        option.disabled = value === "mixed";
    }
    align.onchange = () => change({align: align.value || null});
    const format = field("numberFormat", "Number format");
    format.placeholder = "General";
    format.maxLength = 18;
    format.title = "Use patterns like #,##0.00 or yyyy-mm-dd";
    format.setAttribute("list", "sheet-number-formats");
    const formats = element(tools, "datalist");
    formats.id = "sheet-number-formats";
    for (const pattern of ["0", "0.00", "#,##0", "#,##0.00", "yyyy-mm-dd"]) element(formats, "option").value = pattern;
    format.onchange = () => change({numberFormat: format.value.trim() || null});
    const reset = element(tools, "button", "Clear styles");
    reset.type = "button";
    reset.onclick = () => change(Object.fromEntries(styleKeys.map(key => [key, null])));
    const hint = element(tools, "span", "Select up to 4096 cells to style.");
    hint.hidden = true;

    function refresh() {
        if (tools.hidden) return;
        const {styles, editable, bounded} = selected();
        locked = !editable;
        hint.hidden = bounded;
        for (const [key, control] of controls) {
            const value = styles[0]?.[key];
            const mixed = styles.some(style => style?.[key] !== value);
            control.disabled = working || locked;
            control.dataset.state = mixed ? "mixed" : value == null ? "default" : "set";
            if (key === "bold") {
                control.setAttribute("aria-pressed", mixed ? "mixed" : String(value === true));
            } else if (key === "color" || key === "background") {
                control.value = !mixed && value ? value : key === "color" ? "#000000" : "#ffffff";
                control.title = control.ariaLabel + (mixed ? " (mixed)" : value ? " " + value : " (default)");
            } else if (key === "align") {
                control.value = mixed ? "mixed" : value ?? "";
            } else {
                control.value = mixed ? "" : value ?? "";
                control.placeholder = mixed ? "Mixed" : key === "numberFormat" ? "General" : "Default";
            }
        }
        reset.disabled = working || locked || !styles.some(style => styleKeys.some(key => style?.[key] != null));
    }
    function show(open) {
        tools.hidden = !open;
        toggle.setAttribute("aria-expanded", String(open));
        refresh();
    }
    toggle.onclick = () => show(tools.hidden);
    tools.onkeydown = event => {
        if (event.key !== "Escape") return;
        event.preventDefault();
        event.stopPropagation();
        show(false);
        toggle.focus();
    };
    return {refresh, close: () => show(false)};
}

export function sheetLinkNamePrompt(bar) {
    const dialog = element(bar, "dialog");
    dialog.className = "sheet-link-name-dialog";
    dialog.ariaLabel = "Name linked cell";
    const dismissButton = element(dialog, "button");
    dismissButton.type = "button";
    dismissButton.className = "icon-button sheet-link-name-close";
    dismissButton.title = dismissButton.ariaLabel = "Close naming prompt";
    dismissButton.append(icon("x"));
    const form = element(dialog, "form");
    form.className = "sheet-link-name";
    const label = element(form, "label");
    const question = element(label, "span");
    const input = element(label, "input");
    Object.assign(input, {required: true, spellcheck: false, maxLength: 255, placeholder: "Cell name"});
    const upgrade = element(form, "small", "Saving upgrades the linked sheet to Offish Sheet v2.");
    const save = element(form, "button", "Save");
    save.type = "submit";
    const status = element(form, "div");
    status.setAttribute("role", "status");
    let choice = null;

    function close() {
        choice = null;
        if (dialog.open) dialog.close();
    }
    function dismiss() {
        if (dismissButton.disabled) return;
        const current = choice;
        close();
        current?.focus();
    }
    dismissButton.onclick = dismiss;
    dialog.oncancel = event => {
        event.preventDefault();
        dismiss();
    };
    form.onsubmit = async event => {
        event.preventDefault();
        if (!choice || save.disabled || !input.value.trim()) return;
        const current = choice;
        input.disabled = save.disabled = dismissButton.disabled = true;
        status.textContent = "";
        try {
            await current.apply(input.value.trim());
            if (choice === current) {
                close();
                current.next();
            }
        } catch (error) {
            if (choice === current) status.textContent = String(error);
        } finally {
            if (choice === current) input.disabled = save.disabled = dismissButton.disabled = false;
        }
    };
    return {
        close,
        show(offer, actions) {
            choice = actions;
            question.textContent = "Use a name for " + offer.file + "!" + offer.address + "?";
            input.disabled = save.disabled = dismissButton.disabled = false;
            input.value = offer.name ?? "";
            upgrade.hidden = !offer.upgrade;
            status.textContent = "";
            if (!dialog.open) dialog.showModal();
            input.focus();
            input.select();
        },
    };
}
