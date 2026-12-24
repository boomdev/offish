"""Run after the desktop frontend build on Linux with WebKitGTK, AT-SPI and Sway."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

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
window.__TAURI__ = {event: {listen: async () => {}}, core: {invoke: async (command, args) => {
    switch (command) {
        case "workspace_state": return {id: 1, name: "Test", open_documents: [path], active_document: path};
        case "list_directory": return args.path ? [{kind: "markdown", name: "sample.md"}] :
            [{kind: "root", name: "root-0", label: "Root"}];
        case "read_document": return {revision, text};
        case "review_history": return {checkpoints: []};
        case "list_chats": return {scope: 1, active: 1, chats: [{id: 1, open: true, title: "Test"}]};
        case "chat_settings": return {provider: "", model: "", effort: "", fast: false, mode: "ask"};
        case "conversation_history": return [{id: "answer", provider: "cursor", prompt: "Check notice",
            answer: "See the last clause.", outcome: "complete", sources}];
        default: return null;
    }
}}};
const wait = ms => new Promise(resolve => setTimeout(resolve, ms));
async function checkCitations() {
    const mode = document.getElementById("document-mode");
    const buttons = [...document.querySelectorAll(".conversation-sources button")];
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
    document.title = "PASS";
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
    })().catch(error => document.title = "FAIL " + error);
    """
    html = (WEB / "index.html").read_text().replace(
        '<script type="module" src="editor.js"></script>',
        "<script>" + script.replace("</script>", r"<\/script>") + "</script>",
    )
    view.load_html(html, (WEB / "index.html").as_uri())
    GLib.timeout_add_seconds(20, Gtk.main_quit)
    Gtk.main()
    if view.get_title() != "PASS" or not events:
        raise RuntimeError(f"Citation test failed or renderer stopped, title {view.get_title()}, events {len(events)}")
    print("Read, Source, keyboard return and Preview passed with accessibility events")


def desktop():
    os.environ["AT_SPI_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    sway = subprocess.Popen(["sway", "-c", "/dev/null"])
    registry = subprocess.Popen(["/usr/lib/at-spi2-registryd"])
    try:
        for _ in range(100):
            socket = next((p for p in runtime.glob("wayland-*") if p.is_socket()), None)
            if socket:
                os.environ["WAYLAND_DISPLAY"] = socket.name
                return run_view()
            time.sleep(0.05)
        raise RuntimeError("Private display unavailable")
    finally:
        for process in (registry, sway):
            process.terminate()
            process.wait(timeout=5)


def main():
    # The session bus and every activated service must inherit the private runtime.
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(PATH=os.environ["PATH"], HOME=tmp, XDG_RUNTIME_DIR=tmp,
                   WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman",
                   GSETTINGS_BACKEND="memory", GIO_USE_VFS="local", GTK_USE_PORTAL="0",
                   WEBKIT_DISABLE_DMABUF_RENDERER="1", LANG="C.UTF-8")
        return subprocess.call(["dbus-run-session", "--", sys.executable, "-B", __file__, "--inner"], env=env)


if __name__ == "__main__":
    if sys.argv[1:] == ["--inner"]:
        desktop()
    else:
        sys.exit(main())
