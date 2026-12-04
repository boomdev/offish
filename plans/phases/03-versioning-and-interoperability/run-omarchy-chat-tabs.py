#!/usr/bin/env python3
"""Exercise persistent chat tabs and explicitly approved follow-ups on Omarchy."""

import argparse
import json
from pathlib import Path
import runpy
import tempfile

ROOT = Path(__file__).resolve().parents[3]
CONVERSATION = runpy.run_path(str(ROOT / "plans/phases/02-ai-document-editor/run-omarchy-conversation.py"))
Atspi, start, wait_for, application, descendants, focused, press, text_of, with_text, focus_window = (
    CONVERSATION[name] for name in (
        "Atspi", "start", "wait_for", "application", "descendants", "focused", "press",
        "text_of", "with_text", "focus_window",
    )
)
ALDER = "The project is called Alder."
BIRCH = "The project is called Birch."
QUESTION = "What did I say in my previous message?"


def check(binary, scratch, workspace, *, resumed=False):
    with start(binary, scratch, workspace) as (_, process):
        app = wait_for("Offish accessibility tree", lambda: application(process.pid), process)
        focus_window(process)

        def node(name, role=None):
            return wait_for(name, lambda: next((
                item for item in descendants(app) if item.get_name() == name
                and (role is None or item.get_role_name() == role)
            ), None), process)

        def click(name):
            assert node(name, "button").get_action_iface().do_action(0), name

        def text(value):
            return wait_for(value, lambda: with_text(app, value), process)

        def prepare(message, prior=None, excluded=None):
            prompt = node("Message to offline test provider", "entry")
            assert prompt.get_component_iface().grab_focus()
            press(process, "-M", "ctrl", "-k", "a", "-m", "ctrl", message)
            click("Send message")
            dialog = node("Approve conversation context", "dialog")
            if prior:
                assert with_text(dialog, "Earlier message 1 in this chat")
                assert with_text(dialog, prior)
            if excluded:
                assert not with_text(dialog, excluded)
            click("Approve and send")

        def library():
            assert node("Chat history").get_action_iface().do_action(0)
            return node("Saved chats", "dialog")

        def bounds(item):
            return item.get_component_iface().get_extents(Atspi.CoordType.WINDOW)

        if resumed:
            text("Your previous message was: " + BIRCH)
            assert not with_text(app, "Your previous message was: " + ALDER)
            library()
            reopen = node("Reopen chat " + ALDER, "button")
            assert reopen.get_component_iface().grab_focus()
            press(process, "-k", "Return")
            node(ALDER, "page tab")
            text("Your previous message was: " + ALDER)
            library()
            click("Delete chat " + BIRCH)
            click("Cancel")
            library()
            click("Delete chat " + BIRCH)
            click("Delete chat")
            library()
            assert not any(BIRCH in (item.get_name() or "") for item in descendants(node("Saved chats", "dialog")))
            assert node("Chat history").get_action_iface().do_action(0)
            alder = node(ALDER, "page tab")
            assert alder.get_component_iface().grab_focus()
            press(process, "-k", "Delete")
            empty_new = wait_for("the empty-state button has focus",
                                 lambda: focused(app, "New chat"), process)
            pane = bounds(node("Conversation and document details"))
            empty = bounds(empty_new)
            assert abs((2 * empty.x + empty.width) - (2 * pane.x + pane.width)) <= 2
            assert abs((2 * empty.y + empty.height) - (2 * pane.y + pane.height)) <= 2
            history = bounds(node("Chat history"))
            assert 0 <= history.x - (empty.x + empty.width) <= 12
            assert abs((2 * history.y + history.height) - (2 * empty.y + empty.height)) <= 2
            assert not any((item.get_name() or "") in {
                "Message to offline test provider", "Model settings", "Clear history",
            } for item in descendants(app))
            press(process, "-k", "Return")
            node("Chat 3", "page tab")
            wait_for("new chat opens the composer", lambda: focused(app, "Message to offline test provider"), process)
            return

        assert not any(item.get_role_name() == "heading" and item.get_name() == "Conversation"
                       for item in descendants(app))
        first_tab = bounds(node("Chat 1", "page tab"))
        add_tab = bounds(node("New chat", "button"))
        assert add_tab.x > first_tab.x and abs((2 * add_tab.y + add_tab.height) - (2 * first_tab.y + first_tab.height)) <= 2
        history = bounds(node("Chat history"))
        pane = bounds(node("Conversation and document details"))
        assert 0 <= first_tab.x - pane.x <= 2
        assert history.x > add_tab.x
        assert 0 <= (pane.x + pane.width) - (history.x + history.width) <= 8
        assert abs((2 * history.y + history.height) - (2 * first_tab.y + first_tab.height)) <= 2
        prepare(ALDER)
        text("Answer ready.")
        click("New chat")
        prepare(BIRCH, excluded=ALDER)
        text("Answer ready.")
        prepare(QUESTION, prior=BIRCH, excluded=ALDER)
        text("Your previous message was: " + BIRCH)

        birch = node(BIRCH, "page tab")
        assert birch.get_component_iface().grab_focus()
        press(process, "-k", "Left")
        wait_for("keyboard switches to Alder", lambda: focused(app, ALDER), process)
        prepare(QUESTION, prior=ALDER, excluded=BIRCH)
        text("Your previous message was: " + ALDER)

        alder = node(ALDER, "page tab")
        assert alder.get_component_iface().grab_focus()
        press(process, "-k", "Delete")
        text("Your previous message was: " + BIRCH)
        library()
        node("Reopen chat " + ALDER, "button")

        def closed_chat_finished():
            path = next((scratch / "data").rglob("chat/*.json"), None)
            if not path:
                return False
            return any(
                turn["answer"] == "Your previous message was: " + ALDER
                and turn["outcome"] == "complete"
                for chat in json.loads(path.read_text(encoding="utf-8"))["chats"]
                if not chat["open"] for turn in chat["messages"]
            )

        wait_for("the closed tab finishes in the background", closed_chat_finished, process)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/offish")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="offish-p316-") as directory:
        scratch = Path(directory)
        workspace = scratch / "pilot"
        workspace.mkdir()
        (workspace / "brief.md").write_text("Local workspace fixture.\n", encoding="utf-8")
        check(args.binary.resolve(), scratch, workspace)
        check(args.binary.resolve(), scratch, workspace, resumed=True)
        stored, = (scratch / "data").rglob("chat/*.json")
        data = json.loads(stored.read_text(encoding="utf-8"))
        assert len(data["chats"]) == 2
        assert data["chats"][0]["messages"][0]["prompt"] == ALDER
        assert not data["chats"][0]["open"]
        assert data["chats"][1]["open"] and not data["chats"][1]["messages"]
        assert BIRCH not in stored.read_text(encoding="utf-8")
        print("PASS tab layout, empty state, isolated follow-ups, close/reopen, restart and deletion", flush=True)


if __name__ == "__main__":
    main()
