export const GIT_DETAILS_ACTION = "Git diff and history…";
export const COMMIT_MESSAGE_LIMIT = 64 * 1024;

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
        phase, path, route: path, state: null, status, diff: null, clean: false, commits: [],
        emptyHistory: false, branchRef: null, head: null, savedRevision: null,
    };
}

function reviewField(value) {
    return typeof value === "string" && value ? value : null;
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
        route: path,
        state,
        status: statusFor(state, diff),
        diff: diff ? diff : null,
        clean: diff === "",
        commits,
        emptyHistory: commits.length === 0 && HISTORY_STATES.has(state),
        branchRef: reviewField(payload?.branch_ref),
        head: reviewField(payload?.head),
        savedRevision: reviewField(payload?.saved_revision),
    };
}

export function messageBytes(message) {
    return new TextEncoder().encode(String(message ?? "")).length;
}

export function commitEligibility(view) {
    return Boolean(view?.phase === "result" && view.state === "ready" && view.diff &&
        view.branchRef && view.head && view.savedRevision);
}

export function commitOffer(view, message) {
    const text = String(message ?? "");
    if (!commitEligibility(view) || !text.trim() || messageBytes(text) > COMMIT_MESSAGE_LIMIT) return null;
    return {
        path: view.route,
        branchRef: view.branchRef,
        expectedHead: view.head,
        expectedRevision: view.savedRevision,
        message: text,
    };
}

const CHECK_BRANCH = "The commit may have been published. Check the branch before retrying.";
const COMMITTING = "Committing the saved file…";

export function createGitDetails({query, commit, epoch, workspace = () => "", isOpen}) {
    let id = 0;
    let path = "";
    let view = blankView("", "idle", "");
    let committing = false;
    let blocks = [];
    let rejections = [];
    let notices = [];

    function workspaceId() {
        const value = workspace();
        return value == null ? "" : String(value);
    }

    function sameSnapshot(record, candidate) {
        return record.workspace === candidate.workspace && record.path === candidate.path &&
            record.branchRef === candidate.branchRef && record.head === candidate.head &&
            record.savedRevision === candidate.savedRevision;
    }

    function remember(list, record) {
        return list.filter(item => !sameSnapshot(item, record)).concat(record);
    }

    function noticeFor(file = path) {
        for (let index = notices.length - 1; index >= 0; index -= 1) {
            const item = notices[index];
            if (item.workspace === workspaceId() && item.path === file) return item.text;
        }
        return "";
    }

    function setNotice(workspaceKey, file, text, sticky) {
        notices = notices.filter(item => item.workspace !== workspaceKey || item.path !== file);
        notices.push({workspace: workspaceKey, path: file, text, sticky});
    }

    function blockedSnapshot(candidate = view) {
        const reviewed = {
            workspace: workspaceId(), path: candidate?.route, branchRef: candidate?.branchRef,
            head: candidate?.head, savedRevision: candidate?.savedRevision,
        };
        return blocks.some(item => sameSnapshot(item, reviewed));
    }

    async function load() {
        if (committing) return false;
        const request = ++id;
        const queried = path;
        const at = epoch();
        const workspaceKey = workspaceId();
        view = {...loadingView(queried), epoch: at, request, workspace: workspaceKey};
        let next;
        let failed = false;
        try {
            next = presentGitDetails(queried, await query(queried));
        } catch (error) {
            next = errorView(queried, error);
            failed = true;
        }
        if (request !== id || at !== epoch() || !isOpen() || path !== queried || workspaceId() !== workspaceKey) {
            return false;
        }
        view = {...next, epoch: at, request, workspace: workspaceKey};
        if (!failed) {
            rejections = rejections.filter(item => item.workspace !== workspaceKey || item.path !== queried);
            notices = notices.filter(item => item.sticky || item.workspace !== workspaceKey || item.path !== queried);
        }
        return true;
    }

    function formState(message) {
        const rejected = rejections.some(item => item.workspace === workspaceId() && item.path === path);
        const held = blockedSnapshot();
        return {
            message: String(message ?? ""), pending: committing,
            blocked: rejected || held, notice: held ? CHECK_BRANCH : noticeFor(),
        };
    }

    function currentReview() {
        return view.request === id && view.epoch === epoch() && isOpen() && view.route === path &&
            view.workspace === workspaceId();
    }

    function hold(reviewed) {
        blocks = remember(blocks, reviewed);
        setNotice(reviewed.workspace, reviewed.path, CHECK_BRANCH, true);
    }

    return {
        view: () => view,
        formState,
        canRefresh: () => !committing,
        canClose: () => !committing,
        open(next) {
            if (committing) return Promise.resolve(false);
            path = String(next);
            view = {...loadingView(path), epoch: epoch(), request: id, workspace: workspaceId()};
            return load();
        },
        refresh() {
            return load();
        },
        dismiss() {
            id += 1;
        },
        async submit(message) {
            if (committing) return {status: "pending", apply: false};
            const state = formState(message);
            const offer = !state.blocked && currentReview() && commitOffer(view, message);
            if (!offer || !commit) return {status: "blocked", apply: false};
            const request = id;
            const at = view.epoch;
            const sentPath = view.route;
            const workspaceKey = workspaceId();
            const reviewed = {
                workspace: workspaceKey, path: offer.path, branchRef: offer.branchRef,
                head: offer.expectedHead, savedRevision: offer.expectedRevision,
            };
            committing = true;
            let result;
            try {
                result = await commit(offer);
            } catch {
                result = null;
            }
            committing = false;
            const current = request === id && at === epoch() && isOpen() && path === sentPath &&
                workspaceId() === workspaceKey;
            if (!current) {
                hold(reviewed);
                return {status: "stale", apply: false, notice: CHECK_BRANCH};
            }
            if (result?.outcome === "rejected") {
                const text = String(result.message ?? "The commit was rejected.");
                rejections = rejections.filter(item => item.workspace !== workspaceKey || item.path !== sentPath);
                rejections.push({workspace: workspaceKey, path: sentPath});
                setNotice(workspaceKey, sentPath, text, false);
                return {status: "rejected", apply: true, clearMessage: false, refresh: false, notice: text};
            }
            if (result?.outcome === "committed" && result.id) {
                const warning = result.warning ? String(result.warning) : "";
                const text = warning ? `Committed ${result.id}. ${warning}` : `Committed ${result.id}.`;
                setNotice(workspaceKey, sentPath, text, true);
                return {status: "committed", apply: true, clearMessage: true, refresh: true, id: String(result.id), warning, notice: text};
            }
            hold(reviewed);
            return {status: "uncertain", apply: true, clearMessage: false, refresh: false, notice: CHECK_BRANCH};
        },
    };
}

export function renderGitDetails(doc, nodes, view, commit = {}) {
    nodes.path.textContent = view.path ?? "";
    if (nodes.branch) nodes.branch.textContent = view.branchRef ? view.branchRef : "No attached branch.";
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
    const message = String(commit.message ?? "");
    if (nodes.form) nodes.form.hidden = !commitEligibility(view);
    if (nodes.messagePreview) nodes.messagePreview.textContent = message;
    if (nodes.commitStatus) {
        nodes.commitStatus.textContent = commit.pending ? COMMITTING : (commit.notice ?? "");
    }
    if (nodes.commitButton) nodes.commitButton.disabled = Boolean(commit.pending || commit.blocked || !commitOffer(view, message));
    if (nodes.refresh) nodes.refresh.disabled = Boolean(commit.pending);
    if (nodes.close) nodes.close.disabled = Boolean(commit.pending);
}
