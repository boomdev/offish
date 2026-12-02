#!/usr/bin/env python3
"""Run the conversation acceptance checks with the real Offish WebView.

Ask no longer sends the open document or a highlight. Edit uses an explicit
saved-file target or the creation folder, not both. Highlight-only capture
from the original P2-T04 script is superseded by that rule.
"""

import argparse
from pathlib import Path
import runpy
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[3]
HELPERS = runpy.run_path(str(ROOT / "plans/phases/01-core-workspace/run-omarchy-acceptance.py"))
Atspi = HELPERS["Atspi"]
start, wait_for, application, with_name, focused, press, descendants, text_of, hyprland = (
    HELPERS[name] for name in
    ("start", "wait_for", "application", "with_name", "focused", "press", "descendants", "text_of", "hyprland")
)

PASSAGE = "Review the first release schedule after the pilot."
PROMPT = "Revise the launch schedule from our references."
CANCEL_PROMPT = "This turn should be cancelled before it stages anything."
DENY_PROMPT = "This request should never appear in history."
CANARY = "Hidden text should stay outside the snapshot."


def with_text(app, text):
    return next((node for node in descendants(app) if text in text_of(node)), None)


def focus_window(process):
    if hyprland("activewindow").get("pid") == process.pid:
        return
    window = wait_for("temporary Offish window", lambda: next(
        (item for item in hyprland("clients") if item["pid"] == process.pid), None), process)
    address = window["address"]
    subprocess.run(
        ["hyprctl", "dispatch", f'hl.dsp.focus({{ window = "address:{address}" }})'],
        check=True, capture_output=True, text=True, timeout=5,
    )
    wait_for("temporary window focus", lambda: hyprland("activewindow").get("pid") == process.pid, process)


def check(binary, scratch, fixture):
    brief = fixture / "brief.md"
    original = brief.read_bytes()
    updated = b"Revised for the pilot: " + original
    with start(binary, scratch, fixture) as (_, process):
        app = wait_for("Offish accessibility tree", lambda: application(process.pid), process)

        def node(name, role=None):
            return wait_for(name, lambda: next(
                (item for item in descendants(app) if item.get_name() == name
                 and (role is None or item.get_role_name() == role)), None), process)

        def activate(name):
            assert node(name, "button").get_action_iface().do_action(0), name

        def show_text(text):
            return wait_for(text, lambda: with_text(app, text), process)

        def bounds(name, role=None):
            return node(name, role).get_component_iface().get_extents(Atspi.CoordType.WINDOW)

        def composer():
            def match():
                found = [item for item in descendants(app) if "Message to offline test provider" in (item.get_name() or "")]
                for item in found:
                    try:
                        if item.get_component_iface().grab_focus():
                            return item
                    except Exception:
                        continue
                return None
            return wait_for("composer", match, process)

        def enter_prompt(message, replace=True):
            prompt = composer()
            assert prompt.get_component_iface().grab_focus()
            wait_for("prompt focus", lambda: focused(app, "Message to offline test provider"), process)
            if replace:
                press(process, "-M", "ctrl", "-k", "a", "-m", "ctrl", message)
            else:
                press(process, message)

        def attach(query, name):
            prompt = composer()
            assert prompt.get_component_iface().grab_focus()
            press(process, f" @{query}")
            picker = node("Matching files")
            found = wait_for(f"Attachment {name}", lambda: next((
                item for item in descendants(picker)
                if item.get_role_name() in {"button", "list item", "option"}
                and (item.get_name() or "").rstrip("/").endswith(f"/{name}")
            ), None), process)
            prompt_text = node("Message to offline test provider", "entry").get_text_iface()
            caret = prompt_text.get_caret_offset()
            anchor = prompt_text.get_character_extents(caret - 1, Atspi.CoordType.WINDOW)
            menu = bounds("Matching files")
            assert anchor.height > 0 and menu.height > 0 and menu.y + menu.height <= anchor.y, (
                f"Picker bottom {menu.y + menu.height} should be above query at {anchor.y}."
            )
            assert found.get_action_iface().do_action(0), name

        def choose_edit_target(name, folders=()):
            activate("Edit file…")
            activate("Browse pilot")
            for folder in folders:
                activate(f"Browse {folder}")
            activate(f"Set {name} as the edit target")
            node("Clear edit target")

        def select_passage(target):
            activate("brief.md")
            editor = wait_for("focused editor", lambda: focused(app, "brief.md", editable=True), process)
            offset = text_of(editor).index(target)
            selection = editor.get_text_iface()
            if selection.get_n_selections():
                assert selection.set_selection(0, offset, offset + len(target))
            else:
                assert selection.add_selection(offset, offset + len(target))

        activate("brief.md")
        focus_window(process)
        node("Copy workspace path pilot/brief.md", "button")
        node("Copy full path", "button")
        node("Manage checkpoints")
        assert not with_name(app, "Review pilot proposal")
        assert not with_name(app, "Proposal review")

        assert not with_name(app, "Provider")
        assert node("Model settings").get_component_iface().grab_focus()
        press(process, "-k", "Return")
        node("Model settings", "dialog")
        wait_for("provider receives focus", lambda: focused(app, "Provider"), process)
        press(process, "-k", "Escape")
        wait_for("model settings close", lambda: not with_name(app, "Provider"), process)
        wait_for("model button receives focus", lambda: focused(app, "Model settings"), process)

        enter_prompt("How many words are in the whole document?")
        press(process, "-M", "shift", "-k", "Return", "-m", "shift")
        press(process, "Please count the whole document.")
        wait_for("Shift+Enter inserts a newline", lambda: with_text(
            node("Message to offline test provider", "entry"),
            "whole document?\nPlease count the whole document."), process)
        assert not with_name(app, "Approve conversation context")
        press(process, "-k", "Return")
        dialog = node("Approve conversation context", "dialog")
        assert not with_text(dialog, "An unselected paragraph stays in the file.")
        assert not with_text(dialog, PASSAGE)
        assert with_text(dialog, "whole document?\nPlease count the whole document.")
        print("PASS Enter submits the prompt and Shift+Enter inserts a newline", flush=True)
        activate("Approve and send")
        show_text("Answer ready.")
        assert not with_name(app, "Review proposed edit")
        assert brief.read_bytes() == original
        transcript = bounds("Conversation history")
        prompt_box = bounds("Message to offline test provider", "entry")
        mode_box = bounds("Mode", "combo box")
        options = [mode_box, bounds("Model settings"), bounds("Send message")]
        assert transcript.height > 0 and transcript.y + transcript.height <= prompt_box.y
        assert prompt_box.y + prompt_box.height <= min(control.y for control in options)
        assert max(control.y for control in options) < min(control.y + control.height for control in options)
        assert all(left.x + left.width <= right.x for left, right in zip(options, options[1:]))
        print("PASS transcript above the pinned composer and its controls", flush=True)
        print("PASS Ask sends the prompt without the open document or a proposal", flush=True)

        enter_prompt("Create Markdown file pilot/references/happy.md")
        activate("Send message")
        activate("Approve and send")
        show_text("You’re in Ask mode. Switch to Edit mode and send the request again to propose this change.")
        show_text("Answer ready.")
        assert not with_name(app, "Review proposed edit")
        assert not (fixture / "references/happy.md").exists()
        print("PASS Ask explains how to retry a workspace change in Edit", flush=True)

        mode = node("Mode", "combo box")
        assert mode.get_component_iface().grab_focus()
        press(process, "-k", "Down")
        select_passage(PASSAGE)
        enter_prompt("This highlight is not an attachment.")
        activate("Send message")
        dialog = node("Approve conversation context", "dialog")
        assert not with_text(dialog, PASSAGE)
        assert not with_text(dialog, "An unselected paragraph stays in the file.")
        activate("Cancel")
        show_text("Context was declined.")
        assert brief.read_bytes() == original

        enter_prompt("Review the marked excerpt.")
        activate("marked.md")
        marked = wait_for("marked editor", lambda: focused(app, "marked.md", editable=True), process)
        excerpt = "Keep this."
        offset = text_of(marked).index(excerpt)
        selection = marked.get_text_iface()
        if Atspi.Text.get_n_selections(selection):
            assert Atspi.Text.set_selection(selection, 0, offset, offset + len(excerpt))
        else:
            assert Atspi.Text.add_selection(selection, offset, offset + len(excerpt))
        anchor = selection.get_character_extents(offset, Atspi.CoordType.WINDOW)
        button = bounds("Add to chat", "button")
        assert anchor.height > 0 and button.height > 0 and button.y + button.height <= anchor.y
        press(process, "-M", "ctrl", "-k", "l", "-m", "ctrl")
        show_text("Added the selection to chat.")
        wait_for("Ctrl+L focuses the composer", lambda: focused(app, "Message to offline test provider"), process)
        press(process, "-k", "Left")
        press(process, "-k", "BackSpace")
        wait_for("selection pill removed", lambda: not with_name(app, "Selection from marked.md"), process)
        activate("Add to chat")
        wait_for("Add to chat focuses the composer", lambda: focused(app, "Message to offline test provider"), process)
        press(process, " Keep the wording.")
        activate("Send message")
        dialog = wait_for("marked approval", lambda: with_name(app, "Approve conversation context"), process)
        assert with_text(dialog, 'Review the marked excerpt."Keep this." [pilot/marked.md l2] Keep the wording.')
        assert with_text(dialog, "😀")
        activate("Cancel")
        show_text("Context was declined.")
        activate("Close pilot/marked.md")
        pill = node("Selection from marked.md", "button")
        assert pill.get_component_iface().grab_focus()
        press(process, "-k", "Return")
        def marked_selection():
            editor = focused(app, "marked.md", editable=True)
            if not editor: return ""
            text = editor.get_text_iface()
            if not text or not Atspi.Text.get_n_selections(text): return ""
            span = Atspi.Text.get_selection(text, 0)
            return text_of(editor)[span.start_offset:span.end_offset]
        chosen = wait_for("reopened selection", lambda: marked_selection() if excerpt in marked_selection() else None, process)
        assert "😀" not in chosen
        (fixture / "marked.md").write_text("Changed.\n", encoding="utf-8")
        enter_prompt("This must stay local.", replace=False)
        activate("Send message")
        wait_for("the stale attachment is rejected", lambda:
                 with_text(app, "The document changed on disk. Prepare the context again.")
                 or with_text(app, "The attached selection is stale."), process)
        assert not with_name(app, "Approve conversation context")
        print("PASS Ctrl+L and Add to chat attach and focus the composer; stale selections are blocked", flush=True)

        choose_edit_target("brief.md")
        enter_prompt("Make the whole body uppercase.")
        activate("Send message")
        dialog = node("Approve conversation context", "dialog")
        assert with_text(dialog, "An unselected paragraph stays in the file.")
        assert not with_text(dialog, "Default folder")
        activate("Approve and send")
        wait_for("whole-body inline proposal", lambda: focused(app, "Accept document change"), process)
        assert brief.read_bytes() == original
        activate("Reject document change")
        print("PASS Edit stages the whole body and opens review automatically", flush=True)

        choose_edit_target("brief.md")
        enter_prompt(DENY_PROMPT)
        activate("Send message")
        dialog = node("Approve conversation context", "dialog")
        assert with_text(dialog, PASSAGE)
        assert with_text(dialog, "Document body")
        activate("Cancel")
        show_text("Context was declined.")
        assert brief.read_bytes() == original

        enter_prompt("")
        attach("assumptions", "assumptions.md")
        attach("references", "references")
        enter_prompt(PROMPT, replace=False)
        activate("Send message")
        dialog = node("Approve conversation context", "dialog")
        assert with_text(dialog, "The pilot date moves to 14 December.")
        assert with_text(dialog, "Included folder reference.")
        assert not with_text(dialog, CANARY)
        activate("Approve and send")
        show_text("prepared a revision for your selection")
        show_text("Received 2 nonempty text references.")
        wait_for("inline proposal focus", lambda: focused(app, "Accept document change"), process)
        assert brief.read_bytes() == original
        activate("Accept document change")
        wait_for("accepted bytes", lambda: brief.read_bytes() == updated, process)
        assert not with_name(app, "Proposal review")
        assert not with_name(app, "Restore checkpoint")
        assert node("Manage checkpoints").get_component_iface().grab_focus()
        press(process, "-k", "Return")
        wait_for("checkpoint selector receives focus", lambda: focused(app, "Checkpoints"), process)
        press(process, "-k", "Escape")
        wait_for("checkpoint popover closes", lambda: not with_name(app, "Restore checkpoint"), process)
        wait_for("checkpoint trigger receives focus", lambda: focused(app, "Manage checkpoints"), process)
        press(process, "-k", "Return")
        activate("Restore checkpoint")
        node("Restore checkpoint #1?", "dialog")
        activate("Cancel")
        press(process, "-k", "Return")
        activate("Delete checkpoint")
        node("Delete checkpoint #1?", "dialog")
        activate("Cancel")
        assert brief.read_bytes() == updated
        print("PASS keyboard checkpoint popover, dismissal, and both confirmation dialogs", flush=True)
        print("PASS approval, file and folder mentions, streaming and staged acceptance", flush=True)

        enter_prompt(CANCEL_PROMPT)
        activate("Send message")
        activate("Approve and send")
        wait_for("cancel turn focus", lambda: focused(app, "Cancel turn"), process)
        activate("Cancel turn")
        show_text("Turn cancelled.")
        assert not with_name(app, "Review proposed edit")
        assert brief.read_bytes() == updated
        print("PASS declined and cancelled grants leave the file unchanged", flush=True)

        focus_window(process)
        assert node("Manage checkpoints").get_component_iface().grab_focus()
        press(process, "-k", "Return")
        activate("Restore checkpoint")
        confirmation = node("Restore checkpoint #1?", "dialog")
        restore = next(item for item in descendants(confirmation) if item.get_role_name() == "button"
                       and item.get_name() == "Restore checkpoint")
        assert restore.get_action_iface().do_action(0)
        wait_for("byte-exact checkpoint restore", lambda: brief.read_bytes() == original, process)
        print("PASS restored the exact pre-acceptance bytes", flush=True)

        activate("Close pilot/brief.md")
        path = fixture / "references/happy.md"
        poem = "Morning finds a quiet sky.\nSmall birds send the sunlight by.\nWe carry spring wherever we go.\n"

        def preview_file(name="happy.md"):
            enter_prompt(f"Create Markdown file pilot/references/{name}")
            press(process, "-k", "Return")
            approval = node("Approve conversation context", "dialog")
            assert not with_text(approval, "Revised for the pilot")
            assert not with_text(approval, "Document body")
            activate("Approve and send")
            review = node(f"Create pilot/references/{name}", "dialog")
            assert with_text(review, poem.strip())
            assert not (fixture / "references" / name).exists()

        def create_file(name):
            preview_file(name)
            assert node("Create file", "button").get_component_iface().grab_focus()
            press(process, "-k", "Return")
            created = fixture / "references" / name
            wait_for("created file bytes", lambda: created.exists() and created.read_bytes() == poem.encode(), process)
            wait_for("created file opens in editor", lambda: focused(app, name, editable=True), process)
            node("Undo file creation", "button")
            return created

        def wait_for_undo_dismissal():
            wait_for("creation undo disappears", lambda: not with_name(app, "Undo file creation"), process)

        preview_file()
        activate("Reject")
        wait_for("creation preview closes", lambda: not with_name(app, "Create file"), process)
        assert not path.exists()
        preview_file()
        path.write_text("Created elsewhere.\n", encoding="utf-8")
        assert node("Create file", "button").get_component_iface().grab_focus()
        press(process, "-k", "Return")
        reject = node("Reject", "button")
        wait_for("creation collision leaves the review open", lambda:
                 reject.get_state_set().contains(Atspi.StateType.ENABLED), process)
        activate("Reject")
        wait_for("rejected collision preview closes", lambda: not with_name(app, "Create file"), process)
        assert path.read_text(encoding="utf-8") == "Created elsewhere.\n"
        path.unlink()

        create_file("happy.md")

        choose_edit_target("happy.md", ["references"])
        attach("happy", "happy.md")
        press(process, "Add three more lines to the poem.")
        activate("Send message")
        dialog = node("Approve conversation context", "dialog")
        assert with_text(dialog, "Document body in pilot/references/happy.md")
        assert with_text(dialog, poem.strip())
        activate("Cancel")
        show_text("Context was declined.")
        node("Undo file creation", "button")
        activate("Send message")
        activate("Approve and send")
        wait_for("poem proposal", lambda: focused(app, "Accept document change"), process)
        wait_for_undo_dismissal()
        activate("Reject document change")
        assert path.read_bytes() == poem.encode()
        print("PASS the active file can also be mentioned without blocking Edit", flush=True)

        undo_path = create_file("undo.md")
        activate("Undo file creation")
        wait_for("generated file goes to Trash", lambda: not undo_path.exists(), process)
        trashed = list((scratch / "data").rglob("trash-*/.offish-save-*/entry"))
        assert any(entry.is_file() and entry.read_bytes() == poem.encode() for entry in trashed)
        print("PASS generated file preview, rejection, collision, creation, and undo", flush=True)

        dismiss_path = create_file("dismiss.md")
        activate("Dismiss file creation undo")
        wait_for_undo_dismissal()
        wait_for("composer focus after dismiss", lambda: focused(app, "Message to offline test provider"), process)
        assert dismiss_path.read_bytes() == poem.encode()

        manual_path = create_file("manual.md")
        press(process, "Edited ")
        wait_for_undo_dismissal()
        assert manual_path.read_bytes() == poem.encode()
        print("PASS creation undo expires on dismissal, an approved Edit request, or a manual edit", flush=True)

    with start(binary, scratch, fixture) as (_, process):
        app = wait_for("reopened accessibility tree", lambda: application(process.pid), process)
        wait_for("stored prompt", lambda: with_text(app, PROMPT), process)
        wait_for("stored cancellation", lambda: with_text(app, "Cancelled"), process)
        assert not with_text(app, DENY_PROMPT)
        clear = wait_for("clear history", lambda: with_name(app, "Clear history"), process)
        assert clear.get_action_iface().do_action(0)
        confirm = wait_for("clear conversation confirmation", lambda: next(
            (node for node in descendants(app) if node.get_name() == "Clear conversation"
             and node.get_role_name() == "button"), None), process)
        assert confirm.get_action_iface().do_action(0)
        wait_for("cleared conversation", lambda: with_text(app, "Conversation cleared."), process)
        assert not list((scratch / "data").rglob("chat/*.json"))
        print("PASS local transcript survives restart and clears on request", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/offish")
    parser.add_argument("--require-offline", action="store_true",
                        help="Require a network namespace containing only loopback")
    args = parser.parse_args()
    if args.require_offline:
        interfaces = {line.split(":")[0].strip() for line in Path("/proc/net/dev").read_text().splitlines()[2:]}
        if interfaces != {"lo"}:
            parser.error("Launch the runner in an isolated network namespace using unshare -Un --map-current-user.")
        print("PASS network namespace has only loopback", flush=True)
    with tempfile.TemporaryDirectory(prefix="offish-p206-") as temporary:
        scratch = Path(temporary)
        fixture = scratch / "pilot"
        references = fixture / "references"
        references.mkdir(parents=True)
        (fixture / "brief.md").write_text(
            f"{PASSAGE}\n\nAn unselected paragraph stays in the file.\n", encoding="utf-8",
        )
        (fixture / "assumptions.md").write_text("The pilot date moves to 14 December.\n", encoding="utf-8")
        (fixture / "marked.md").write_bytes("\ufeff😀\r\nKeep this.\r\n".encode("utf-8"))
        (references / "included.txt").write_text("Included folder reference.\n", encoding="utf-8")
        (references / "ignored.txt").write_text(CANARY, encoding="utf-8")
        (references / ".offishignore").write_text("ignored.txt\n", encoding="utf-8")
        check(args.binary.resolve(), scratch, fixture)


if __name__ == "__main__":
    main()
