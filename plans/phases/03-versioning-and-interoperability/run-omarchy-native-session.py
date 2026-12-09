#!/usr/bin/env python3
"""Resume a fixture native session through normal Offish startup on Omarchy."""

import json
import os
from pathlib import Path
import runpy
import tempfile

ROOT = Path(__file__).resolve().parents[3]
TABS = runpy.run_path(str(ROOT / "plans/phases/03-versioning-and-interoperability/run-omarchy-chat-tabs.py"))
start, wait_for, application, descendants, press, with_text, focus_window, text_of, Atspi = (
    TABS[name] for name in (
        "start", "wait_for", "application", "descendants", "press", "with_text", "focus_window",
        "text_of", "Atspi",
    )
)
CANARY = "CANARY-SESSION-0000000000000091"
MARKER = "REPLAY-WINDOW-0000000000000091"
SENTINEL = "WORKSPACE-SENTINEL-0000000000000091"
IDENTITY = "FIXTURE-IDENTITY-0000000000000091"
PROFILE_NAME = "org.offish.desktop"
PINNED = Path.home() / ".local/share/mise/installs/codex/0.172.0/bin/codex"


def write_private(path, payload):
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    path.write_bytes(json.dumps(payload).encode())
    path.chmod(0o600)


def provision(scratch, workspace, *, editing=False):
    profile = scratch / "data" / PROFILE_NAME
    receipt = {
        "version": 1,
        "identity": IDENTITY,
        "workspace_id": 1,
        "workspace": str(workspace.resolve()),
        "app_data": str(profile.resolve()),
        "transport": "simulated",
        "canary": CANARY,
        "replay_marker": MARKER,
        "workspace_sentinel": SENTINEL,
        "start_prompt": f"Remember the approved term {CANARY}.",
        "follow_prompt": "Continue the synthetic exercise.",
        "recall_prompt": "Recall the approved term.",
        "other_prompt": "Independent conversation.",
    }
    if editing:
        receipt.update(version=2, editing_document="draft.md")
        (workspace / "draft.md").write_text("Draft before review.\n", encoding="utf-8")
    write_private(profile / "native-session-prototype" / "receipt.json", receipt)
    write_private(workspace / ".offish-session-fixture", {
        "version": 1, "identity": IDENTITY, "synthetic": True,
    })
    (workspace / "sentinel.txt").write_text(SENTINEL + "\n", encoding="utf-8")
    return profile


def catalog(profile):
    stored = list((profile / "chat").glob("*.json"))
    if len(stored) != 1:
        raise RuntimeError(f"expected one chat catalog, found {stored}")
    return stored[0]


def bindings(profile):
    return json.loads((profile / "native-session-prototype" / "bindings.json").read_text(encoding="utf-8"))


def evidence(profile):
    return json.loads((profile / "native-session-prototype" / "evidence.json").read_text(encoding="utf-8"))


def ask(binary, scratch, workspace, message, *, prior=None, decision=None, read_scope=None):
    os.environ["OFFISH_NATIVE_SESSION_FIXTURE"] = "1"
    with start(binary, scratch, workspace) as (_, process):
        app = wait_for("Offish accessibility tree", lambda: application(process.pid), process)
        focus_window(process)

        def node(name, role=None):
            return wait_for(name, lambda: next((
                item for item in descendants(app) if name in (item.get_name() or "")
                and (role is None or item.get_role_name() == role)
            ), None), process)

        def click(name):
            assert node(name, "button").get_action_iface().do_action(0), name

        if prior:
            wait_for(prior, lambda: with_text(app, prior), process)
        node("Conversation and document details")
        node("Model settings", "combo box").get_component_iface().grab_focus()
        press(process, "-k", "Return")
        provider = node("Provider", "combo box")
        assert provider.get_component_iface().grab_focus()
        press(process, "-k", "Down", "-k", "Return", "-k", "Escape")
        node("Message to Codex")
        if decision:
            mode = node("Mode", "combo box")
            assert mode.get_component_iface().grab_focus()
            press(process, "-k", "Down", "-k", "Return")
            click("Edit file…")
            click(f"Browse {workspace.name}")
            click("Set draft.md as the edit target")
        prompt = node("Message to", "entry")
        assert prompt.get_component_iface().grab_focus()
        press(process, "-M", "ctrl", "-k", "a", "-m", "ctrl", message)

        def send_ready():
            button = next((
                item for item in descendants(app)
                if item.get_name() == "Send message" and item.get_role_name() == "button"
                and item.get_state_set().contains(Atspi.StateType.SENSITIVE)
            ), None)
            return button
        wait_for("Codex send", send_ready, process)
        click("Send message")
        node("Approve conversation context", "dialog")
        if read_scope:
            choices = node("Read access", "combo box")
            assert choices.get_component_iface().grab_focus()
            steps = {"turn": 0, "session": 1, "workspace": 2}[read_scope]
            press(process, "-k", "Home", *(key for _ in range(steps) for key in ("-k", "Down")), "-k", "Return")
            checkbox = node("Allow this document text in the native session")
            assert checkbox.get_component_iface().grab_focus()
            press(process, "-k", "space")
        click("Approve and send")
        if decision:
            click(f"{decision} document change")
            wait_for("review outcome", lambda: with_text(app, f"Change {decision.lower()}ed."), process)
            return process.pid
        try:
            wait_for("answer", lambda: with_text(app, "Answer ready."), process)
        except TimeoutError:
            status = next((text_of(item) for item in descendants(app) if item.get_role_name() == "status bar" and text_of(item)), "")
            raise RuntimeError(f"No answer. {status}") from None
        return process.pid


def desktop_editing(binary, scratch, workspace, profile):
    draft = workspace / "draft.md"
    original = draft.read_bytes()
    ask(binary, scratch, workspace, "Propose a synthetic edit.", decision="Reject", read_scope="session")
    assert draft.read_bytes() == original
    ask(binary, scratch, workspace, "Propose another synthetic edit.", decision="Accept")
    assert draft.read_bytes() != original
    state = evidence(profile)["working_state"]
    assert state["retained"] and state["proposals"][0]["state"] == "rejected"
    print("PASS desktop keyboard scope selection, retained chat access after restart, rejection and acceptance")


def main():
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/offish")
    parser.add_argument("--codex", type=Path, default=PINNED)
    parser.add_argument("--editing", action="store_true", help="Exercise keyboard scopes and inline edit review")
    args = parser.parse_args()
    binary = args.binary.resolve()
    if not args.codex.is_file():
        raise SystemExit(f"Pinned Codex binary is unavailable: {args.codex}")
    os.environ["OFFISH_CODEX_BINARY"] = str(args.codex.resolve())
    with tempfile.TemporaryDirectory(prefix="offish-native-desktop-") as directory:
        scratch = Path(directory)
        workspace = scratch / "workspace"
        workspace.mkdir()
        profile = provision(scratch, workspace, editing=args.editing)
        if args.editing:
            desktop_editing(binary, scratch, workspace, profile)
            return
        ask(binary, scratch, workspace, f"Remember the approved term {CANARY}.")
        first = next(item["handle"] for item in bindings(profile)["bindings"] if item["chat_id"] == 1)
        stored = catalog(profile)
        data = json.loads(stored.read_text(encoding="utf-8"))
        chat = data["chats"][0]
        for index in range(4):
            chat["messages"].append({
                "provider": "codex",
                "id": f"filler-{index}",
                "prompt": f"{MARKER} filler {index}",
                "answer": "filler answer",
                "references": 0,
                "shareable": True,
                "outcome": "complete",
                "sources": [],
            })
        stored.write_text(json.dumps(data), encoding="utf-8")
        stored.chmod(0o600)
        ask(binary, scratch, workspace, "Recall the approved term.", prior="Acknowledged.")
        recalled = evidence(profile)
        handle = next(item["handle"] for item in bindings(profile)["bindings"] if item["chat_id"] == 1)
        if handle != first or not recalled["canary_reached"] or recalled["replay_marker_reached"] or recalled["history_field"] or recalled["workspace_sentinel_reached"]:
            raise SystemExit(f"resume evidence failed: {handle} {recalled}")
        os.environ["OFFISH_NATIVE_SESSION_FIXTURE"] = "1"
        with start(binary, scratch, workspace) as (_, process):
            app = wait_for("Offish accessibility tree", lambda: application(process.pid), process)
            focus_window(process)

            def node(name, role=None):
                return wait_for(name, lambda: next((
                    item for item in descendants(app) if name in (item.get_name() or "")
                    and (role is None or item.get_role_name() == role)
                ), None), process)

            node("Conversation and document details")
            node("New chat", "button").get_action_iface().do_action(0)
            node("Model settings", "combo box").get_component_iface().grab_focus()
            press(process, "-k", "Return")
            provider = node("Provider", "combo box")
            assert provider.get_component_iface().grab_focus()
            press(process, "-k", "Down", "-k", "Return", "-k", "Escape")
            node("Message to Codex")
            prompt = node("Message to", "entry")
            assert prompt.get_component_iface().grab_focus()
            press(process, "-M", "ctrl", "-k", "a", "-m", "ctrl", "Independent conversation.")
            wait_for("Codex send", lambda: next((
                item for item in descendants(app)
                if item.get_name() == "Send message" and item.get_role_name() == "button"
                and item.get_state_set().contains(Atspi.StateType.SENSITIVE)
            ), None), process)
            node("Send message", "button").get_action_iface().do_action(0)
            node("Approve and send", "button").get_action_iface().do_action(0)
            wait_for("second chat answer", lambda: with_text(app, "Answer ready."), process)
        second = evidence(profile)
        handles = {item["chat_id"]: item["handle"] for item in bindings(profile)["bindings"]}
        if handles[1] != first or handles.get(2) == first or second["canary_reached"] or second["workspace_sentinel_reached"]:
            raise SystemExit(f"second chat was not isolated: {handles} {second}")
        record = (profile / "native-session-prototype" / "bindings.json").read_text(encoding="utf-8")
        if "synthetic" in record or CANARY in record or SENTINEL in record:
            raise SystemExit("binding record contains fixture material")
        print("PASS desktop restart retained the provider handle and isolated the second chat", flush=True)


if __name__ == "__main__":
    main()
