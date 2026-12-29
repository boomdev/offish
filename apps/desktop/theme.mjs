const storageKey = "offish.appearance";
const color = /^#[0-9a-f]{6}$/i;
const font = /^[\p{L}\p{M}\p{N}\s"',_-]{1,160}$/u;
const isScheme = value => value === "light" || value === "dark";

const properties = [
    {key: "ui-font", label: "Interface font stack", type: "text"},
    {key: "mono-font", label: "Monospace font stack", type: "text"},
    {key: "font-size", label: "Base font size (px)", type: "number", min: 10, max: 24},
    {key: "control-radius", label: "Button corner radius (px)", type: "number", min: 0, max: 24},
];
const colors = Object.entries({
    text: "Text",
    background: "Workspace",
    surface: "Surfaces",
    line: "Borders",
    accent: "Accent",
    rail: "Sidebars and tabs",
    hover: "Hover",
    muted: "Secondary text",
    header: "Title bar",
    selection: "Text selection",
    "removal-line": "Strikethrough",
    "removal-bg": "Removed text background",
    "removal-text": "Removed text",
    "addition-bg": "Added text background",
    "addition-text": "Added text",
    "picker-bg": "Picker background",
    "picker-active": "Picker selection",
    "diff-removal": "Diff removal",
    "diff-addition": "Diff addition",
    danger: "Errors and deletions",
    "sheet-error": "Spreadsheet errors",
    comment: "Comment highlight",
    insertion: "Inline additions",
}).map(([key, label]) => ({key, label, type: "color"}));
const fields = [...properties, ...colors];

function validValue(field, value) {
    if (field.type === "number") return typeof value === "number" && value >= field.min && value <= field.max;
    if (typeof value !== "string") return false;
    if (field.type === "color") return color.test(value);
    return font.test(value) && (globalThis.CSS?.supports("font-family", value) ?? true);
}

export function defaultThemes(style) {
    const light = {};
    const dark = {};
    for (const field of fields) {
        const value = style.getPropertyValue(`--${field.key}`).trim();
        if (field.type === "color") {
            // The CSS defaults use light-dark() with one hex color for each scheme.
            const [day, night] = value.match(/#[0-9a-f]{6}/gi);
            light[field.key] = day;
            dark[field.key] = night;
        } else {
            light[field.key] = dark[field.key] = field.type === "number" ? parseFloat(value) : value;
        }
    }
    return {light, dark};
}

export function readAppearance(serialized) {
    let saved;
    try { saved = JSON.parse(serialized); } catch { return {}; }
    return {
        useOffish: saved?.useOffish === true,
        useCustom: saved?.useCustom === true,
        custom: isScheme(saved?.custom?.scheme) ? saved.custom : null,
    };
}

function mix(background, foreground, amount) {
    const rgb = hex => [1, 3, 5].map(offset => parseInt(hex.slice(offset, offset + 2), 16));
    const end = rgb(foreground);
    const channels = rgb(background).map((start, index) => Math.round(start + (end[index] - start) * amount));
    return "#" + channels.map(channel => channel.toString(16).padStart(2, "0")).join("");
}

function omarchyTheme(defaults, {colors: palette, legacy_light: legacyLight}) {
    const pick = (...keys) => keys.map(key => palette[key]).find(value => typeof value === "string" && color.test(value));
    const background = pick("background", "bg", "color0");
    const text = pick("foreground", "fg", "color7");
    if (!background || !text) return null;
    const explicit = [palette.mode, palette.theme_type].find(isScheme);
    const bright = [1, 3, 5].reduce((sum, offset) => sum + parseInt(background.slice(offset, offset + 2), 16), 0) > 382;
    const scheme = explicit ?? (legacyLight || bright ? "light" : "dark");
    const base = defaults[scheme];
    const accent = pick("accent", "blue", "color4") ?? base.accent;
    const surface = pick("lighter_background", "lighter_bg") ?? mix(background, text, .06);
    const rail = pick("dark_background", "dark_bg") ?? background;
    const selection = pick("selection", "selection_background") ?? mix(surface, accent, .24);
    const red = pick("red", "color1") ?? base.danger;
    const green = pick("green", "color2") ?? base.insertion;
    const yellow = pick("yellow", "color3") ?? accent;
    return {scheme, values: {
        ...base, text, background, surface, accent, rail, selection,
        line: pick("muted", "dark_foreground", "dark_fg", "color8") ?? mix(surface, text, .26),
        hover: selection,
        muted: mix(surface, text, .78),
        header: pick("darker_background", "darker_bg") ?? rail,
        "picker-bg": rail,
        "picker-active": selection,
        "removal-line": red,
        "removal-bg": mix(surface, red, .14),
        "removal-text": mix(text, red, .35),
        "addition-bg": mix(surface, green, .14),
        "addition-text": mix(text, green, .35),
        "diff-removal": mix(surface, red, .20),
        "diff-addition": mix(surface, green, .20),
        danger: red,
        "sheet-error": red,
        comment: mix(surface, yellow, .26),
        insertion: green,
    }};
}

export function activeTheme(defaults, systemScheme, omarchy, appearance) {
    const custom = appearance.custom;
    if (appearance.useCustom && custom) {
        const values = {...defaults[custom.scheme]};
        for (const field of fields) {
            const value = custom.values?.[field.key];
            if (validValue(field, value)) values[field.key] = value;
        }
        return {scheme: custom.scheme, values};
    }
    if (omarchy?.palette && !appearance.useOffish) {
        const theme = omarchyTheme(defaults, omarchy.palette);
        if (theme) return theme;
    }
    return {scheme: systemScheme, values: {...defaults[systemScheme]}};
}

export function setupThemes(invoke) {
    const root = document.documentElement;
    const defaults = defaultThemes(getComputedStyle(root));
    const system = matchMedia("(prefers-color-scheme: dark)");
    const systemScheme = () => system.matches ? "dark" : "light";
    let appearance = readAppearance(localStorage.getItem(storageKey));
    let omarchy;
    let applied;

    function render() {
        const theme = activeTheme(defaults, systemScheme(), omarchy, appearance);
        if (theme.scheme !== applied?.scheme) root.style.colorScheme = theme.scheme;
        for (const field of fields) {
            const value = theme.values[field.key];
            if (value !== applied?.values[field.key]) {
                root.style.setProperty(`--${field.key}`, field.type === "number" ? `${value}px` : value);
            }
        }
        applied = theme;
    }

    const offishLabel = document.getElementById("settings-offish-theme-label");
    const offishToggle = document.getElementById("settings-offish-theme");
    const customToggle = document.getElementById("settings-custom-theme");
    const openEditor = document.getElementById("settings-edit-theme");
    const dialog = document.getElementById("theme-editor");
    const form = document.getElementById("theme-editor-form");
    const error = document.getElementById("theme-editor-error");
    const inputs = new Map();
    for (const field of fields) {
        const label = document.createElement("label");
        const input = document.createElement("input");
        input.type = field.type;
        input.required = true;
        if (field.type === "number") {
            input.min = field.min;
            input.max = field.max;
            input.step = "any";
        } else if (field.type === "text") {
            input.maxLength = 160;
        }
        label.append(field.label, input);
        form.querySelector(field.type === "color" ? ".theme-editor-colors" : ".theme-editor-properties").append(label);
        inputs.set(field.key, input);
    }

    function save(next) {
        localStorage.setItem(storageKey, JSON.stringify(next));
        appearance = next;
        render();
    }

    openEditor.onclick = () => {
        form.elements.namedItem("scheme").value = applied.scheme;
        for (const [key, input] of inputs) input.value = applied.values[key];
        error.textContent = "";
        dialog.showModal();
    };
    document.getElementById("theme-editor-cancel").onclick = () => dialog.close();
    dialog.addEventListener("close", () => openEditor.focus());
    form.onsubmit = event => {
        event.preventDefault();
        const values = {};
        for (const field of fields) {
            const input = inputs.get(field.key);
            const value = field.type === "number" ? input.valueAsNumber : input.value.trim();
            if (!validValue(field, value)) {
                error.textContent = `Enter a valid value for ${field.label.toLowerCase()}.`;
                input.focus();
                return;
            }
            values[field.key] = value;
        }
        try {
            save({...appearance, useCustom: true, custom: {scheme: form.elements.namedItem("scheme").value, values}});
        } catch {
            error.textContent = "Could not save your theme.";
            return;
        }
        customToggle.disabled = false;
        customToggle.checked = true;
        dialog.close();
    };

    let reading;
    function refreshOmarchy() {
        reading ??= invoke("desktop_theme").then(result => {
            omarchy = result;
            offishLabel.hidden = !omarchy;
            render();
        }).catch(() => {}).finally(() => { reading = null; });
        return reading;
    }

    system.addEventListener("change", render);
    render();
    const initial = refreshOmarchy();
    initial.then(() => {
        if (omarchy) {
            setInterval(() => {
                if (!document.hidden && !appearance.useOffish && !appearance.useCustom) refreshOmarchy();
            }, 3000);
            document.addEventListener("visibilitychange", () => {
                if (!document.hidden && !appearance.useOffish && !appearance.useCustom) refreshOmarchy();
            });
        }
    });

    return {
        async openSettings() {
            await initial;
            if (omarchy) await refreshOmarchy();
            offishToggle.checked = appearance.useOffish === true;
            customToggle.disabled = !appearance.custom;
            customToggle.checked = Boolean(appearance.custom && appearance.useCustom);
        },
        saveSettings() {
            const useOffish = omarchy ? offishToggle.checked : appearance.useOffish;
            const useCustom = Boolean(appearance.custom && customToggle.checked);
            if (useOffish === appearance.useOffish && useCustom === appearance.useCustom) return;
            save({...appearance, useOffish, useCustom});
            if (omarchy && !useOffish && !useCustom) refreshOmarchy();
        },
    };
}
