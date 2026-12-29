export function workspaceOption(item, id, selected, pick, {folderOnly = false} = {}) {
    const button = document.createElement("button");
    button.type = "button";
    const path = item.label || item.path;
    const folderEnd = path.lastIndexOf("/");
    const detailPath = folderOnly ? path.slice(0, Math.max(0, folderEnd)) : path;
    const title = document.createElement("span");
    title.className = "workspace-option-name";
    title.textContent = item.name || path.split("/").at(-1);
    const showPath = detailPath && (folderOnly || detailPath !== title.textContent);
    button.append(title);
    if (showPath) {
        const detail = document.createElement("span");
        detail.className = "workspace-option-path";
        detail.textContent = detailPath;
        button.append(detail);
    }
    button.id = id;
    button.setAttribute("role", "option");
    button.setAttribute("aria-label", title.textContent);
    const kind = item.directory ? "folder" : "file";
    button.setAttribute("aria-description", showPath ? `${kind}, ${detailPath}` : kind);
    button.setAttribute("aria-selected", String(selected));
    button.tabIndex = -1;
    button.onmousedown = event => event.preventDefault();
    button.onclick = event => {
        event.preventDefault();
        pick(item);
    };
    return button;
}

export function highlightWorkspaceOption(list, input, index) {
    const active = list?.children[index];
    if (!input || !active) return;
    list.querySelector('[aria-selected="true"]')?.setAttribute("aria-selected", "false");
    active.setAttribute("aria-selected", "true");
    input.setAttribute("aria-activedescendant", active.id);
    const option = active.getBoundingClientRect();
    const box = list.getBoundingClientRect();
    if (option.top < box.top) list.scrollTop -= box.top - option.top;
    else if (option.bottom > box.top + list.clientHeight) list.scrollTop += option.bottom - box.top - list.clientHeight;
}
