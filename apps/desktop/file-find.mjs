import {StateEffect, StateField} from "@codemirror/state";
import {Decoration, EditorView, ViewPlugin} from "@codemirror/view";

export function literalSearch(query) {
    return new RegExp(query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), "giu");
}

export function textMatches(text, query, hidden = []) {
    if (!query) return [];
    const matches = [];
    let span = 0;
    for (const match of text.matchAll(literalSearch(query))) {
        const from = match.index, to = from + match[0].length;
        while (hidden[span]?.to <= from) span++;
        if (!hidden[span] || hidden[span].from >= to) matches.push({from, to});
    }
    return matches;
}

export const showFindMatches = StateEffect.define();
export const findMatches = StateField.define({
    create: () => null,
    update(value, transaction) {
        for (const effect of transaction.effects) {
            if (effect.is(showFindMatches)) return effect.value;
        }
        return transaction.docChanged ? null : value;
    },
});

const matchMark = Decoration.mark({class: "cm-file-match"});
const activeMark = Decoration.mark({class: "cm-file-match-current"});

function visibleMatches(view) {
    const result = view.state.field(findMatches);
    if (!result) return Decoration.none;
    const ranges = [];
    for (const visible of view.visibleRanges) {
        let low = 0, high = result.matches.length;
        while (low < high) {
            const middle = Math.floor((low + high) / 2);
            if (result.matches[middle].to <= visible.from) low = middle + 1;
            else high = middle;
        }
        for (let index = low; index < result.matches.length; index++) {
            const {from, to} = result.matches[index];
            if (from >= visible.to) break;
            ranges.push((index === result.index ? activeMark : matchMark)
                .range(Math.max(from, visible.from), Math.min(to, visible.to)));
        }
    }
    return Decoration.set(ranges);
}

export const fileFindExtensions = [findMatches, ViewPlugin.fromClass(class {
    constructor(view) { this.decorations = visibleMatches(view); }
    update(update) {
        if (update.viewportChanged || update.startState.field(findMatches) !== update.state.field(findMatches)) {
            this.decorations = visibleMatches(update.view);
        }
    }
}, {decorations: plugin => plugin.decorations})];

export function revealTextMatches(view, matches, index, scroll) {
    const match = matches[index];
    const effects = [showFindMatches.of({matches, index})];
    if (match && scroll) effects.push(EditorView.scrollIntoView(match.from, {y: "center"}));
    view.dispatch({effects});
    if (match && scroll) requestAnimationFrame(() => {
        view.dom.querySelector(".cm-preview-table .file-find-cell")?.scrollIntoView({block: "nearest", inline: "nearest"});
    });
}
