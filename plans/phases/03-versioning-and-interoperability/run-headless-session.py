"""Run a Linux desktop probe in a private Sway, D-Bus and AT-SPI session."""

from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def desktop(command):
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    os.environ["AT_SPI_BUS_ADDRESS"] = os.environ["DBUS_SESSION_BUS_ADDRESS"]
    config = runtime / "sway.conf"
    with config.open("x", encoding="utf-8") as file:
        file.write("swaybg_command -\n")
    with ExitStack() as processes:
        sway = subprocess.Popen(["sway", "-c", config])
        processes.callback(stop, sway)
        registry = subprocess.Popen(["/usr/lib/at-spi2-registryd"])
        processes.callback(stop, registry)
        subprocess.run(["gdbus", "wait", "--session", "--timeout", "5",
                        "org.a11y.atspi.Registry"], check=True)
        for _ in range(100):
            if sway.poll() is not None or registry.poll() is not None:
                break
            socket = next((p for p in runtime.glob("wayland-*") if p.is_socket()), None)
            if socket:
                os.environ["WAYLAND_DISPLAY"] = socket.name
                return subprocess.call(command)
            time.sleep(0.05)
        raise RuntimeError("Private display or accessibility registry unavailable")


def main(command):
    if not command:
        sys.exit("Usage: run-headless-session.py COMMAND [ARGUMENT ...]")
    if os.environ.pop("OFFISH_HEADLESS_SESSION", None) == "1":
        return desktop(command)
    # D-Bus activation inherits its environment at startup. Changing the
    # runtime only inside the probe can replace the desktop's AT-SPI socket.
    with tempfile.TemporaryDirectory(prefix="offish-ui-") as tmp:
        env = dict(PATH=os.environ["PATH"], HOME=tmp, XDG_RUNTIME_DIR=tmp,
                   WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1", WLR_RENDERER="pixman",
                   GSETTINGS_BACKEND="memory", GIO_USE_VFS="local", GTK_USE_PORTAL="0",
                   WEBKIT_DISABLE_DMABUF_RENDERER="1", LANG="C.UTF-8", OFFISH_HEADLESS_SESSION="1")
        return subprocess.call(["dbus-run-session", "--", sys.executable, "-B", __file__, *command], env=env)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
