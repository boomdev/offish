import {syntaxTree} from "@codemirror/language";

export function tableExit(state, lineNumber, direction, reviewRanges = []) {
    const {doc} = state;
    if (direction < 0 && lineNumber === 1) return null;
    const select = anchor => ({selection: {anchor}, scrollIntoView: true});
    const after = direction > 0;
    const adjacent = lineNumber + direction;
    if (adjacent >= 1 && adjacent <= doc.lines) {
        let line = doc.line(adjacent);
        // Keep a blank line between a GFM table and newly typed prose.
        const beyond = adjacent + direction;
        if (!line.text.trim() && beyond >= 1 && beyond <= doc.lines) line = doc.line(beyond);
        const record = after && reviewRanges.find(({record}) =>
            record && line.from > record.from && line.from <= record.to)?.record;
        if (record) return insertParagraph(record.from, 2);
        if (after) {
            for (let node = syntaxTree(state).resolveInner(line.from, 1); node; node = node.parent) {
                if (node.name === "Table") return insertParagraph(doc.line(lineNumber).to, 2);
            }
        }
        if (!after || line.text.trim() || line.number !== adjacent) return select(line.from);
    }
    return insertParagraph(doc.length, adjacent <= doc.lines ? 1 : 2);

    function insertParagraph(from, lines) {
        return {...select(from + lines), changes: {from, insert: state.lineBreak.repeat(lines)}, userEvent: "input.table-exit"};
    }
}

function cellsIn(state, row) {
    const pipes = row.name === "TableDelimiter"
        ? [...state.sliceDoc(row.from, row.to).matchAll(/\|/g)].map(pipe => row.from + pipe.index)
        : row.getChildren("TableDelimiter").map(pipe => pipe.from);
    const leading = pipes[0] === row.from;
    const end = row.to - state.sliceDoc(row.from, row.to).match(/[ \t]*$/)[0].length;
    const trailing = pipes.at(-1) === end - 1;
    const starts = [row.from, ...pipes.map(pipe => pipe + 1)];
    if (leading) starts.shift();
    if (trailing) starts.pop();
    return {starts, leading, trailing, end};
}

export function tableStructureChanges(state, table, action, rowIndex, column) {
    const header = table.getChild("TableHeader");
    const delimiter = table.getChild("TableDelimiter");
    const body = table.getChildren("TableRow");
    if (!header || !delimiter) return [];
    const rows = [header, ...body];
    const current = rows[rowIndex];
    const columns = cellsIn(state, header).starts.length;
    const removeLine = row => {
        const line = state.doc.lineAt(row.from);
        return {from: line.from - 1, to: line.to};
    };
    if (action === "removeRow") {
        if (rowIndex > 0 && current) return [removeLine(current)];
        if (rowIndex === 0 && body.length) {
            const row = body[0];
            const {starts, trailing, end} = cellsIn(state, row);
            let insert = state.sliceDoc(row.from, row.to);
            const edits = [removeLine(row)];
            if (starts.length < columns) {
                insert = state.sliceDoc(row.from, end) + (trailing ? "" : " |") +
                    "  |".repeat(columns - starts.length) + state.sliceDoc(end, row.to);
            } else if (starts.length > columns) {
                const bounds = cellsIn(state, delimiter);
                const separator = bounds.trailing ? "" : "|";
                edits.push({from: bounds.end, insert: separator + " --- |".repeat(starts.length - columns)});
            }
            return [{from: header.from, to: header.to, insert}, ...edits];
        }
        return [];
    }
    if (action === "addRow") {
        const after = rowIndex > 0 && current ? current : delimiter;
        const line = state.doc.lineAt(after.from);
        const prefix = state.sliceDoc(line.from, after.from);
        return [{from: line.to, insert: state.lineBreak + prefix + "|" + "  |".repeat(columns)}];
    }
    if (column < 0 || column >= columns || (action === "removeColumn" && columns <= 1)) return [];
    return [header, delimiter, ...body].flatMap(row => {
        const {starts, leading, trailing, end} = cellsIn(state, row);
        if (action === "removeColumn") {
            if (column >= starts.length) return [];
            const from = starts[column];
            const next = starts[column + 1];
            // Keep a structural cell for a sparse row whose only cell is removed.
            if (starts.length === 1) return [{from: row.from, to: row.to, insert: "|  |"}];
            if (starts.length === 2 && !leading && !trailing) {
                const retained = column === 0 ? state.sliceDoc(next, row.to) : state.sliceDoc(row.from, from - 1);
                return [{from: row.from, to: row.to, insert: `|${retained}|`}];
            }
            if (next != null) return [{from, to: next}];
            return [{from: from - 1, to: end - Number(trailing)}];
        }
        const text = row === delimiter ? " --- " : "  ";
        if (starts[column + 1] != null) return [{from: starts[column + 1], insert: text + "|"}];
        const missing = Math.max(0, column + 1 - starts.length);
        const separator = trailing ? "" : " |";
        return [{from: end, insert: separator + "  |".repeat(missing) + text + "|"}];
    });
}
