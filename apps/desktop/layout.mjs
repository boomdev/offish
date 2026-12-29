const filesMin = 145;
const detailsMin = 165;
const editorMin = 280;
const openDividers = 2;

export function paneWidth(total, pane, other, requested, dividerSpace = openDividers) {
    const min = pane === "files" ? filesMin : detailsMin;
    const max = Math.max(min, Math.floor(total - other - editorMin - dividerSpace));
    return {min, max, width: Math.max(min, Math.min(max, Math.round(requested)))};
}

export function fitPanes(total, files, details, hidden = {}, dividerSpace = openDividers) {
    files = hidden.files ? 0 : paneWidth(total, "files", hidden.details ? 0 : detailsMin, files, dividerSpace).width;
    details = hidden.details ? 0 : paneWidth(total, "details", files, details, dividerSpace).width;
    return {files, details};
}

export function toggleSidePane({hidden}, pane) {
    return {hidden: {...hidden, [pane]: !hidden[pane]}, beforeFocus: null};
}

export function toggleFocusMode({hidden, beforeFocus}) {
    return hidden.files && hidden.details
        ? {hidden: beforeFocus ?? {}, beforeFocus: null}
        : {hidden: {files: true, details: true}, beforeFocus: hidden};
}
