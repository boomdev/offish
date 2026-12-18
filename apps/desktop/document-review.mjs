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
        completed + " of " + total + " batches · " + processed_bytes + " of " + total_bytes +
        " bytes processed. Findings may be inaccurate or incomplete.";
}

function report(summary) {
    const host = byId("review-report");
    host.replaceChildren();
    if (summary.omissions.length) {
        const details = element("details", "");
        details.append(element("summary", "Omitted batches (" + summary.omissions.length + ")"));
        const list = element("ul", "");
        for (const [index, state, span] of summary.omissions) {
            list.append(element("li", "Batch " + (index + 1) + " · " + state +
                " · bytes " + span.start + "–" + (span.end - 1)));
        }
        details.append(list);
        host.append(details);
    }
    for (const target of summary.unresolved) host.append(element("p", "Unresolved reference · " + target));
    host.append(element("h3", "Findings (" + summary.findings.length + ")"));
    for (const {finding, batches, conflict} of summary.findings) {
        const row = element("article", "");
        row.append(element("strong", (conflict ? "Possible conflict · " : "") + finding.note),
            element("blockquote", finding.quote),
            element("small", "Source batches " + batches.map(i => i + 1).join(", ") +
                (finding.reference ? " · " + finding.reference : "")));
        host.append(row);
    }
}

export function setupDocumentReview({invoke, context, status}) {
    const dialog = byId("document-review");
    const open = byId("document-review-open");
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
        disclosure.textContent = path + " · " + destination + " · default model. " +
            "Sends all saved Markdown including front matter in " + summary.total +
            " batches with up to 512 bytes of overlap. Up to " + (summary.total * 2) +
            " requests including retries. Provider usage limits and charges may apply. " +
            "Starting a new review replaces this chat’s saved review. Quotes and findings stay in private chat history until reset or deletion.";
        progress.max = summary.total;
        progress.value = summary.completed;
        notice.textContent = saved ? describeReview(summary) : "Ready. No document text sent yet.";
        if (saved) report(summary);
    }
    function controls(run, running) {
        run.running = running;
        close.disabled = running;
        start.disabled = running || !run.result;
        resume.hidden = running || !run.result?.saved || !run.result.summary.resumable;
        stop.hidden = !running;
        stop.disabled = false;
        start.textContent = run.result?.saved ? "Start over" : "Start review";
        if (running) stop.focus();
        else if (dialog.open) (resume.hidden ? close : resume).focus();
    }
    async function batch(run, action) {
        const {scope, chatId, provider, path, revision} = run.source;
        const now = context();
        if (!now || ["scope","chatId","provider","path","revision"].some(k => now[k] !== run.source[k])) {
            throw new Error("Review context changed. Reopen the saved document.");
        }
        return invoke("document_review_batch", {scope, chatId, request: {
            path, revision, provider, action, binding: run.result?.binding ?? null,
        }});
    }
    async function execute(action) {
        const run = session;
        if (!run || run.running) return;
        controls(run, true);
        try {
            do {
                notice.textContent = action === "inspect" ? "Checking saved document…" :
                    "Reviewing… " + (action === "start" ? 0 : progress.value) + " of " + progress.max + " batches processed.";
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
        interrupt();
        session = null;
        if (dialog.open) dialog.close();
        byId("review-report").replaceChildren();
        disclosure.textContent = notice.textContent = "";
        open.focus();
    }
    open.addEventListener("click", () => {
        const source = context();
        if (!source?.revision) return status("Open and save a Markdown document before starting review.");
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
