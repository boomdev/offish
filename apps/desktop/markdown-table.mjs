function cellsIn(state, row) {
    const pipes = row.name === "TableDelimiter"
        ? [...state.sliceDoc(row.from, row.to).matchAll(/\|/g)].map(pipe => row.from + pipe.index)
        : row.getChildren("TableDelimiter").map(pipe => pipe.from);
    const leading = pipes[0] === row.from;
    const trailing = pipes.at(-1) === row.to - 1;
    const starts = [row.from, ...pipes.map(pipe => pipe + 1)];
    if (leading) starts.shift();
    if (trailing) starts.pop();
    return {starts, trailing};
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
            const {starts, trailing} = cellsIn(state, row);
            let insert = state.sliceDoc(row.from, row.to);
            const edits = [removeLine(row)];
            if (starts.length < columns) {
                insert += (trailing ? "" : " |") + "  |".repeat(columns - starts.length);
            } else if (starts.length > columns) {
                const end = cellsIn(state, delimiter).trailing ? "" : "|";
                edits.push({from: delimiter.to, insert: end + " --- |".repeat(starts.length - columns)});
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
        const {starts, trailing} = cellsIn(state, row);
        if (action === "removeColumn") {
            if (column >= starts.length) return [];
            const from = starts[column];
            const next = starts[column + 1];
            // Keep a structural cell for a sparse row whose only cell is removed.
            if (starts.length === 1) return [{from: row.from, to: row.to, insert: "|  |"}];
            if (next != null) return [{from, to: next}];
            return [{from: from - 1, to: row.to - Number(trailing)}];
        }
        const text = row === delimiter ? " --- " : "  ";
        if (starts[column + 1] != null) return [{from: starts[column + 1], insert: text + "|"}];
        const missing = Math.max(0, column + 1 - starts.length);
        const separator = trailing ? "" : " |";
        return [{from: row.to, insert: separator + "  |".repeat(missing) + text + "|"}];
    });
}
