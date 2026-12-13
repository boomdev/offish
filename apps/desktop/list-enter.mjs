// Enter inside a Markdown list while Preview is showing.

const LIST = /^([ \t]*)([-*+]|\d+\.) (.*)$/;

function parseList(line) {
    const match = LIST.exec(line);
    if (!match) return null;
    const marker = match[2];
    const ordered = marker.endsWith(".");
    return {
        indent: match[1],
        marker,
        ordered,
        number: ordered ? Number(marker.slice(0, -1)) : null,
        content: match[3],
    };
}

function leadingWhitespace(line) {
    return /^[ \t]*/.exec(line)[0];
}

function splitLines(text, lineBreak) {
    return text === "" ? [""] : text.split(lineBreak);
}

function locate(text, caret, lineBreak) {
    const lines = splitLines(text, lineBreak);
    let start = 0;
    for (let index = 0; index < lines.length; index++) {
        const end = start + lines[index].length;
        if (caret <= end || index === lines.length - 1) return {lines, index, start};
        start = end + lineBreak.length;
    }
    return {lines, index: 0, start: 0};
}

function offsetOf(lines, index, column, lineBreak) {
    let pos = 0;
    for (let i = 0; i < index; i++) pos += lines[i].length + lineBreak.length;
    return pos + column;
}

function parentItem(lines, index, indent) {
    for (let i = index - 1; i >= 0; i--) {
        const line = lines[i];
        if (line.trim() === "") continue;
        const item = parseList(line);
        if (!item) break;
        if (item.indent.length < indent.length && indent.startsWith(item.indent)) return item;
    }
    return null;
}

function shallowerIndent(indent) {
    if (indent.endsWith("\t")) return indent.slice(0, -1);
    if (indent.endsWith("  ")) return indent.slice(0, -2);
    return indent.slice(0, -1);
}

function markerFor(item, number) {
    return item.ordered ? `${number}. ` : `${item.marker} `;
}

function renumber(lines, index, indent, number) {
    let next = number;
    for (let i = index; i < lines.length; i++) {
        const line = lines[i];
        if (line.trim() === "") break;
        const item = parseList(line);
        if (!item) break;
        if (item.indent.length > indent.length && item.indent.startsWith(indent)) continue;
        if (item.indent !== indent || !item.ordered) break;
        lines[i] = `${indent}${next}. ${item.content}`;
        next++;
    }
}

function nestedBlockEnd(lines, index, indent) {
    let i = index + 1;
    while (i < lines.length) {
        const line = lines[i];
        if (line.trim() === "") {
            let next = i + 1;
            while (next < lines.length && lines[next].trim() === "") next++;
            if (next >= lines.length) break;
            const deeper = leadingWhitespace(lines[next]);
            if (deeper.length > indent.length && deeper.startsWith(indent)) {
                i = next;
                continue;
            }
            break;
        }
        const deeper = leadingWhitespace(line);
        if (deeper.length > indent.length && deeper.startsWith(indent)) {
            i++;
            continue;
        }
        break;
    }
    return i;
}

function replacement(before, after, caret) {
    if (before === after) return null;
    let prefix = 0;
    const prefixLimit = Math.min(before.length, after.length, caret);
    while (prefix < prefixLimit && before[prefix] === after[prefix]) prefix++;
    let suffix = 0;
    while (
        suffix < before.length - prefix &&
        suffix < after.length - caret &&
        before[before.length - 1 - suffix] === after[after.length - 1 - suffix]
    ) suffix++;
    return {
        from: prefix,
        to: before.length - suffix,
        insert: after.slice(prefix, after.length - suffix),
        caret,
    };
}

export function listTab(text, caret, lineBreak = "\n") {
    if (caret < 0 || caret > text.length) return null;
    const located = locate(text, caret, lineBreak);
    const item = parseList(located.lines[located.index]);
    if (!item || item.content !== "") return null;
    const lines = located.lines;
    lines[located.index] = `  ${lines[located.index]}`;
    const written = parseList(lines[located.index]);
    const column = written.indent.length + written.marker.length + 1;
    return replacement(text, lines.join(lineBreak), offsetOf(lines, located.index, column, lineBreak));
}

export function listEnter(text, caret, lineBreak = "\n") {
    if (caret < 0 || caret > text.length) return null;
    const located = locate(text, caret, lineBreak);
    const lines = located.lines;
    const index = located.index;
    const item = parseList(lines[index]);
    if (!item) return null;
    const contentFrom = item.indent.length + item.marker.length + 1;
    const local = caret - located.start;

    if (item.content === "") {
        if (item.indent === "") {
            lines[index] = "";
            return replacement(text, lines.join(lineBreak), located.start);
        }
        const parent = parentItem(lines, index, item.indent);
        if (parent) {
            if (parent.ordered) {
                lines[index] = `${parent.indent}${parent.number + 1}. `;
                renumber(lines, index, parent.indent, parent.number + 1);
            } else {
                lines[index] = `${parent.indent}${parent.marker} `;
            }
        } else {
            const indent = shallowerIndent(item.indent);
            lines[index] = `${indent}${markerFor(item, item.number)}`;
        }
        const written = parseList(lines[index]);
        const column = written.indent.length + written.marker.length + 1;
        return replacement(text, lines.join(lineBreak), offsetOf(lines, index, column, lineBreak));
    }

    const splitAt = Math.max(contentFrom, Math.min(local, lines[index].length));
    const after = lines[index].slice(splitAt);
    lines[index] = lines[index].slice(0, splitAt);
    const atEnd = splitAt === contentFrom + item.content.length;
    const insertAt = atEnd ? nestedBlockEnd(lines, index, item.indent) : index + 1;
    const number = item.ordered ? item.number + 1 : null;
    lines.splice(insertAt, 0, `${item.indent}${markerFor(item, number)}${after}`);
    if (item.ordered) renumber(lines, insertAt, item.indent, number);
    const written = parseList(lines[insertAt]);
    const column = written.indent.length + written.marker.length + 1;
    return replacement(text, lines.join(lineBreak), offsetOf(lines, insertAt, column, lineBreak));
}
