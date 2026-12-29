import { EditorState } from "@codemirror/state";
import { Decoration, EditorView, WidgetType } from "@codemirror/view";

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", {fatal: true, ignoreBOM: true});

export function reviewHunks(state, source, proposal) {
    const bytes = encoder.encode(source);
    const bom = Number(source.startsWith("\uFEFF"));
    if (state.sliceDoc() !== source.slice(bom)) {
        throw new Error("The editor no longer matches the proposal source.");
    }
    return proposal.hunks.map(({id, edit}) => {
        const start = decoder.decode(bytes.subarray(0, edit.from)).length;
        const end = decoder.decode(bytes.subarray(0, edit.to)).length;
        if (source.slice(start, end) !== edit.expected || start < bom) {
            throw new Error("The proposal no longer matches the saved source.");
        }
        const from = state.toText(source.slice(bom, start)).length;
        const to = state.toText(source.slice(bom, end)).length;
        return {id, edit, from, to, anchor: state.doc.lineAt(to).to, start, end};
    });
}

class ReviewWidget extends WidgetType {
    constructor(hunk, busy, decide, next, reference = null) {
        super();
        this.hunk = hunk;
        this.busy = busy;
        this.decide = decide;
        this.next = next;
        this.reference = reference;
    }

    toDOM() {
        const {id, edit: {expected, replacement}} = this.hunk;
        const block = document.createElement("div");
        block.className = this.reference ? "inline-review has-source-reference" : "inline-review";
        block.setAttribute("role", "group");
        block.setAttribute("aria-label", `Proposed change to ${id}`);
        if (this.hunk.sheet) {
            const {direct, recalculated} = this.hunk.sheet;
            for (const [label, rows] of [[`Cell changes (${direct.length})`,direct],["Recalculated",recalculated]]) {
                const heading = document.createElement("strong");
                heading.textContent = label;
                const values = document.createElement("div");
                values.className = "sheet-results";
                values.textContent = rows.join("\n") || "No other results changed";
                block.append(heading,values);
            }
        }
        const diffHost = this.reference ? document.createElement("div") : block;
        if (this.reference) diffHost.className = "review-diff-panel";
        for (const [name, text] of this.hunk.sheet ? [] : [["Removal", expected], ["Addition", replacement]]) {
            if (!text) continue;
            const row = document.createElement("div");
            row.className = `review-${name.toLowerCase()}`;
            const label = document.createElement("strong");
            label.textContent = name;
            const content = document.createElement(name === "Removal" ? "del" : "ins");
            content.textContent = text;
            row.append(label, content);
            diffHost.append(row);
        }
        if (this.reference) {
            const compare = document.createElement("div");
            compare.className = "review-compare";
            const sourcePanel = document.createElement("div");
            sourcePanel.className = "review-source-panel";
            sourcePanel.setAttribute("aria-label", `Source PDF page ${this.reference.page}`);
            const header = document.createElement("p");
            header.className = "review-source-header";
            header.textContent = `Source: ${this.reference.sourceLabel} · Page ${this.reference.page}`;
            sourcePanel.append(header);
            if (this.reference.imageUrl) {
                const wrap = document.createElement("div");
                wrap.className = "review-source-image-wrap";
                const image = document.createElement("img");
                image.className = "review-source-image";
                image.src = this.reference.imageUrl;
                image.alt = `Rendered PDF page ${this.reference.page} from ${this.reference.sourceLabel}`;
                wrap.append(image);
                sourcePanel.append(wrap);
            } else if (this.reference.loading) {
                const status = document.createElement("p");
                status.className = "review-source-status";
                status.textContent = "Loading rendered PDF page…";
                sourcePanel.append(status);
            } else if (this.reference.error) {
                const alert = document.createElement("p");
                alert.className = "review-source-error";
                alert.setAttribute("role", "alert");
                alert.textContent = this.reference.error;
                sourcePanel.append(alert);
            }
            compare.append(sourcePanel, diffHost);
            block.append(compare);
        }
        const actions = document.createElement("div");
        actions.className = "review-actions";
        for (const action of ["Accept", "Reject"]) {
            const button = document.createElement("button");
            button.type = "button";
            button.textContent = this.hunk.sheet && this.hunk.sheet.direct.length > 1 ? action + " all" : action;
            button.setAttribute("aria-label", this.hunk.sheet ? button.textContent + " spreadsheet changes" : `${action} ${id} change`);
            button.disabled = this.busy;
            if (action === "Accept") button.dataset.reviewAccept = id;
            button.onclick = () => this.decide(action === "Accept", this.hunk);
            actions.append(button);
        }
        if (this.next) {
            const button = document.createElement("button");
            button.type = "button";
            button.textContent = "Next change";
            button.disabled = this.busy;
            button.onclick = this.next;
            actions.append(button);
        }
        block.append(actions);
        return block;
    }
}

export function inlineReview(hunks, busy, decide, jump, reference = null) {
    const ranges = hunks.flatMap((hunk, index) => {
        const next = hunks.length > 1 ? () => jump((index + 1) % hunks.length) : null;
        const widget = Decoration.widget({
            widget: new ReviewWidget(hunk, busy, decide, next, reference), block: true, side: 1,
        }).range(hunk.anchor);
        return hunk.sheet || hunk.from === hunk.to ? [widget] :
            [Decoration.mark({class: "review-source-removal"}).range(hunk.from, hunk.to), widget];
    });
    return [
        EditorState.readOnly.of(true), EditorView.editable.of(false),
        EditorView.decorations.of(Decoration.set(ranges, true)),
    ];
}

class TrackedAddition extends WidgetType {
    constructor(text, from) {
        super();
        this.text = text;
        this.from = from;
    }

    eq(other) { return this.text === other.text && this.from === other.from; }

    toDOM() {
        const addition = document.createElement("span");
        addition.className = "cm-markdown-insertion cm-ai-addition";
        addition.dataset.aiChange = this.from;
        addition.textContent = this.text;
        return addition;
    }

    ignoreEvent(event) { return event.type !== "click"; }
}

export function trackedAIReview(hunks, bodyEnd, state, preview) {
    const decorations = hunks.flatMap(({from, to, edit}) => [
        ...(from < to ? [Decoration.mark({class: "cm-markdown-deletion"}).range(from, to)] : []),
        ...(edit.replacement && preview ? [
            Decoration.widget({widget: new TrackedAddition(edit.replacement, from), side: 1}).range(to),
        ] : []),
    ]);
    if (preview && bodyEnd < state.doc.length) {
        decorations.push(Decoration.replace({block: true, inclusiveStart: false}).range(bodyEnd, state.doc.length));
    }
    return [
        EditorState.readOnly.of(true), EditorView.editable.of(false),
        EditorView.decorations.of(Decoration.set(decorations, true)),
    ];
}
