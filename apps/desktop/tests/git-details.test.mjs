import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";
import {COMMIT_MESSAGE_LIMIT, GIT_DETAILS_ACTION, commitOffer, createGitDetails, messageBytes, presentGitDetails, renderGitDetails, withGitDetailsAction} from "../git-details.mjs";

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
    const button = element();
    button.disabled = false;
    button.textContent = "Commit saved file";
    return {
        path: element(), branch: element(), compare: element(), unsaved: element(), status: element(),
        diff: element(), history: element(), commits: element(), form: element(),
        messagePreview: element(), commitStatus: element(), commitButton: button, refresh: element(),
        close: element(),
    };
}

function paint(view, commit) {
    const target = nodes();
    renderGitDetails(documentStub(), target, view, commit);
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

const reviewed = {
    state: "ready",
    diff: "+saved\n",
    branch_ref: "refs/heads/main",
    head: "a".repeat(40),
    saved_revision: "dev:1:abc",
    commits: [{id: "a".repeat(40), date: "2026-01-01T00:00:00Z", subject: "First"}],
};

function reviewedGit(commit) {
    let epoch = 1;
    let open = true;
    const calls = [];
    const git = createGitDetails({
        query: () => Promise.resolve(reviewed),
        commit(payload) {
            calls.push(payload);
            return commit(payload);
        },
        epoch: () => epoch,
        isOpen: () => open,
    });
    return {git, calls, setEpoch(value) { epoch = value; }, close() { open = false; }};
}

test("confirmation requires a ready diff, branch, revision, and a bounded message", async () => {
    const hostile = "<script>alert(1)</script>";
    const view = presentGitDetails(`notes/${hostile}.md`, {...reviewed, branch_ref: `refs/heads/${hostile}`});
    assert.equal(commitOffer(view, "  "), null);
    assert.equal(commitOffer(presentGitDetails("notes/a.md", {...reviewed, diff: ""}), "Save"), null);
    assert.equal(commitOffer(presentGitDetails("notes/a.md", {...reviewed, branch_ref: null}), "Save"), null);
    assert.equal(commitOffer(view, "😀".repeat(20000)), null);
    assert.ok(messageBytes("😀".repeat(20000)) > COMMIT_MESSAGE_LIMIT);
    const offer = commitOffer(view, `Record ${hostile}\n`);
    assert.deepEqual(offer, {
        path: `notes/${hostile}.md`,
        branchRef: `refs/heads/${hostile}`,
        expectedHead: reviewed.head,
        expectedRevision: reviewed.saved_revision,
        message: `Record ${hostile}\n`,
    });
    const painted = paint(view, {message: `Record ${hostile}\n`, notice: `Committed ${hostile}`});
    assert.equal(painted.branch.textContent, `refs/heads/${hostile}`);
    assert.equal(painted.messagePreview.textContent, `Record ${hostile}\n`);
    assert.equal(painted.commitStatus.textContent, `Committed ${hostile}`);
    assert.equal(painted.form.hidden, false);
    assert.equal(painted.commitButton.disabled, false);
    assert.equal(painted.commitButton.textContent, "Commit saved file");
});

test("a commit submits the reviewed payload once and blocks replay after rejection or uncertainty", async () => {
    let release;
    const {git, calls} = reviewedGit(() => new Promise(resolve => { release = resolve; }));
    assert.equal(await git.open("notes/a.md"), true);
    const first = git.submit("Record the saved note\n");
    const second = await git.submit("Record the saved note\n");
    assert.equal(second.status, "pending");
    assert.equal(git.canRefresh(), false);
    assert.equal(await git.refresh(), false);
    release({outcome: "rejected", message: "The saved file changed."});
    const rejected = await first;
    assert.equal(rejected.status, "rejected");
    assert.equal(rejected.notice, "The saved file changed.");
    assert.equal(calls.length, 1);
    assert.deepEqual(calls[0], commitOffer(git.view(), "Record the saved note\n"));
    assert.equal((await git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(calls.length, 1);

    assert.equal(await git.refresh(), true);
    let failed = false;
    const uncertainGit = reviewedGit(() => {
        failed = true;
        return Promise.reject(new Error("missing response"));
    });
    assert.equal(await uncertainGit.git.open("notes/a.md"), true);
    const uncertain = await uncertainGit.git.submit("Record the saved note\n");
    assert.equal(uncertain.status, "uncertain");
    assert.match(uncertain.notice, /Check the branch/);
    assert.equal(failed, true);
    assert.equal(uncertainGit.calls.length, 1);
    assert.equal((await uncertainGit.git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(uncertainGit.calls.length, 1);

    const warned = reviewedGit(async () => ({outcome: "committed", id: "abc123", warning: "index <warning>"}));
    assert.equal(await warned.git.open("notes/a.md"), true);
    const committed = await warned.git.submit("Record the saved note\n");
    assert.equal(committed.status, "committed");
    assert.match(committed.notice, /abc123/);
    assert.match(committed.notice, /index <warning>/);
});

test("a commit result from an older workspace scope cannot be replayed", async () => {
    let release;
    const session = reviewedGit(() => new Promise(resolve => { release = resolve; }));
    assert.equal(await session.git.open("notes/a.md"), true);
    const pending = session.git.submit("Record the saved note\n");
    session.setEpoch(2);
    release({outcome: "committed", id: "abc123"});
    const stale = await pending;
    assert.equal(stale.status, "stale");
    assert.match(stale.notice, /Check the branch/);
    assert.equal((await session.git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(session.calls.length, 1);
});

test("commit status stays outside the form when a success becomes a clean preview", async () => {
    const html = fs.readFileSync(new URL("../web/index.html", import.meta.url), "utf8");
    const formStart = html.indexOf('<form id="git-commit-form"');
    const formEnd = html.indexOf("</form>", formStart);
    assert.equal(html.slice(formStart, formEnd).includes("git-commit-status"), false);
    assert.ok(html.includes('id="git-commit-status"'));

    let payload = reviewed;
    let release;
    const calls = [];
    const git = createGitDetails({
        query: () => Promise.resolve(payload),
        commit(offer) {
            calls.push(offer);
            return new Promise(resolve => { release = resolve; });
        },
        epoch: () => 1,
        isOpen: () => true,
    });
    assert.equal(await git.open("root-0/note.md"), true);
    const pending = git.submit("Record the saved note\n");
    const progress = paint(git.view(), git.formState("Record the saved note\n"));
    assert.equal(progress.commitStatus.textContent, "Committing the saved file…");
    assert.equal(progress.commitButton.disabled, true);
    assert.equal(progress.refresh.disabled, true);
    assert.equal(progress.close.disabled, true);
    assert.equal(git.canClose(), false);
    release({outcome: "committed", id: "abc123", warning: "index <warning>"});
    const committed = await pending;
    assert.equal(committed.apply, true);
    assert.equal(committed.clearMessage, true);
    assert.equal(committed.refresh, true);
    payload = {...reviewed, diff: ""};
    assert.equal(await git.refresh(), true);
    assert.equal(git.view().clean, true);
    const painted = paint(git.view(), git.formState(""));
    assert.equal(painted.form.hidden, true);
    assert.match(painted.commitStatus.textContent, /abc123/);
    assert.match(painted.commitStatus.textContent, /index <warning>/);
    assert.equal(calls.length, 1);
});

test("stale, dismissed, and uncertain reviews are not dispatched again", async () => {
    const session = reviewedGit(() => Promise.resolve({outcome: "committed", id: "abc123"}));
    session.setEpoch(0);
    assert.equal(await session.git.open("root-0/note.md"), true);
    session.setEpoch(1);
    assert.equal((await session.git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(session.calls.length, 0);

    session.setEpoch(0);
    assert.equal(await session.git.open("root-0/note.md"), true);
    session.git.dismiss();
    assert.equal((await session.git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(session.calls.length, 0);

    let attempts = 0;
    const uncertain = reviewedGit(() => {
        attempts += 1;
        if (attempts === 1) return Promise.reject(new Error("missing response"));
        return Promise.resolve({outcome: "committed", id: "def456"});
    });
    assert.equal(await uncertain.git.open("root-0/note.md"), true);
    assert.equal((await uncertain.git.submit("Record the saved note\n")).status, "uncertain");
    assert.equal(await uncertain.git.refresh(), true);
    assert.match(uncertain.git.formState("Record the saved note\n").notice, /Check the branch/);
    assert.equal((await uncertain.git.submit("Record the saved note\n")).status, "blocked");
    uncertain.git.dismiss();
    assert.equal(await uncertain.git.open("root-0/note.md"), true);
    assert.match(uncertain.git.formState("Record the saved note\n").notice, /Check the branch/);
    assert.equal((await uncertain.git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(uncertain.calls.length, 1);

    assert.equal(await uncertain.git.open("root-0/other.md"), true);
    assert.equal(uncertain.git.formState("Record the saved note\n").notice, "");
    assert.equal((await uncertain.git.submit("Record the saved note\n")).status, "committed");
    assert.equal(uncertain.calls.at(-1).path, "root-0/other.md");
    assert.equal(uncertain.calls.length, 2);
});

test("opening another file drops the previous preview before its query returns", async () => {
    const waiting = [];
    const git = createGitDetails({
        query: () => new Promise(resolve => waiting.push(resolve)),
        epoch: () => 1,
        isOpen: () => true,
    });
    const first = git.open("root-0/note.md");
    assert.equal(git.view().phase, "loading");
    const second = git.open("root-0/other.md");
    assert.equal(git.view().path, "root-0/other.md");
    assert.equal(git.view().phase, "loading");
    assert.equal(git.view().diff, null);
    waiting[0]({...reviewed, diff: "+old\n"});
    assert.equal(await first, false);
    assert.equal(git.view().path, "root-0/other.md");
    assert.notEqual(git.view().diff, "+old\n");
    waiting[1](reviewed);
    assert.equal(await second, true);
    assert.equal(git.view().route, "root-0/other.md");
});

test("uncertain reviews stay blocked across files, epochs, and workspace identity", async () => {
    let epoch = 1;
    let workspace = "catalog-a";
    let revision = reviewed.saved_revision;
    const calls = [];
    const git = createGitDetails({
        query: queried => Promise.resolve({...reviewed, saved_revision: revision}),
        commit(payload) {
            calls.push(payload);
            return Promise.reject(new Error("missing response"));
        },
        epoch: () => epoch,
        workspace: () => workspace,
        isOpen: () => true,
    });
    const message = "Record the saved note\n";
    assert.equal(await git.open("root-0/a.md"), true);
    assert.equal((await git.submit(message)).status, "uncertain");
    assert.equal(await git.open("root-0/b.md"), true);
    assert.equal(git.formState(message).notice, "");
    assert.equal((await git.submit(message)).status, "uncertain");
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal(calls.length, 2);
    assert.equal(await git.open("root-0/a.md"), true);
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal((await git.submit(message)).status, "blocked");
    assert.equal(calls.length, 2);
    assert.equal(await git.open("root-0/b.md"), true);
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal((await git.submit(message)).status, "blocked");

    epoch = 9;
    assert.equal(await git.refresh(), true);
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal((await git.submit(message)).status, "blocked");
    assert.equal(calls.length, 2);

    revision = "dev:1:next";
    assert.equal(await git.refresh(), true);
    assert.equal((await git.submit(message)).status, "uncertain");
    assert.equal(calls.at(-1).expectedRevision, "dev:1:next");
    assert.equal(calls.length, 3);

    workspace = "catalog-b";
    revision = reviewed.saved_revision;
    assert.equal(await git.open("root-0/a.md"), true);
    assert.equal(git.formState(message).notice, "");
    assert.equal((await git.submit(message)).status, "uncertain");
    assert.equal(calls.at(-1).path, "root-0/a.md");
    assert.equal(calls.length, 4);
    workspace = "catalog-a";
    assert.equal(await git.open("root-0/a.md"), true);
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal((await git.submit(message)).status, "blocked");
    assert.equal(calls.length, 4);
});

test("a late uncertainty warning belongs to the workspace that submitted it", async () => {
    let workspace = "catalog-a";
    let epoch = 1;
    let resolveCommit;
    const git = createGitDetails({
        query: async () => reviewed,
        commit: () => new Promise(resolve => { resolveCommit = resolve; }),
        workspace: () => workspace,
        epoch: () => epoch,
        isOpen: () => true,
    });
    const path = "root-0/note.md";
    const message = "Record the saved note";
    await git.open(path);
    const pending = git.submit(message);
    git.dismiss();
    workspace = "catalog-b";
    epoch++;
    resolveCommit({outcome: "uncertain"});
    assert.equal((await pending).apply, false);

    await git.open(path);
    assert.equal(git.formState(message).notice, "");
    assert.equal(git.formState(message).blocked, false);

    workspace = "catalog-a";
    epoch++;
    await git.open(path);
    assert.match(git.formState(message).notice, /Check the branch/);
    assert.equal((await git.submit(message)).status, "blocked");
});

test("an explicit refresh after rejection allows a new review", async () => {
    const {git, calls} = reviewedGit(() => Promise.resolve({outcome: "rejected", message: "The saved file changed."}));
    assert.equal(await git.open("notes/a.md"), true);
    assert.equal((await git.submit("Record the saved note\n")).status, "rejected");
    assert.equal((await git.submit("Record the saved note\n")).status, "blocked");
    assert.equal(await git.refresh(), true);
    assert.equal(git.formState("Record the saved note\n").notice, "");
    assert.equal((await git.submit("Record the saved note\n")).status, "rejected");
    assert.equal(calls.length, 2);
});
