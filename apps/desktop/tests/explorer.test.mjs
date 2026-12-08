import assert from "node:assert/strict";
import test from "node:test";
import {Text} from "@codemirror/state";
import {defaultBundleName, displayPath, editTargetSelection, fileImportAction, folderImportActions, gitRowLabel, importBundleName, isDocx, isMarkdown, isPdf, isPng, isSvg, matchingFileViews, remapOpenDocuments, reviewTarget, searchSelection, treeCommand, workspaceFilePath} from "../explorer.mjs";

test("search jumps use UTF-16 editor offsets and validate the actual open text", () => {
    const hit = {line: 2, column: 3, matched: "NÉEDLE"};
    const doc = Text.of(["first", "😀 NÉEDLE more"]);
    assert.deepEqual(searchSelection(doc, hit), {anchor: 9, head: 15});
    assert.deepEqual(searchSelection(Text.of(["first", "draft text"]), hit), {anchor: 6});
    assert.deepEqual(searchSelection(Text.of(["draft only"]), {...hit, line: 10}), {anchor: 0});
});

test("git rows name the branch and file state without calling a missing git unavailable", () => {
    assert.equal(gitRowLabel("pilot", {branch: "main"}), "pilot, branch main");
    assert.equal(gitRowLabel("tracked.md", {git: "changed"}), "tracked.md, changed");
    assert.equal(gitRowLabel("added.md", {git: "added"}), "added.md, added");
    assert.equal(gitRowLabel("loose.md", {git: "untracked"}), "loose.md, untracked");
    assert.equal(gitRowLabel("notes", {git: "unavailable"}), "notes");
    assert.equal(gitRowLabel("plain.md", {}), "plain.md");
});

test("root labels are shown without exposing routing IDs", () => {
    const roots = [{name: "root-0", label: "Notes"}, {name: "root-1", label: "Project"}];
    assert.equal(displayPath("root-0/brief.md", roots), "Notes/brief.md");
    assert.equal(displayPath("root-1/brief.md", roots), "Project/brief.md");
    assert.equal(displayPath("root-1", roots), "Project");
});

test("overlapping roots resolve both tab paths to the same file", () => {
    const roots = [{name: "root-0", hint: "/"}, {name: "root-1", hint: "/documents"}];
    assert.equal(workspaceFilePath("root-0/documents/notes.md", roots), "/documents/notes.md");
    assert.equal(workspaceFilePath("root-1/notes.md", roots), "/documents/notes.md");
    assert.equal(workspaceFilePath("root-1", roots), "/documents");
});

test("a clean exact tab does not mask a dirty alias, and review stays on the approved route", () => {
    const roots = [
        {name: "root-0", hint: "/workspace"},
        {name: "root-1", hint: "/workspace/nested"},
    ];
    const approved = "root-0/nested/brief.md";
    const alias = "root-1/brief.md";
    assert.equal(workspaceFilePath(approved, roots), workspaceFilePath(alias, roots));
    assert.notEqual(approved.slice(approved.indexOf("/") + 1), alias.slice(alias.indexOf("/") + 1));
    const views = [
        {path: approved, base: "saved", blocked: false},
        {path: alias, base: "saved", blocked: true},
        {path: "root-0/other.md", base: "saved", blocked: true},
    ];
    assert.deepEqual(matchingFileViews(approved, views, roots).map(view => view.path), [approved, alias]);
    assert.equal(editTargetSelection(approved, views, roots), undefined);
    assert.deepEqual(reviewTarget(approved, views, roots), {blocked: true, route: approved});

    const clean = views.map(view => view.path === alias ? {...view, blocked: false} : view);
    assert.deepEqual(editTargetSelection(approved, clean, roots), {path: approved, base: "saved"});
    assert.deepEqual(reviewTarget(alias, clean, roots), {blocked: false, route: alias});
    assert.deepEqual(editTargetSelection(alias, [{path: approved, base: "saved", blocked: false}], roots),
        {path: alias, base: "saved"});

    const duringTurn = clean.map(view => view.path === alias ? {...view, blocked: true} : view);
    assert.equal(reviewTarget(approved, duringTurn, roots).blocked, true);
    assert.equal(reviewTarget(approved, duringTurn, roots).route, approved);
});

test("workspace roots can expand and collapse but cannot be renamed or deleted", () => {
    const rows = [{path: "root-0", root: true, expanded: false}, {path: "root-1", root: true, expanded: true}];
    assert.deepEqual(treeCommand(rows, 0, "ArrowRight"), {kind: "activate"});
    assert.deepEqual(treeCommand(rows, 0, "ArrowDown"), {kind: "focus", path: "root-1"});
    assert.deepEqual(treeCommand(rows, 1, "ArrowLeft"), {kind: "activate"});
    assert.deepEqual(treeCommand(rows, 0, "ContextMenu"), {kind: "menu"});
    assert.deepEqual(treeCommand(rows, 0, "F10", true), {kind: "menu"});
    for (const key of ["Delete", "F2"]) {
        assert.equal(treeCommand(rows, 0, key), null);
    }
});

test("Enter on a focused folder action is left to the button", () => {
    const rows = [{path: "root-0/Notes", expanded: false}];
    assert.equal(treeCommand(rows, 0, "Enter", false, true), null);
    assert.deepEqual(treeCommand(rows, 0, "Enter"), {kind: "activate"});
});

test("folder rename retains the very same live drafts for descendants", () => {
    const draft = {text: "pending", base: {revision: "abc"}};
    const other = {text: "unchanged"};
    const docs = new Map([["Notes/sub/file.md", draft], ["Notes-old/file.md", other]]);
    const next = new Map(remapOpenDocuments(docs, "Notes", "Archive"));
    assert.equal(next.get("Archive/sub/file.md"), draft);
    assert.equal(next.get("Notes-old/file.md"), other);
    assert.equal(docs.get("Notes/sub/file.md"), draft);
});

test("destination tab collision must be resolved before a file rename", () => {
    const docs = new Map([["original.md", {}], ["existing.md", {}]]);
    assert.throws(() => remapOpenDocuments(docs, "original.md", "existing.md"), /Close the tab/);
});

test("moves keep the same draft object across parent folders", () => {
    const draft = {text: "pending", base: {revision: "abc"}};
    const docs = new Map([["Notes/brief.md", draft]]);
    const destination = new Map(remapOpenDocuments(docs, "Notes/brief.md", "Archive/brief.md"));
    assert.equal(destination.get("Archive/brief.md"), draft);
    assert.ok(!destination.has("Notes/brief.md"));
});

test("DOCX files stay distinct from editable Markdown and need a single folder name", () => {
    assert.equal(isPng("root-0/Notes/Image.PNG"), true);
    assert.equal(isPng("root-0/Notes/Image.png.md"), false);
    assert.equal(isSvg("root-0/Notes/Diagram.SVG"), true);
    assert.equal(isSvg("root-0/Notes/Diagram.svg.md"), false);
    assert.equal(isDocx("root-0/Notes/Pilot.DOCX"), true);
    assert.equal(isDocx("root-0/notes.md"), false);
    assert.equal(isPdf("root-1/incoming/Scan.PDF"), true);
    assert.equal(isPdf("root-0/notes.md"), false);
    assert.equal(isMarkdown("root-0/Notes/Pilot.DOCX"), false);
    assert.equal(defaultBundleName("root-0/Notes/Pilot.DOCX"), "Pilot");
    assert.equal(defaultBundleName("root-1/incoming/Scan.PDF"), "Scan");
    assert.equal(defaultBundleName("file.txt"), "imported-document");
    assert.deepEqual(folderImportActions(true).map(action => action.label), ["Import DOCX…", "Import PDF…"]);
    assert.equal(folderImportActions(false)[1].disabled, true);
    assert.deepEqual(fileImportAction("docx", "root-0/brief.DOCX"), {format: "docx", label: "Import DOCX…"});
    assert.deepEqual(fileImportAction("reference", "root-1/spec.PDF"), {format: "pdf", label: "Import PDF…"});
    assert.equal(fileImportAction("markdown", "root-0/notes.md"), null);
    assert.equal(importBundleName("  brief  "), "brief");
    assert.throws(() => importBundleName("../outside"), /single new folder name/);
    assert.throws(() => importBundleName(".offish-save-draft"), /single new folder name/);
});

test("tree arrows skip unsupported rows and follow visible hierarchy", () => {
    const rows = [
        {path: "Notes", expanded: true}, {path: "Notes/link", disabled: true},
        {path: "Notes/a.md"}, {path: "Archive", expanded: false},
    ];
    assert.deepEqual(treeCommand(rows, 0, "ArrowDown"), {kind: "focus", path: "Notes/a.md"});
    assert.deepEqual(treeCommand(rows, 2, "ArrowUp"), {kind: "focus", path: "Notes"});
    assert.deepEqual(treeCommand(rows, 0, "ArrowRight"), {kind: "focus", path: "Notes/a.md"});
    assert.deepEqual(treeCommand(rows, 2, "ArrowLeft"), {kind: "focus", path: "Notes"});
    assert.deepEqual(treeCommand(rows, 0, "ArrowLeft"), {kind: "activate"});
    assert.deepEqual(treeCommand(rows, 3, "ArrowRight"), {kind: "activate"});
});

test("editing and deletion keys dispatch distinct tree actions", () => {
    const rows = [{path: "draft.md"}];
    for (const [key, shift, kind] of [
        ["Enter", false, "activate"], ["F2", false, "rename"],
        ["Delete", false, "trash"], ["Delete", true, "delete"], ["F10", true, "menu"],
    ]) {
        assert.deepEqual(treeCommand(rows, 0, key, shift), {kind});
    }
});
