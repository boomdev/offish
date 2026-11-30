export const GIT_DETAILS_ACTION = "Git diff and history…";

const STATE_TEXT = {
    no_repository: "No Git repository.",
    git_unavailable: "Git is unavailable.",
    no_head: "No HEAD.",
    not_in_head: "Not in HEAD.",
    unsupported: "Unsupported.",
};

const HISTORY_STATES = new Set(["ready", "not_in_head", "unsupported"]);

export function withGitDetailsAction(actions, kind) {
    if (kind !== "markdown") return actions;
    return actions.concat([{label: GIT_DETAILS_ACTION, git: true}]);
}

function blankView(path, phase, status) {
    return {
        phase, path, state: null, status, diff: null, clean: false, commits: [], emptyHistory: false,
    };
}

function loadingView(path) {
    return blankView(path, "loading", "Loading Git details…");
}

function errorView(path, error) {
    return blankView(path, "error", String(error));
}

function presentCommit(commit) {
    const id = String(commit?.id ?? "");
    return {id, abbreviated: id.slice(0, 7), date: String(commit?.date ?? ""), subject: String(commit?.subject ?? "")};
}

function statusFor(state, diff) {
    if (state === "ready" && diff === "") return "Clean. The saved file matches HEAD.";
    if (state === "ready") return "Saved file differs from HEAD.";
    return STATE_TEXT[state] ?? (state || "Git details are unavailable.");
}

export function presentGitDetails(path, payload) {
    const state = typeof payload?.state === "string" ? payload.state : "";
    const commits = Array.isArray(payload?.commits) ? payload.commits.map(presentCommit) : [];
    const diff = state === "ready" && typeof payload?.diff === "string" ? payload.diff : null;
    return {
        phase: "result",
        path,
        state,
        status: statusFor(state, diff),
        diff: diff ? diff : null,
        clean: diff === "",
        commits,
        emptyHistory: commits.length === 0 && HISTORY_STATES.has(state),
    };
}

export function createGitDetails({query, epoch, isOpen}) {
    let id = 0;
    let path = "";
    let view = blankView("", "idle", "");

    async function load() {
        const request = ++id;
        const queried = path;
        const at = epoch();
        view = loadingView(queried);
        let next;
        try {
            next = presentGitDetails(queried, await query(queried));
        } catch (error) {
            next = errorView(queried, error);
        }
        if (request !== id || at !== epoch() || !isOpen()) return false;
        view = next;
        return true;
    }

    return {
        view: () => view,
        open(next) {
            path = String(next);
            return load();
        },
        refresh() {
            return load();
        },
        dismiss() {
            id += 1;
        },
    };
}

export function renderGitDetails(doc, nodes, view) {
    nodes.path.textContent = view.path ?? "";
    nodes.compare.textContent = "Saved file compared with HEAD";
    nodes.unsaved.textContent = "Unsaved edits are excluded.";
    nodes.status.textContent = view.status ?? "";
    const patch = view.diff ?? "";
    nodes.diff.textContent = patch;
    nodes.diff.hidden = patch.length === 0;
    nodes.history.textContent = view.emptyHistory ? "No commits for this path." : "";
    nodes.history.hidden = !view.emptyHistory;
    nodes.commits.replaceChildren(...view.commits.map(commit => {
        const item = doc.createElement("li");
        const id = doc.createElement("span");
        id.className = "git-commit-id";
        id.textContent = commit.abbreviated;
        id.title = commit.id;
        const date = doc.createElement("span");
        date.className = "git-commit-date";
        date.textContent = commit.date;
        const subject = doc.createElement("span");
        subject.className = "git-commit-subject";
        subject.textContent = commit.subject;
        item.append(id, date, subject);
        return item;
    }));
    nodes.commits.hidden = view.commits.length === 0;
}
