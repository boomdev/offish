"""Run after the desktop frontend build on Linux with WebKitGTK, AT-SPI and Sway."""

from pathlib import Path
import subprocess
import sys

WEB = Path(__file__).resolve().parents[3] / "apps/desktop/web"

# Mock desktop IPC only. Exercise the bundled history, buttons and CodeMirror view.
FIXTURE = r"""
const path = "root-0/sample.md", revision = "saved";
const table = "| Name | Term |\n| --- | --- |\n" + "| **Example** | 30 days |\n".repeat(16);
const body = "## Section\n\nA **long** paragraph about a notice period.\n\n".repeat(1200);
const text = table + body + "---\n\n**Last clause**\n\nNotice is 60 days.\n";
const sources = [];
for (let start = 0; start < text.length; start += 7900) {
    const end = Math.min(start + 7900, text.length);
    const line = text.slice(0, start).split("\n").length;
    sources.push({path, line, end_line: line + text.slice(start, end).split("\n").length - 1,
        evidence: {revision, start, end, cited: end === text.length}});
}
const markdown = `See **the last clause [Source ${sources.length}]**.`;
let copied;
window.__TAURI__ = {event: {listen: async () => {}}, core: {invoke: async (command, args) => {
    switch (command) {
        case "copy_text": copied = args.text; return null;
        case "workspace_state": return {id: 1, name: "Test", open_documents: [path], active_document: path};
        case "list_directory": return args.path ? [{kind: "markdown", name: "sample.md"}] :
            [{kind: "root", name: "root-0", label: "Root"}];
        case "read_document": return {revision, text};
        case "save_source_edits": return {status: "saved", revision: "updated"};
        case "review_history": return {checkpoints: []};
        case "list_chats": return {scope: 1, active: 1, chats: [{id: 1, open: true, title: "Test"}]};
        case "chat_settings": return {provider: "", model: "", effort: "", fast: false, mode: "ask"};
        case "conversation_history": return [{id: "answer", provider: "cursor", prompt: "Check notice",
            answer: markdown, outcome: "complete", sources}];
        default: return null;
    }
}}};
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
async function checkCitations() {
    const mode = document.getElementById("document-mode");
    document.querySelector("#conversation-history .copy-answer").click();
    await wait(50);
    if (copied !== markdown) throw Error("Copy lost original Markdown");
    const inline = document.querySelector("#conversation-history p .conversation-citation");
    if (!inline || !inline.textContent.includes("sample.md:")) throw Error("Missing inline citation");
    if (inline.offsetWidth >= inline.closest("p").clientWidth) throw Error("Citation fills the entire row");
    document.querySelector(".conversation-sources").open = true;
    const buttons = [...document.querySelectorAll(".conversation-sources button"), inline];
    if (buttons.length !== sources.length || mode.textContent !== "Preview") throw Error("Missing preview or buttons");
    for (const button of [buttons.at(-1), ...buttons]) {
        button.focus();
        button.click();
        await wait(350);
        if (mode.textContent !== "Source" || !document.activeElement.closest("#editor") ||
            window.getSelection().isCollapsed) throw Error("No saved selection for " + button.textContent);
        document.activeElement.dispatchEvent(new KeyboardEvent("keydown", {key: "Escape", bubbles: true}));
        if (document.activeElement !== button) throw Error("Lost citation focus");
    }
    mode.click();
    await wait(400);
    if (mode.textContent !== "Preview") throw Error("Could not return to preview");
}

async function checkAttachments(getEditor) {
    const mode = document.getElementById("document-mode");
    const composer = document.getElementById("conversation-prompt");
    const typeFollowUp = async () => {
        const followUp = "Follow-up question — café 😀";
        document.execCommand("insertText", false, followUp);
        await wait(100);
        const pill = composer.querySelector(".composer-pill");
        if (!composer.value.includes(followUp) || !pill?.parentNode.textContent.endsWith(followUp)) {
            throw Error("The composer must insert follow-up text after the attachment");
        }
    };
    for (const [index, {evidence: {start, end}}] of sources.entries()) {
        const view = getEditor();
        view.focus();
        view.dispatch({selection: {anchor: start, head: end}, scrollIntoView: true});
        await wait(350);
        const attach = document.getElementById("add-to-chat");
        if (attach.closest("[hidden]")) throw Error("Missing Add to chat");
        if (index % 2 === 0) {
            attach.click();
        } else {
            view.contentDOM.dispatchEvent(new KeyboardEvent("keydown", {
                key: "l", ctrlKey: true, bubbles: true, cancelable: true,
            }));
        }
        await wait(350);
        if (!composer.querySelector(".composer-pill") || !composer.contains(document.activeElement) ||
            !view.state.selection.main.empty) {
            throw Error("Attachment must clear the document selection and focus the composer");
        }
        await typeFollowUp();
        const pill = composer.querySelector(".composer-pill");
        pill.dispatchEvent(new KeyboardEvent("keydown", {key: "Enter", bubbles: true}));
        await wait(350);
        const range = getEditor().state.selection.main;
        if (mode.textContent !== "Source" || range.from !== start || range.to !== end) {
            throw Error("Attachment failed to reopen its exact source range");
        }
        getEditor().dispatch({selection: {anchor: start}});
        pill.querySelector(".composer-pill-remove").click();
        composer.value = "";
        mode.click();
        await wait(350);
    }
    const view = getEditor();
    view.focus();
    view.dispatch({changes: {from: view.state.doc.length, insert: "\nNew note."}});
    const {start, end} = sources[0].evidence;
    view.dispatch({selection: {anchor: start, head: end}, scrollIntoView: true});
    await wait(350);
    document.getElementById("add-to-chat").click();
    await wait(350);
    const save = document.querySelector("#markdown-edit-popup button");
    if (save?.textContent !== "Save and add to chat") throw Error("Missing save and attach action");
    save.click();
    await wait(350);
    if (!composer.querySelector(".composer-pill") || !composer.contains(document.activeElement)) {
        throw Error("Save and attach must focus the composer");
    }
    await typeFollowUp();
}

async function checkPreviewCaret(view) {
    // Both caret notifications and text insertion can abort WebKitGTK if
    // it counts the buffers around hidden Markdown as visible characters.
    const formatted = "# Report\n\n**Date** Monday\n**Status** Draft\n**Author** Example\n\n";
    for (const ending of ["Read [notes](notes.md) and [minutes](minutes.md).", "End of report."]) {
        const source = formatted + ending;
        view.dispatch({changes: {from: 0, to: view.state.doc.length, insert: source}, selection: {anchor: 0}});
        view.focus();
        await wait(250);
        if (!view.dom.classList.contains("cm-markdown-preview") ||
            view.contentDOM.querySelectorAll(".cm-preview-open-link").length !== (ending.includes("[") ? 2 : 0)) {
            throw Error("Expected formatted Markdown Preview");
        }
        view.dispatch({selection: {anchor: source.length}, scrollIntoView: true});
        await wait(350);
        const suffix = " — café 😀";
        document.execCommand("insertText", false, suffix);
        await wait(350);
        if (view.state.sliceDoc() !== source + suffix || view.state.selection.main.head !== source.length + suffix.length) {
            throw Error("Preview lost text or misplaced the caret at the end of the document");
        }
    }
}
"""


def run_view():
    import gi
    gi.require_version("WebKit2", "4.1")
    gi.require_version("Gtk", "3.0")
    gi.require_version("Atspi", "2.0")
    from gi.repository import Atspi, GLib, Gtk, WebKit2

    events = []
    listener = Atspi.EventListener.new(lambda event, *_: events.append(event.type), None)
    listener.register("object:text-selection-changed")
    listener.register("object:text-caret-moved")
    view = WebKit2.WebView.new_with_context(WebKit2.WebContext.new_ephemeral())
    window = Gtk.Window()
    window.set_default_size(1200, 820)
    window.add(view)
    window.show_all()
    view.grab_focus()
    view.connect("web-process-terminated", lambda *_: Gtk.main_quit())

    def changed(*_):
        if (view.get_title() or "").startswith(("PASS", "FAIL")):
            Gtk.main_quit()

    view.connect("notify::title", changed)
    script = FIXTURE + "\n;(async () => {\n" + (WEB / "editor.js").read_text() + """
        await wait(500);
        await checkCitations();
        await checkAttachments(() => editor);
        await checkPreviewCaret(editor);
        document.title = "PASS";
    })().catch(error => document.title = "FAIL " + error);
    """
    html = (WEB / "index.html").read_text().replace(
        '<script type="module" src="editor.js"></script>',
        "<script>" + script.replace("</script>", r"<\/script>") + "</script>",
    )
    view.load_html(html, (WEB / "index.html").as_uri())
    GLib.timeout_add_seconds(30, Gtk.main_quit)
    Gtk.main()
    if view.get_title() != "PASS" or not events:
        raise RuntimeError(f"Citation test failed or renderer stopped, title {view.get_title()}, events {len(events)}")
    print("Markdown copy, citations, attachments, composer input and Preview caret passed with accessibility events")


if __name__ == "__main__":
    if sys.argv[1:] == ["--inner"]:
        run_view()
    else:
        launcher = Path(__file__).with_name("run-headless-session.py")
        sys.exit(subprocess.call([sys.executable, "-B", launcher, sys.executable, "-B", __file__, "--inner"]))
