#!/usr/bin/env python3
"""P2-T06: extract a candidate, replace it with the next build, and keep settings."""

import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile

native = runpy.run_path(str(Path(__file__).with_name("run-omarchy-conversation.py")))
application, descendants, wait_for = (native[key] for key in ("application", "descendants", "wait_for"))


def extract(archive, destination):
    destination.mkdir(parents=True)
    subprocess.run(["tar", "-xzf", str(archive), "-C", str(destination)], check=True)
    binaries = [path for path in destination.rglob("offish") if path.is_file() and os.access(path, os.X_OK)]
    if len(binaries) != 1:
        raise RuntimeError(f"Expected one offish executable in {archive}, found {binaries}")
    return binaries[0]


@contextmanager
def launch(binary, scratch, fixture=None):
    env = os.environ.copy()
    env["GDK_BACKEND"] = "wayland"
    env.pop("NO_AT_BRIDGE", None)
    env.pop("WEBKIT_DISABLE_ACCESSIBILITY", None)
    for kind in ("CONFIG", "DATA", "CACHE"):
        env[f"XDG_{kind}_HOME"] = str(scratch / kind.lower())
    command = [str(binary)]
    if fixture is not None:
        command.append(str(fixture))
    with (scratch / f"{binary.parent.parent.name}.log").open("w+", encoding="utf-8") as log:
        process = subprocess.Popen(command, env=env, stdout=log, stderr=log)
        try:
            yield process
        except Exception as error:
            log.seek(0)
            raise RuntimeError(f"{error}\n{log.read().strip()}".strip()) from error
        finally:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=3)


def catalog_path(scratch):
    return scratch / "config" / "org.offish.desktop" / "workspaces.json"


def run(current, nxt):
    with tempfile.TemporaryDirectory(prefix="offish-install-") as directory:
        prefix = Path(directory)
        workspace = prefix / "workspace"
        workspace.mkdir()
        (workspace / "note.md").write_text("Settings should survive replacement.\n", encoding="utf-8")
        scratch = prefix / "state"
        scratch.mkdir()
        current_binary = extract(current, prefix / "current")
        with launch(current_binary, scratch, workspace) as process:
            app = wait_for("installed accessibility tree", lambda: application(process.pid), process)
            wait_for("opened note", lambda: next((item for item in descendants(app)
                                                  if item.get_name() == "◇ note.md"), None), process)
        stored = json.loads(catalog_path(scratch).read_text(encoding="utf-8"))
        assert stored["saved"], stored
        roots = stored["saved"][0]["roots"]
        stored["saved"][0]["custom_name"] = "Kept settings"
        catalog_path(scratch).write_text(json.dumps(stored, indent=2) + "\n", encoding="utf-8")
        next_binary = extract(nxt, prefix / "next")
        assert current_binary.resolve() != next_binary.resolve()
        assert current_binary.is_file() and next_binary.is_file()
        with launch(next_binary, scratch) as process:
            exe = Path(f"/proc/{process.pid}/exe").resolve()
            assert exe == next_binary.resolve(), exe
            app = wait_for("replaced accessibility tree", lambda: application(process.pid), process)
            wait_for("saved workspace name", lambda: next((item for item in descendants(app)
                    if "Kept settings" in f"{item.get_name() or ''} {native['text_of'](item)}"), None), process)
            wait_for("reopened note", lambda: next((item for item in descendants(app)
                                                    if item.get_name() == "◇ note.md"), None), process)
        reopened = json.loads(catalog_path(scratch).read_text(encoding="utf-8"))
        assert reopened["saved"][0]["custom_name"] == "Kept settings", reopened
        assert reopened["saved"][0]["roots"] == roots, reopened
        print("PASS extracted install, side-by-side replacement, and saved workspace", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--current", type=Path, required=True)
    parser.add_argument("--next", type=Path, required=True)
    args = parser.parse_args()
    run(args.current.resolve(), args.next.resolve())
