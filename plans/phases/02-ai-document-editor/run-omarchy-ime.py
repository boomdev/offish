#!/usr/bin/env python3
"""P2-T05: exercise Fcitx Pinyin in a disposable input-method session on disposable Markdown."""
import argparse
from pathlib import Path
import runpy
import subprocess
import tempfile

native = runpy.run_path(str(Path(__file__).with_name("run-omarchy-conversation.py")))
start, application, focused, descendants, wait_for, press, text_of = (
    native[key] for key in ("start", "application", "focused", "descendants", "wait_for", "press", "text_of")
)


def open_document(app, process):
    row = wait_for("file row", lambda: next((item for item in descendants(app)
                                             if item.get_name() == "◇ ime.md"), None), process)
    assert row.get_action_iface().do_action(0)
    native["focus_window"](process)
    return wait_for("focused Markdown editor", lambda: focused(app, "ime.md", editable=True), process)


def run(binary):
    with tempfile.TemporaryDirectory(prefix="offish-ime-") as directory:
        scratch = Path(directory)
        fixture = scratch / "pilot"
        fixture.mkdir()
        path = fixture / "ime.md"
        path.write_text(" — fixture\n", encoding="utf-8")
        original = path.read_bytes()
        with start(binary, scratch, fixture) as (_, process):
            app = wait_for("accessibility tree", lambda: application(process.pid), process)
            editor = open_document(app, process)
            subprocess.run(["fcitx5-remote", "-s", "pinyin"], check=True)
            if subprocess.check_output(["fcitx5-remote", "-n"], text=True).strip() != "pinyin":
                raise RuntimeError("Select Pinyin in the test session before running this check.")
            press(process, "-M", "ctrl", "-k", "Home", "-m", "ctrl")
            press(process, "-k", "n", "-k", "i", "-k", "h", "-k", "a", "-k", "o")
            assert "你好" not in text_of(editor) and path.read_bytes() == original
            press(process, "-k", "space")
            wait_for("committed Pinyin text", lambda: "你好" in text_of(editor), process)
            press(process, "-M", "ctrl", "-k", "s", "-m", "ctrl")
            try:
                wait_for("Ctrl+S save", lambda: path.read_bytes() != original, process)
            except TimeoutError as error:
                raise RuntimeError(
                    "Ctrl+S left the file unchanged. "
                    f"editor={text_of(editor)!r} disk={path.read_bytes()!r}"
                ) from error
            assert path.read_bytes() == "你好".encode() + original, path.read_bytes()
        with start(binary, scratch, fixture) as (_, process):
            app = wait_for("reopened accessibility tree", lambda: application(process.pid), process)
            editor = open_document(app, process)
            assert "你好" in text_of(editor)
        print("PASS Fcitx Pinyin composition, candidate commit, Ctrl+S and reopen", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    run(parser.parse_args().binary.resolve())
