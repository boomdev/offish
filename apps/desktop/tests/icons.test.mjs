import assert from "node:assert/strict";
import test from "node:test";
import { ICONS, fileIconName } from "../icons.mjs";

const EXPECTED = [
  "pencil-simple",
  "trash-simple",
  "clock-counter-clockwise",
  "copy",
  "plus",
  "chats-circle",
  "check",
  "checks",
  "chain",
  "comment",
  "dots-three",
  "x",
  "x-circle",
  "caret-right",
  "caret-down",
  "paper-plane-right",
  "sliders",
  "stop",
  "file-plus",
  "folder-plus",
  "file-md",
  "file-doc",
  "file-pdf",
  "file-png",
  "file-svg",
  "file-csv",
  "file-sheet",
  "file-image",
  "file",
  "file-x",
  "folder",
  "folder-open",
];

test("fileIconName maps kinds and reference extensions", () => {
  const cases = [
    ["notes", "folder", false, "folder"],
    ["notes", "folder", true, "folder-open"],
    ["root-0", "root", false, "folder"],
    ["root-0", "root", true, "folder-open"],
    ["notes/brief.md", "markdown", false, "file-md"],
    ["notes/budget.sheet", "sheet", false, "file-sheet"],
    ["notes/brief.docx", "docx", false, "file-doc"],
    ["notes/missing.md", "unavailable", false, "file-x"],
    ["refs/spec.PDF", "reference", false, "file-pdf"],
    ["refs/diagram.Png", "reference", false, "file-png"],
    ["refs/mark.SVG", "reference", false, "file-svg"],
    ["refs/table.Csv", "reference", false, "file-csv"],
    ["refs/photo.JPG", "reference", false, "file-image"],
    ["refs/photo.JPEG", "reference", false, "file-image"],
    ["refs/anim.GIF", "reference", false, "file-image"],
    ["refs/shot.WEBP", "reference", false, "file-image"],
    ["refs/archive.tar.gz", "reference", false, "file"],
    ["refs/README", "reference", false, "file"],
    ["refs/notes.", "reference", false, "file"],
    [undefined, "reference", false, "file"],
    ["notes/data.bin", "unsupported", false, "file"],
    ["notes/data.bin", "other", false, "file"],
    ["notes/data.bin", undefined, false, "file"],
  ];
  for (const [path, kind, expanded, name] of cases) {
    const actual = fileIconName(path, kind, expanded);
    assert.equal(actual, name, `${kind} ${path}`);
    assert.equal(Object.hasOwn(ICONS, actual), true, actual);
  }
});

test("ICONS contains the pinned Phosphor set and Offish icons", () => {
  assert.deepEqual(Object.keys(ICONS), [...EXPECTED].sort());
});
