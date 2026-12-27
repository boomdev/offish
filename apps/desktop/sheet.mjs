import {isSaveShortcut} from "./save-shortcut.mjs";

export const isSheet = path => /\.sheet$/i.test(path);
export function futureSheet(source) {
    const versions = /^(?:"version"|version) *: *(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?) *\r?$/gm;
    for (const [, version] of source.matchAll(versions)) {
        if (Number(version) !== 1) return true;
    }
    return false;
}
const MAX_COLUMN = 16384, MAX_ROW = 1048576;
const width = 114, height = 28, gutter = 68;
export function columnName(n) {
    let name = "";
    for (; n > 0; n = Math.floor((n - 1) / 26)) name = String.fromCharCode(65 + (n - 1) % 26) + name;
    return name;
}
export function coordinates(address) {
    const parts = /^([A-Z]{1,3})([1-9]\d{0,6})$/.exec(address.trim().toUpperCase());
    if (!parts) return null;
    const c = [...parts[1]].reduce((n, ch) => 26 * n + ch.charCodeAt(0) - 64, 0);
    const r = Number(parts[2]);
    return c <= MAX_COLUMN && r <= MAX_ROW ? [c, r] : null;
}

function element(tag, parent, cls, text = "") {
    const el = document.createElement(tag);
    el.className = cls;
    el.textContent = text;
    parent.append(el);
    return el;
}

// Keep focus on the grid while recycling only the visible cell nodes.
// Spreadsheet contents never enter HTML, CSS or the JS expression evaluator.
export function sheetGrid(parent, item, {commit, cancel, changed, save, history, report}) {
    const panel = element("div", parent, "sheet-panel");
    const bar = element("div", panel, "sheet-bar");
    const name = element("input", bar, "sheet-name");
    name.ariaLabel = "Go to cell";
    name.spellcheck = false;
    element("span", bar, "sheet-fx", "ƒx");
    const input = element("textarea", bar, "sheet-input");
    input.rows = 1;
    input.spellcheck = false;
    input.ariaLabel = "Formula or value";
    input.placeholder = "Enter a value or start a formula with =";
    const grid = element("div", panel, "sheet-scroll");
    grid.tabIndex = 0;
    grid.setAttribute("role", "grid");
    grid.ariaLabel = "Spreadsheet";
    const canvas = element("div", grid, "sheet-canvas");
    const foot = element("div", panel, "sheet-foot");
    foot.setAttribute("role", "status");
    let [col,row] = item.sheetSelection ?? [1,1];
    let cells = new Map(), merges = [], busy = false, calculating = false;
    let columns = 26, rows = 100;
    const address = () => columnName(col) + row;
    const value = () => cells.get(address())?.input ?? "";
    const rangeAt = (x,y) => merges.find(([l,t,r,b]) => x >= l && x <= r && y >= t && y <= b);
    function size() {
        columns = Math.min(MAX_COLUMN, Math.max(columns,col+5));
        rows = Math.min(MAX_ROW, Math.max(rows,row+20));
        canvas.style.width = (gutter + width * columns) + "px";
        canvas.style.height = ((rows + 1) * height) + "px";
        grid.setAttribute("aria-rowcount", rows);
        grid.setAttribute("aria-colcount", columns);
    }
    function draw() {
        const {scrollLeft: left, scrollTop: top, clientWidth: w, clientHeight: h} = grid;
        const x0 = Math.floor(left / width) + 1, y0 = Math.floor(top / height) + 1;
        const x1 = Math.min(columns, Math.ceil((left+w) / width));
        const y1 = Math.min(rows, Math.ceil((top+h) / height));
        const fragment = document.createDocumentFragment();
        function box(host, x, y, role, text) {
            const node = element("div",host,role,text);
            node.setAttribute("role",role);
            node.style.left = (x ? gutter + (x-1)*width : left) + "px";
            node.style.top = (y ? y*height : top) + "px";
            node.style.width = (x ? width : gutter) + "px";
            node.style.height = height + "px";
            return node;
        }
        const headers = element("div",fragment,"sheet-row");
        headers.setAttribute("role","row");
        for (let x=x0; x<=x1; x++) {
            box(headers,x,0,"columnheader",columnName(x)).classList.toggle("current",x===col);
        }
        box(headers,0,0,"presentation","");
        for (let y=y0; y<=y1; y++) {
            const line = element("div",fragment,"sheet-row");
            line.setAttribute("role","row");
            line.setAttribute("aria-rowindex",y);
            box(line,0,y,"rowheader",y).classList.toggle("current",y===row);
            for (let x=x0; x<=x1; x++) {
                const addr = columnName(x)+y;
                const cell = cells.get(addr);
                const node = box(line,x,y,"gridcell",cell?.value ?? "");
                node.dataset.address = addr;
                node.id = "sheet-" + addr;
                node.setAttribute("aria-colindex",x);
                node.setAttribute("aria-selected",x===col && y===row);
                node.ariaLabel = addr + " " + (cell?.value ?? "blank");
                if (cell) {
                    node.dataset.kind = cell.kind;
                    node.title = cell.input;
                    node.classList.toggle("cell-error",cell.error);
                }
            }
        }
        canvas.replaceChildren(fragment);
    }
    function select(x,y,focus=true) {
        col = Math.max(1, Math.min(MAX_COLUMN,x));
        row = Math.max(1, Math.min(MAX_ROW,y));
        item.sheetSelection = [col,row];
        name.value = address();
        input.value = item.cellDraft?.value ?? value();
        grid.setAttribute("aria-activedescendant","sheet-"+address());
        const merge = rangeAt(col,row);
        const cell = cells.get(address());
        foot.textContent = merge && (merge[0]!==col || merge[1]!==row)
            ? "Merged cell · Edit " + columnName(merge[0])+merge[1]
            : cell?.error ? "Formula error · " + cell.value + " · Press F2 to edit"
            : cell?.kind === "formula" ? "Formula · " + cell.input + "  →  " + cell.value
            : "F2 to edit  ·  Enter or Tab to commit  ·  Esc to cancel";
        size();
        const left = (col-1)*width, top = (row-1)*height;
        grid.scrollLeft = Math.min(left,Math.max(grid.scrollLeft,left+width+gutter-grid.clientWidth));
        grid.scrollTop = Math.min(top,Math.max(grid.scrollTop,top+2*height-grid.clientHeight));
        draw();
        if (focus) grid.focus({preventScroll:true});
    }
    function type() {
        const draft = item.cellDraft ??= {sheet:true, original:value(), source:item.text, address:address()};
        draft.value = input.value;
        changed();
    }
    function begin(replace) {
        if (busy || calculating) return;
        input.focus();
        if (replace !== undefined) {input.value = replace; type();}
        input.setSelectionRange(input.value.length,input.value.length);
    }
    async function move(x,y) {
        if (busy || calculating) return;
        busy = true;
        input.readOnly = true;
        try {
            await commit();
            if (panel.isConnected) select(x,y);
        } catch (error) {
            report(error);
            foot.textContent = String(error);
            input.focus();
        } finally {busy = false; input.readOnly = calculating;}
    }
    input.oninput = type;
    name.onfocus = () => name.select();
    name.onkeydown = e => {
        if (e.key === "Escape") {name.value = address(); grid.focus();}
        if (e.key !== "Enter") return;
        const point = coordinates(name.value);
        if (point) move(...point);
        else foot.textContent = "Enter an address from A1 to XFD1048576.";
    };
    grid.onscroll = draw;
    grid.onmousedown = e => {
        const addr = e.target.dataset.address;
        if (!addr || e.button !== 0) return;
        e.preventDefault();
        if (addr === address() && e.detail >= 2) begin();
        else move(...coordinates(addr));
    };
    panel.onkeydown = e => {
        if (e.isComposing || e.altKey) return;
        const key = e.key;
        if (isSaveShortcut(e)) {e.preventDefault(); save().catch(report); return;}
        if (busy || e.target === name) return;
        if (e.ctrlKey || e.metaKey) {
            if (e.target === grid && ["z","y"].includes(key.toLowerCase())) {
                e.preventDefault();
                history(e.shiftKey || key.toLowerCase()==="y");
            }
            return;
        }
        if (calculating) return;
        const sign = e.shiftKey ? -1 : 1;
        if (key === "Escape") {cancel(); select(col,row);}
        else if (key === "Enter") move(col,row+sign);
        else if (key === "Tab") move(col+sign,row);
        else if (e.target !== grid) return;
        else if (key === "ArrowRight") move(col+1,row);
        else if (key === "ArrowLeft") move(col-1,row);
        else if (key === "ArrowUp") move(col,row-1);
        else if (key === "ArrowDown") move(col,row+1);
        else if (key === "F2") begin();
        else if (key === "Delete" || key === "Backspace") {input.value = ""; type(); move(col,row);}
        else if ([...key].length === 1) begin(key);
        else return;
        e.preventDefault();
    };
    const observer = new ResizeObserver(draw);
    observer.observe(grid);
    function pending(value) {
        calculating = value;
        input.readOnly = busy || calculating;
        grid.setAttribute("aria-busy", String(value));
        if (value) foot.textContent = "Recalculating…";
    }
    return {
        pending,
        update(view) {
            pending(false);
            cells = new Map(view.cells.map(c=>[c.address,c]));
            merges = view.merges;
            for (const cell of view.cells) {
                const [x,y] = coordinates(cell.address);
                columns = Math.max(columns,x);
                rows = Math.max(rows,y);
            }
            select(col,row,false);
        },
        focus() {grid.focus({preventScroll:true});},
        destroy() {observer.disconnect(); panel.remove();}
    };
}
