import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import test from "node:test";
import {activeTheme, defaultThemes, readAppearance} from "../theme.mjs";

const stylesheet = readFileSync(new URL("../web/offish.css", import.meta.url), "utf8");
const defaults = defaultThemes({
    getPropertyValue: key => stylesheet.match(new RegExp(`^  ${key}: ([^;]+);`, "m"))[1],
});
const omarchy = {palette: {colors: {
    mode: "light",
    background: "#211b1b",
    foreground: "#e6d9db",
    accent: "#f38d70",
    selection: "#403e41",
}}};

test("the base follows the system except when an Omarchy palette is applicable", () => {
    const appearance = readAppearance(null);
    assert.deepEqual(activeTheme(defaults, "dark", null, appearance), {scheme: "dark", values: defaults.dark});
    const theme = activeTheme(defaults, "dark", omarchy, appearance);
    assert.equal(theme.scheme, "light");
    assert.equal(theme.values.accent, "#f38d70");
    assert.equal(theme.values.selection, "#403e41");
    assert.deepEqual(activeTheme(defaults, "dark", omarchy, {...appearance, useOffish: true}), {
        scheme: "dark", values: defaults.dark,
    });
});

test("legacy Omarchy palettes work and an unreadable palette falls back to the system", () => {
    const legacy = {palette: {legacy_light: true, colors: {color0: "#211b1b", color7: "#e6d9db", color4: "#f38d70"}}};
    assert.equal(activeTheme(defaults, "dark", legacy, {}).scheme, "light");
    assert.equal(activeTheme(defaults, "dark", legacy, {}).values.accent, "#f38d70");
    assert.deepEqual(activeTheme(defaults, "dark", {palette: null}, {}), {scheme: "dark", values: defaults.dark});
});

test("a saved copy is independent of its source and can be disabled and re-enabled", () => {
    const base = activeTheme(defaults, "dark", omarchy, {});
    const custom = {...base, values: {...base.values, accent: "#123456", "font-size": 19}};
    const disabled = readAppearance(JSON.stringify({custom, useCustom: false}));
    assert.equal(activeTheme(defaults, "dark", omarchy, disabled).values.accent, "#f38d70");
    const enabled = {...disabled, useCustom: true, useOffish: true};
    assert.deepEqual(activeTheme(defaults, "dark", null, enabled), custom);
    assert.equal(base.values.accent, "#f38d70");
    assert.equal(defaults.light["font-size"], 15);
});

test("older or malformed custom values fall back to their scheme's defaults", () => {
    const appearance = {useCustom: true, custom: {scheme: "dark", values: {
        accent: "#123456", "font-size": -2, "ui-font": "var(--unknown)",
    }}};
    const {values} = activeTheme(defaults, "light", null, appearance);
    assert.deepEqual(values, {...defaults.dark, accent: "#123456"});
    assert.deepEqual(readAppearance("{"), {});
});
