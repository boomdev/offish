const workspaceOrder = ["files", "files-divider", "editor", "details-divider", "details"];
const paneStops = ["files", "editor", "details"];
const dividerStops = ["files-divider", "details-divider"];

export function detailsEntry(key, promptReady) {
    return key === "ArrowRight" && promptReady ? "prompt" : null;
}

export function paneDestination(current, last, key, toDivider = false) {
    if (key === "ArrowUp") return "menu";
    if (key === "ArrowDown") return current === "menu" ? last : null;
    if (key !== "ArrowLeft" && key !== "ArrowRight") return null;
    const index = workspaceOrder.indexOf(current);
    if (index < 0) return null;
    const stops = toDivider ? dividerStops : paneStops;
    const direction = key === "ArrowLeft" ? -1 : 1;
    for (let cursor = index + direction; cursor >= 0 && cursor < workspaceOrder.length; cursor += direction) {
        if (stops.includes(workspaceOrder[cursor])) return workspaceOrder[cursor];
    }
    return null;
}

export function tabCycleIndex(current, count, backward) {
    if (count < 2 || current < 0 || current >= count) return null;
    return (current + (backward ? -1 : 1) + count) % count;
}

export function ancestorFolders(path) {
    const parts = path.split("/");
    return parts.slice(0, -1).map((_, index) => parts.slice(0, index + 1).join("/"));
}
