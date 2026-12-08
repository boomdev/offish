export function pathInFolder(folder, name) {
    return folder ? folder + "/" + name : name;
}

export function displayPath(path, roots) {
    const index = path.indexOf("/");
    const key = index === -1 ? path : path.slice(0, index);
    const root = roots.find(entry => entry.name === key);
    return root?.label ? root.label + (index === -1 ? "" : path.slice(index)) : path;
}

export function workspaceFilePath(path, roots) {
    const separator = path.indexOf("/");
    const key = separator < 0 ? path : path.slice(0, separator);
    const root = roots.find(entry => entry.name === key)?.hint;
    if (!root) return null;
    return separator < 0 ? root : root.replace(/\/$/, "") + path.slice(separator);
}

export function matchingFileViews(path, views, roots) {
    const target = workspaceFilePath(path, roots);
    return views.filter(view => {
        if (view.path === path) return true;
        const file = workspaceFilePath(view.path, roots);
        return Boolean(target && file && file === target);
    });
}

export function editTargetSelection(path, views, roots) {
    const matches = matchingFileViews(path, views, roots);
    if (matches.some(view => view.blocked)) return undefined;
    const exact = matches.find(view => view.path === path);
    const source = exact ?? matches[0];
    return source ? {path, base: source.base} : {path};
}

export function reviewTarget(path, views, roots) {
    const matches = matchingFileViews(path, views, roots);
    return {blocked: matches.some(view => view.blocked), route: path};
}

export function renamedPath(path, from, to) {
    if (path === from) return to;
    return path.startsWith(from + "/") ? to + path.slice(from.length) : path;
}

export function remapOpenDocuments(documents, from, to) {
    const entries = [...documents].map(([path, item]) => [renamedPath(path, from, to), item]);
    if (new Set(entries.map(([path]) => path)).size !== entries.length) {
        throw new Error("Close the tab at the destination before renaming.");
    }
    return entries;
}

export function isMarkdown(path) {
    const name = path.split("/").at(-1);
    return /.+\.(?:md|markdown)$/i.test(name);
}

export function isPng(path) {
    return /.+\.png$/i.test(path.split("/").at(-1) ?? "");
}

export function isSvg(path) {
    return /.+\.svg$/i.test(path.split("/").at(-1) ?? "");
}

export function isDocx(path) {
    const name = path.split("/").at(-1) ?? "";
    return /.+\.docx$/i.test(name);
}

export function isPdf(path) {
    const name = path.split("/").at(-1) ?? "";
    return /.+\.pdf$/i.test(name);
}

export function folderImportActions(enabled) {
    return [
        {format: "docx", label: "Import DOCX…", disabled: !enabled},
        {format: "pdf", label: "Import PDF…", disabled: !enabled},
    ];
}

export function fileImportAction(kind, path) {
    if (kind === "docx") return {format: "docx", label: "Import DOCX…"};
    if (isPdf(path)) return {format: "pdf", label: "Import PDF…"};
    return null;
}

export function defaultBundleName(path) {
    const file = path.split("/").at(-1) ?? "";
    const stem = file.replace(/\.(?:docx|pdf)$/i, "");
    return stem && stem !== file ? stem : "imported-document";
}

export function importBundleName(value) {
    const name = value.trim();
    if (!name || /[\\/\0]/.test(name) || name === "." || name === ".." || name.startsWith(".offish-save-")) {
        throw new Error("Enter a single new folder name.");
    }
    return name;
}

export function searchSelection(doc, {line: number, column, matched}) {
    const line = doc.line(Math.min(number, doc.lines));
    const anchor = line.from + column;
    const head = anchor + matched.length;
    if (line.number !== number || head > line.to || doc.sliceString(anchor, head) !== matched) {
        return {anchor: line.from};
    }
    return {anchor, head};
}

export function treeCommand(rows, index, key, shift = false, actionFocused = false) {
    const row = rows[index];
    if (!row || row.disabled) return null;
    if (key === "ArrowUp" || key === "ArrowDown") {
        const step = key === "ArrowUp" ? -1 : 1;
        for (let next = index + step; next >= 0 && next < rows.length; next += step) {
            if (!rows[next].disabled) return {kind: "focus", path: rows[next].path};
        }
        return {kind: "stay"};
    }
    if (key === "ArrowLeft") {
        if (row.expanded) return {kind: "activate"};
        const parent = row.path.slice(0, Math.max(0, row.path.lastIndexOf("/")));
        return parent ? {kind: "focus", path: parent} : {kind: "stay"};
    }
    if (key === "ArrowRight") {
        if (row.expanded === false) return {kind: "activate"};
        const child = rows.find((next, at) => at > index && !next.disabled &&
            next.path.startsWith(row.path + "/") && !next.path.slice(row.path.length + 1).includes("/"));
        return row.expanded && child ? {kind: "focus", path: child.path} : {kind: "stay"};
    }
    if (key === "Enter") return actionFocused ? null : {kind: "activate"};
    if (key === "ContextMenu" || key === "F10" && shift) return {kind: "menu"};
    if (row.root) return null;
    if (key === "Delete") return {kind: shift ? "delete" : "trash"};
    if (key === "F2") return {kind: "rename"};
    return null;
}

export function gitRowLabel(name, entry) {
    const parts = [name];
    if (entry?.branch) parts.push(`branch ${entry.branch}`);
    if (entry?.git && entry.git !== "unavailable") parts.push(entry.git);
    return parts.join(", ");
}
