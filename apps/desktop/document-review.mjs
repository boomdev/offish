// One host request per batch. Only a user action starts or resumes disclosure.
const byId = id => document.getElementById(id);
const element = (tag, text) => {
    const node = document.createElement(tag);
    node.textContent = text;
    return node;
};

export function describeReview(summary) {
    const {completed, total, processed_bytes, total_bytes, partial} = summary;
    const coverage = completed === total ? "Processing complete" : "Processing incomplete";
    return (partial ? "Partial result. " : "") + coverage + ". " +
        completed + " of " + total + " parts · " + processed_bytes + " of " + total_bytes +
        " bytes processed. Findings may be inaccurate or incomplete.";
}

function report(summary, run, revealCitation, attach, saveVisibility) {
    const host = byId("review-report");
    host.replaceChildren();
    if (summary.omissions.length) {
        const details = element("details", "");
        details.append(element("summary", "Parts not reviewed (" + summary.omissions.length + ")"));
        const list = element("ul", "");
        for (const [index, state, span] of summary.omissions) {
            list.append(element("li", "Part " + (index + 1) + " · " + state +
                " · bytes " + span.start + "–" + (span.end - 1)));
        }
        details.append(list);
        host.append(details);
    }
    const all = element("button", "Discuss entire report");
    all.type = "button";
    all.addEventListener("click", () => {
        if (!run.running) attach({id:"all", finding:{note:"Entire saved report"}});
    });
    host.append(all);
    const scopeNote = element("small", "Includes hidden findings.");
    host.append(scopeNote);
    for (const target of summary.unresolved) host.append(element("p", "Unresolved reference · " + target));
    const heading = element("h3", "");
    const hidden = element("details", "");
    const toggle = element("summary", "");
    const rows = [];
    const introduction = [...host.children];
    // Earlier reports used Dismissed and Resolved for findings set aside.
    const isHidden = item => ["hidden", "dismissed", "resolved"].includes(item.status);
    function arrange() {
        const visible = rows.filter(entry => !isHidden(entry.item));
        const archived = rows.filter(entry => isHidden(entry.item));
        heading.textContent = "Findings (" + visible.length + ")";
        toggle.textContent = "Hidden findings (" + archived.length + ")";
        scopeNote.hidden = hidden.hidden = !archived.length;
        if (!archived.length) hidden.open = false;
        hidden.replaceChildren(toggle, ...archived.map(entry => entry.row));
        host.replaceChildren(...introduction, heading, ...visible.map(entry => entry.row), hidden);
        return visible;
    }
    for (const [index, item] of summary.findings.entries()) {
        const {finding, conflict} = item;
        const row = element("article", "");
        row.append(element("strong", (conflict ? "Possible conflict · " : "") + finding.note),
            element("blockquote", finding.quote));
        const locations = run.result.historical
            ? run.result.locations?.[item.id] ?? []
            : item.evidence ?? [];
        for (const [locationIndex, evidence] of locations.entries()) {
            const link = element("button", locations.length > 1 ? "Open " + (locationIndex + 1) : "Open");
            link.type = "button";
            link.addEventListener("click", () => {
                if (run.running) return;
                byId("document-review").close();
                revealCitation?.({path:run.source.path, evidence}, link);
            });
            row.append(link);
        }
        const discuss = element("button", "Discuss");
        discuss.type = "button";
        discuss.addEventListener("click", () => { if (!run.running) attach(item); });
        const amend = element("button", "Amend");
        amend.type = "button";
        const accepted = item.amendments?.some(change => change.state === "accepted");
        amend.disabled = Boolean(item.ambiguous || item.evidence?.length !== 1 ||
            (run.result.historical && (!locations.length || accepted)));
        amend.addEventListener("click", () => { if (!run.running) attach(item, true); });
        if (!locations.length) {
            const unavailable = element("button", "Open");
            unavailable.type = "button";
            unavailable.disabled = true;
            row.append(unavailable);
        }
        const action = element("button", isHidden(item) ? "Restore" : "Hide");
        action.type = "button";
        action.addEventListener("click", async () => {
            if (run.running || run.saving) return;
            const restoring = isHidden(item);
            action.disabled = true;
            const saved = await saveVisibility(item, restoring ? "open" : "hidden");
            action.disabled = false;
            if (!saved) return;
            action.textContent = restoring ? "Hide" : "Restore";
            if (!restoring) hidden.open = false;
            const visible = arrange();
            const next = visible.find(entry => entry.index > index) ?? visible.at(-1);
            (restoring ? discuss : next?.discuss ?? toggle).focus();
        });
        row.append(discuss, amend, action);
        if (!locations.length) row.append(element("p",
            "Offish couldn’t locate this passage uniquely in the saved document. Run Review again to refresh it."));
        if (finding.reference) row.append(element("p", "Reference · " + finding.reference));
        for (const change of item.amendments ?? []) {
            row.append(element("p", "Amendment · " + change.state));
        }
        rows.push({index, item, row, discuss});
    }
    arrange();
}

export function setupDocumentReview({invoke, context, status, savedContext, onSaved, revealCitation, onDiscuss}) {
    const dialog = byId("document-review");
    const open = byId("document-review-open");
    const savedButton = byId("saved-review");
    const start = byId("review-start");
    const resume = byId("review-resume");
    const stop = byId("review-stop");
    const close = byId("document-review-close");
    const progress = byId("review-progress");
    const notice = byId("review-status");
    const disclosure = byId("review-disclosure");
    let session;
    function update(run, result) {
        const {summary, saved} = result;
        run.result = result;
        const {path, destination} = run.source;
        disclosure.textContent = path + " · " + destination + " · " + (run.source.model || "default model") + ". " +
            "Sends all saved Markdown including front matter in " + summary.total +
            " parts with up to 512 bytes of overlap. Up to " + (summary.total * 2) +
            " requests including retries. Provider usage limits and charges may apply. " +
            "Starting a new review replaces this chat’s saved review. Quotes and findings stay in private chat history until reset or deletion.";
        progress.max = summary.total;
        progress.value = summary.completed;
        notice.textContent = saved ? describeReview(summary) : "Ready. No document text sent yet.";
        if (run.readOnly) disclosure.textContent = path + " · " + destination +
            (result.historical ? " · Historical review. Quotes show the original text. Open takes you to the current passage when available." : " · Saved review");
        if (saved) {
            onSaved?.(run.source);
            report(summary, run, revealCitation, (item, amend = false) => {
                dismiss();
                onDiscuss?.(summary, item, amend, run.source);
            }, async (item, status) => {
                const {scope,chatId,provider} = run.source;
                const change = {review_id:summary.review_id, finding_id:item.id, status};
                run.saving = true;
                try {
                    await invoke("saved_document_review", {scope, chatId, provider, change});
                    if (session !== run || run.result !== result) return false;
                    item.status = status;
                    notice.textContent = describeReview(summary);
                    return true;
                } catch (error) {
                    if (session === run) notice.textContent = String(error);
                    return false;
                } finally {
                    run.saving = false;
                }
            });
        }
    }
    function controls(run, running) {
        run.running = running;
        close.disabled = running;
        start.disabled = running || !run.result;
        start.hidden = Boolean(run.readOnly);
        resume.hidden = run.readOnly || running || !run.result?.saved || !run.result.summary.resumable;
        stop.hidden = !running;
        stop.disabled = false;
        start.textContent = run.result?.saved ? "Start over" : "Start review";
        if (running) stop.focus();
        else if (dialog.open) (resume.hidden ? close : resume).focus();
    }
    async function batch(run, action) {
        const {scope, chatId, provider, path, revision} = run.source;
        const now = context();
        if (!now || ["scope","chatId","provider","model","path","revision"].some(k => now[k] !== run.source[k])) {
            throw new Error("Review context changed. Reopen the saved document.");
        }
        return invoke("document_review_batch", {scope, chatId, request: {
            path, revision, provider, ...(run.source.model ? {model:run.source.model} : {}), action, binding: run.result?.binding ?? null,
        }});
    }
    async function execute(action) {
        const run = session;
        if (!run || run.running) return;
        controls(run, true);
        try {
            do {
                notice.textContent = action === "inspect" ? "Checking saved document…" :
                    "Reviewing… " + (action === "start" ? 0 : progress.value) + " of " + progress.max + " parts processed.";
                const result = await batch(run, action);
                if (session !== run) return;
                update(run, result);
                if (action === "inspect" || run.stopped || !result.summary.resumable) break;
                action = "resume";
            } while (true);
        } catch (error) {
            if (session !== run) return;
            if (action !== "inspect") {
                try {
                    const result = await batch(run, "inspect");
                    if (session !== run) return;
                    update(run, result);
                } catch { run.result = null; }
            }
            if (session === run) notice.textContent = (run.stopped ? "Stopped. " : String(error) + " ") +
                (run.result?.saved ? describeReview(run.result.summary) : "");
        } finally {
            if (session === run) {
                run.stopped = false;
                controls(run, false);
            }
        }
    }
    function interrupt() {
        if (!session?.running) return;
        session.stopped = true;
        stop.disabled = true;
        notice.textContent = "Stopping…";
        const {scope, chatId} = session.source;
        invoke("stop_document_review", {scope, chatId}).catch(error => status(String(error)));
    }
    function dismiss() {
        const origin = session?.readOnly ? savedButton : open;
        interrupt();
        session = null;
        if (dialog.open) dialog.close();
        byId("review-report").replaceChildren();
        disclosure.textContent = notice.textContent = "";
        origin.focus();
    }
    savedButton.addEventListener("click", async () => {
        byId("review-report").replaceChildren();
        disclosure.textContent = "";
        const source = savedContext();
        const run = session = {source, readOnly:true};
        dialog.showModal();
        controls(run, true);
        notice.textContent = "Opening saved review…";
        try {
            const {scope, chatId, provider} = source;
            const result = await invoke("saved_document_review", {scope,chatId,provider});
            if (session !== run) return;
            Object.assign(source, {path:result.path, revision:result.current_revision ?? result.revision});
            update(run, {...result, saved:true});
        } catch (error) {
            if (session === run) notice.textContent = String(error);
        } finally {
            if (session === run) controls(run, false);
        }
    });
    open.addEventListener("click", () => {
        const source = context();
        if (!source?.revision) return status("Open and save a Markdown document before starting review.");
        byId("review-report").replaceChildren();
        disclosure.textContent = "";
        session = {source};
        progress.value = 0;
        dialog.showModal();
        execute("inspect");
    });
    start.addEventListener("click", () => execute("start"));
    resume.addEventListener("click", () => execute("resume"));
    stop.addEventListener("click", interrupt);
    close.addEventListener("click", dismiss);
    dialog.addEventListener("cancel", event => {
        event.preventDefault();
        if (session?.running) interrupt();
        else dismiss();
    });
    return () => { if (session) dismiss(); };
}
