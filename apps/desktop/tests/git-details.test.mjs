import assert from "node:assert/strict";
import test from "node:test";
import {GIT_DETAILS_ACTION, createGitDetails, presentGitDetails, renderGitDetails, withGitDetailsAction} from "../git-details.mjs";

const ready = (diff, commits = []) => ({state: "ready", diff, commits});

function element() {
    return {
        hidden: false,
        title: "",
        className: "",
        children: [],
        text: "",
        set textContent(value) { this.text = String(value); },
        get textContent() { return this.text; },
        set innerHTML(value) { throw new Error(`html interpolation: ${value}`); },
        append(...kids) { this.children.push(...kids); },
        replaceChildren(...kids) { this.children = [...kids]; },
    };
}

function documentStub() {
    return {createElement: () => element()};
}

function nodes() {
    return {
        path: element(), compare: element(), unsaved: element(), status: element(),
        diff: element(), history: element(), commits: element(),
    };
}

function paint(view) {
    const target = nodes();
    renderGitDetails(documentStub(), target, view);
    return target;
}

test("markdown row actions gain Git details and other rows keep their actions", () => {
    const actions = [{label: "Rename"}, {label: "Move"}, {label: "Duplicate"}, {label: "Move to Trash"}];
    assert.equal(withGitDetailsAction(actions, "folder"), actions);
    assert.equal(withGitDetailsAction(actions, "reference"), actions);
    const markdown = withGitDetailsAction(actions, "markdown");
    assert.deepEqual(markdown.map(action => action.label), [...actions.map(action => action.label), GIT_DETAILS_ACTION]);
    assert.equal(actions.length, 4);
    assert.equal(GIT_DETAILS_ACTION, "Git diff and history…");
});

test("clean, changed, empty history, and non-ready states stay distinct", () => {
    const clean = presentGitDetails("notes/a.md", ready("", []));
    assert.equal(clean.clean, true);
    assert.equal(clean.diff, null);
    assert.equal(clean.emptyHistory, true);
    assert.equal(clean.status, "Clean. The saved file matches HEAD.");

    const changed = presentGitDetails("notes/a.md", ready("--- patch\n", [{id: "abcdef0123456789", date: "2026-01-02T03:04:05Z", subject: "Edit"}]));
    assert.equal(changed.clean, false);
    assert.equal(changed.diff, "--- patch\n");
    assert.equal(changed.emptyHistory, false);
    assert.equal(changed.commits[0].abbreviated, "abcdef0");
    assert.equal(changed.commits[0].id, "abcdef0123456789");

    const statuses = {
        no_repository: "No Git repository.",
        git_unavailable: "Git is unavailable.",
        no_head: "No HEAD.",
        not_in_head: "Not in HEAD.",
        unsupported: "Unsupported.",
    };
    for (const [state, status] of Object.entries(statuses)) {
        const view = presentGitDetails("notes/a.md", {state, diff: null, commits: []});
        assert.equal(view.status, status);
        assert.equal(view.diff, null);
        assert.equal(view.clean, false);
    }
    assert.equal(presentGitDetails("notes/a.md", {state: "not_in_head", diff: null, commits: []}).emptyHistory, true);
    assert.equal(presentGitDetails("notes/a.md", {state: "no_repository", diff: null, commits: []}).emptyHistory, false);
    assert.equal(new Set([clean.status, changed.status, ...Object.values(statuses)]).size, 7);
});

test("paths, status, commits, and patches are shown as literal text", () => {
    const hostile = "<img src=x onerror=alert(1)>";
    const view = presentGitDetails(`notes/${hostile}.md`, ready(
        `+${hostile}\n`,
        [{id: hostile, date: hostile, subject: hostile}],
    ));
    const painted = paint(view);
    assert.equal(painted.path.textContent, `notes/${hostile}.md`);
    assert.equal(painted.compare.textContent, "Saved file compared with HEAD");
    assert.equal(painted.unsaved.textContent, "Unsaved edits are excluded.");
    assert.equal(painted.diff.textContent, `+${hostile}\n`);
    assert.equal(painted.diff.hidden, false);
    const [commit] = painted.commits.children;
    assert.equal(commit.children[0].textContent, hostile.slice(0, 7));
    assert.equal(commit.children[0].title, hostile);
    assert.equal(commit.children[1].textContent, hostile);
    assert.equal(commit.children[2].textContent, hostile);

    const empty = paint(presentGitDetails("notes/a.md", ready("", [])));
    assert.equal(empty.history.textContent, "No commits for this path.");
    assert.equal(empty.diff.hidden, true);
    assert.equal(empty.commits.hidden, true);
});

test("errors stay visible for refresh and stale responses are ignored", async () => {
    let epoch = 3;
    let open = true;
    let fail = true;
    const waiting = [];
    const git = createGitDetails({
        query(path) {
            if (fail) return Promise.reject(new Error(`temporary <${path}>`));
            return new Promise(resolve => waiting.push(resolve));
        },
        epoch: () => epoch,
        isOpen: () => open,
    });

    assert.equal(await git.open("notes/a.md"), true);
    assert.equal(git.view().phase, "error");
    assert.equal(git.view().status, "Error: temporary <notes/a.md>");
    assert.equal(paint(git.view()).status.textContent, "Error: temporary <notes/a.md>");

    fail = false;
    const retry = git.refresh();
    assert.equal(git.view().phase, "loading");
    assert.equal(git.view().status, "Loading Git details…");
    waiting.shift()({state: "ready", diff: "", commits: []});
    assert.equal(await retry, true);
    assert.equal(git.view().clean, true);

    const first = git.open("notes/a.md");
    const second = git.open("notes/b.md");
    assert.equal(git.view().path, "notes/b.md");
    assert.equal(git.view().phase, "loading");
    waiting.shift()({state: "ready", diff: "STALE", commits: []});
    assert.equal(await first, false);
    assert.equal(git.view().phase, "loading");
    epoch += 1;
    waiting.shift()({state: "ready", diff: "LATE", commits: []});
    assert.equal(await second, false);
    assert.equal(git.view().phase, "loading");

    open = true;
    epoch = 4;
    const dismissed = git.refresh();
    git.dismiss();
    open = false;
    waiting.shift()({state: "ready", diff: "AFTER CLOSE", commits: []});
    assert.equal(await dismissed, false);
    assert.notEqual(git.view().diff, "AFTER CLOSE");
});
