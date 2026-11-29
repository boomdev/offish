#!/usr/bin/env python3
"""Measure key injection to visible glyphs in the installed editor on Omarchy."""
import argparse
import io
import math
import os
import re
from pathlib import Path
import runpy
import statistics
import subprocess
import tempfile
import time

from PIL import Image, ImageChops

native = runpy.run_path(str(Path(__file__).with_name("run-omarchy-conversation.py")))
start, application, focused, wait_for, descendants, hyprland, press = (
    native[key] for key in ("start", "application", "focused", "wait_for", "descendants", "hyprland", "press")
)
Atspi = native["Atspi"]


def timed_key(key):
    # wtype creates a virtual keyboard and keymap for each invocation.
    # Start at its Wayland key-down request, excluding this setup time.
    started = time.monotonic()
    proc = subprocess.Popen(["wtype", key], env={**os.environ, "WAYLAND_DEBUG": "client"},
                            stderr=subprocess.PIPE)
    for line in proc.stderr:
        if b"zwp_virtual_keyboard_v1" in line and b".key(" in line and line.rstrip().endswith(b", 1)"):
            return proc, started
    proc.wait()
    raise RuntimeError("wtype did not emit a Wayland key-down request")


def presented_raster(geometry):
    # The compositor supplies the presentation time for the captured frame.
    shot = subprocess.run(["grim", "-s", "1", "-g", geometry, "-t", "ppm", "-"],
                          env={**os.environ, "WAYLAND_DEBUG": "client"}, capture_output=True,
                          timeout=3, check=True)
    frame = re.search(rb"(?:zwlr_screencopy_frame_v1[#@]\d+\.ready|ext_image_copy_capture_frame_v1[#@]\d+\.presentation_time)\((\d+), (\d+), (\d+)\)", shot.stderr)
    if not frame:
        raise RuntimeError("Capture protocol did not supply a presentation timestamp: " +
                           str([line[:150] for line in shot.stderr.splitlines() if b"ready(" in line or b"presentation_time" in line]))
    hi, lo, ns = map(int, frame.groups())
    return Image.open(io.BytesIO(shot.stdout)).convert("RGB").tobytes(), (hi * 2**32 + lo) + ns / 1e9


def raster(geometry):
    data = subprocess.check_output(["grim", "-s", "1", "-g", geometry, "-t", "ppm", "-"], timeout=3)
    return Image.open(io.BytesIO(data)).convert("RGB").tobytes()


def measure(process, app, editor, count):
    # Alternate two distinct glyphs in the first character cell.
    press(process, "-M", "ctrl", "-k", "Home", "-m", "ctrl")
    time.sleep(.2)
    # First make the document dirty so samples measure steady-state typing.
    press(process, "-k", "End", "-k", "period", "-k", "Home")
    time.sleep(.25)
    text = editor.get_text_iface()
    assert text.set_caret_offset(0)
    left = text.get_character_extents(0, Atspi.CoordType.WINDOW)
    right = text.get_character_extents(1, Atspi.CoordType.WINDOW)
    window = hyprland("activewindow")
    assert window["pid"] == process.pid and right.x > left.x and left.height > 0, (left, right)
    x, y = window["at"]
    width, height = window["size"]
    window_geometry = f"{x},{y} {width}x{height}"
    monitors = hyprland("monitors")
    monitor = next((item for item in monitors
                    if item["x"] <= x < item["x"] + item["width"]
                    and item["y"] <= y < item["y"] + item["height"]), None)
    scale = monitor["scale"] if monitor else "unknown"
    name = monitor.get("name", "unknown") if monitor else "unknown"
    print(f"window {width}x{height} at {x},{y} on {name} scale {scale}", flush=True)

    def select_first():
        if text.get_n_selections():
            assert text.set_selection(0, 0, 1)
        else:
            assert text.add_selection(0, 1)

    def capture_window():
        if hyprland("activewindow").get("pid") != process.pid:
            raise RuntimeError("Test window lost focus")
        return Image.frombytes("RGB", (width, height), raster(window_geometry))

    # Calibrate against real rendered text. Window-relative text bounds
    # from AT-SPI can differ from compositor coordinates under scaling.
    select_first()
    press(process, "i")
    time.sleep(.25)
    before_image = capture_window()
    select_first()
    press(process, "W")
    time.sleep(.25)
    assert Atspi.Text.get_text(text, 0, 1) == "W"
    after_image = capture_window()
    diff = ImageChops.difference(before_image, after_image).convert("L").point(lambda v: 255 if v > 64 else 0)
    box = diff.getbbox()
    assert box is not None, "No visible raster change"
    print("Calibration changed bounds", box, "AT-SPI", (left.x,left.y,right.x,left.y+left.height), flush=True)
    box = (max(left.x + 1, box[0]), max(left.y, box[1]),
           min(right.x, box[2]), min(left.y + left.height, box[3]))
    assert box[0] < box[2] and box[1] < box[3], box
    before = before_image.crop(box).tobytes()
    after = after_image.crop(box).tobytes()
    geometry = f"{x+box[0]},{y+box[1]} {box[2]-box[0]}x{box[3]-box[1]}"
    mask = [i for i, (a, b) in enumerate(zip(before, after)) if abs(a-b) > 64]
    assert len(mask) > 24, f"Glyphs did not change at {geometry}"
    samples = []
    for index in range(count):
        if hyprland("activewindow").get("pid") != process.pid:
            raise RuntimeError("Test window lost focus")
        expected, key = (before, "i") if index % 2 == 0 else (after, "W")
        select_first()
        time.sleep(.05)
        injector, started = timed_key(key)
        try:
            while True:
                current, presented = presented_raster(geometry)
                if sum(abs(current[i]-expected[i]) < 32 for i in mask) >= .9 * len(mask):
                    elapsed = presented - started
                    if not 0 <= elapsed < 2:
                        raise RuntimeError(f"Capture clock and key clock disagree ({elapsed:.6f} s)")
                    samples.append(elapsed * 1000)
                    break
                if time.monotonic() - started > 2:
                    raise RuntimeError(f"Expected glyph did not appear at {geometry}, sample {index}")
        finally:
            injector.communicate(timeout=2)
        if injector.returncode:
            raise RuntimeError("Key injection failed")
        time.sleep(.15)
    memory = peak_memory(process.pid)
    print(f"n={count} p50={statistics.median(samples):.1f} ms p95={sorted(samples)[math.ceil(.95*count)-1]:.1f} ms "
          f"max={max(samples):.1f} ms, {memory}", flush=True)


def peak_memory(root):
    rows = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        try:
            status = (entry / "status").read_text(errors="replace")
            command = (entry / "cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace")
        except OSError:
            continue
        ppid = hwm = None
        for line in status.splitlines():
            if line.startswith("PPid:"):
                ppid = int(line.split()[1])
            elif line.startswith("VmHWM:"):
                hwm = int(line.split()[1])
        rows[pid] = {"ppid": ppid, "hwm": hwm or 0, "command": command}
    children = {}
    for pid, row in rows.items():
        children.setdefault(row["ppid"], []).append(pid)
    web = network = 0
    pending = [root]
    seen = {root}
    while pending:
        current = pending.pop()
        for child in children.get(current, []):
            if child in seen:
                continue
            seen.add(child)
            pending.append(child)
            command = rows[child]["command"]
            if "WebKitWebProcess" in command:
                web += rows[child]["hwm"]
            elif "WebKitNetworkProcess" in command:
                network += rows[child]["hwm"]
    host = rows.get(root, {}).get("hwm", 0)
    return (f"host VmHWM {host} kB, WebKitWebProcess VmHWM {web} kB, "
            f"WebKitNetworkProcess VmHWM {network} kB, combined VmHWM {host + web + network} kB")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--samples", type=int, default=40)
    args = parser.parse_args()
    if args.samples < 20: parser.error("Use at least 20 samples for p95.")
    with tempfile.TemporaryDirectory(prefix="offish-paint-") as directory:
        scratch = Path(directory)
        fixture = scratch / "pilot"
        fixture.mkdir()
        name = "scale.md"
        (fixture/name).write_text("iiiiiiiiMMMMMMMM pilot line\n\n" + "A short Markdown paragraph for the pilot.\n\n"*7142 + "Final three words\n")
        assert len((fixture/name).read_text().split()) == 50000
        with start(args.binary.resolve(), scratch, fixture) as (_, process):
            app = wait_for("accessibility tree", lambda: application(process.pid), process)
            row = wait_for(name, lambda: next((n for n in descendants(app) if n.get_name() == "◇ "+name), None), process)
            row.get_action_iface().do_action(0)
            native["focus_window"](process)
            for index, mode in enumerate(("live preview", "simple")):
                if index:
                    control = next(n for n in descendants(app) if n.get_name() == "Markdown editing mode")
                    assert control.get_component_iface().grab_focus()
                    press(process, "-k", "Down")
                editor = wait_for("focused editor", lambda: focused(app, name, editable=True), process)
                print(mode, flush=True)
                measure(process, app, editor, args.samples)


if __name__ == "__main__":
    main()
