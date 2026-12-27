// Safe chat formatting. Nodes are built by the caller, so message text never becomes HTML.

const INLINE = /`([^`]+)`|\[([^\]\n]+)\](?!\()|\*\*([^*]+)\*\*|\*([^*]+)\*/g;

export function formatParts(text) {
    const parts = [];
    const lines = String(text ?? "").split("\n");
    let inFence = false;
    const code = [];
    const finishFence = () => {
        parts.push({type: "codeblock", text: code.join("\n")});
        code.length = 0;
        inFence = false;
    };
    for (const line of lines) {
        if (inFence) {
            if (line.startsWith("```")) finishFence();
            else code.push(line);
            continue;
        }
        if (parts.length) parts.push({type: "break"});
        if (line.startsWith("```")) {
            inFence = true;
            continue;
        }
        parts.push(...inlineParts(line));
    }
    if (inFence) {
        if (parts.length) parts.push({type: "break"});
        finishFence();
    }
    return parts.filter(part => part.type === "break" || part.text !== "");
}

function inlineParts(line) {
    const parts = [];
    let cursor = 0;
    for (const match of line.matchAll(INLINE)) {
        if (match.index > cursor) pushPart(parts, {type: "text", text: line.slice(cursor, match.index)});
        if (match[1] != null) pushPart(parts, {type: "code", text: match[1]});
        else if (match[2] != null) pushPart(parts, citationPart(match[2]));
        else if (match[3] != null) pushPart(parts, {type: "strong", text: match[3]});
        else pushPart(parts, {type: "em", text: match[4]});
        cursor = match.index + match[0].length;
    }
    if (cursor < line.length) pushPart(parts, {type: "text", text: line.slice(cursor)});
    return parts;
}

function pushPart(parts, part) {
    const last = parts.at(-1);
    if (part.type === "text" && last?.type === "text") last.text += part.text;
    else parts.push(part);
}

function citationPart(body) {
    const source = /^Source ([1-9]\d*)$/.exec(body);
    if (source) return {type: "source", index: Number(source[1]) - 1, text: `[${body}]`};
    const selection = /^(.*) l(\d+)$/.exec(body);
    if (selection && selection[1].includes("/")) return {type: "pill", text: `${selection[1]} · ${selection[2]}`};
    if ((body.endsWith("/") && body.slice(0, -1).includes("/")) || (body.includes("/") && !body.endsWith("/"))) {
        return {type: "pill", text: body};
    }
    return {type: "text", text: `[${body}]`};
}

export function fillFormatted(element, text, sourceButton) {
    const doc = element.ownerDocument ?? document;
    const nodes = [];
    for (const part of formatParts(text)) {
        if (part.type === "break") {
            nodes.push(doc.createElement("br"));
            continue;
        }
        if (part.type === "source") {
            const button = sourceButton?.(part.index);
            if (button) {
                nodes.push(button);
                continue;
            }
        }
        const node = doc.createElement(part.type === "strong" ? "strong" : part.type === "em" ? "em" : part.type === "code" || part.type === "codeblock" ? "code" : "span");
        if (part.type === "pill") node.className = "conversation-pill";
        if (part.type === "codeblock") node.className = "conversation-codeblock";
        if (sourceButton && (part.type === "strong" || part.type === "em") && part.text.includes("[Source ")) {
            fillFormatted(node, part.text, sourceButton);
        } else node.textContent = part.text;
        nodes.push(node);
    }
    element.replaceChildren(...nodes);
}
