#!/usr/bin/env python3
"""Run a command in a nested Hyprland session without desktop portals.

The private session bus uses the system session configuration with
standard_session_servicedirs replaced by one empty temporary servicedir.
D-Bus then has no activatable portal services. at-spi2-registryd is started
directly so the accessibility checks still have a registry.
"""

import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

SESSION_CONFIG = Path("/usr/share/dbus-1/session.conf")
MARKER = "OFFISH_NESTED_DBUS"


def launch_bus():
    if len(sys.argv) < 2:
        print(f"usage: {Path(sys.argv[0]).name} COMMAND [ARGUMENT...]", file=sys.stderr)
        return 2
    with tempfile.TemporaryDirectory(prefix="offish-dbus-") as tmp:
        root = Path(tmp)
        services = root / "services"
        services.mkdir()
        standard = SESSION_CONFIG.read_text(encoding="utf-8")
        rewritten, count = re.subn(
            r"<standard_session_servicedirs\s*/>",
            f"<servicedir>{services}</servicedir>",
            standard,
            count=1,
        )
        if count != 1:
            print(f"{SESSION_CONFIG} has no standard_session_servicedirs element.", file=sys.stderr)
            return 1
        config = root / "session.conf"
        config.write_text(rewritten, encoding="utf-8")
        env = os.environ.copy()
        env[MARKER] = "1"
        completed = subprocess.run(
            [
                "dbus-run-session",
                f"--config-file={config}",
                "--",
                sys.executable,
                "-B",
                str(Path(__file__).resolve()),
                *sys.argv[1:],
            ],
            env=env,
        )
        return completed.returncode


def run_compositor():
    runtime = Path(os.environ["XDG_RUNTIME_DIR"])
    parent = runtime / os.environ["WAYLAND_DISPLAY"]
    if not parent.is_socket():
        print(f"The parent Wayland socket is unavailable: {parent}", file=sys.stderr)
        return 1
    code = 1
    # Hyprland's instance socket must fit in sockaddr_un (108 bytes, including NUL).
    # A longer prefix makes .socket.sock fail once the instance signature is 10 digits.
    with tempfile.TemporaryDirectory(prefix="o") as tmp:
        root = Path(tmp)
        try:
            code = nested_session(root, parent)
        finally:
            mounted = root / "doc"
            if os.path.ismount(mounted):
                subprocess.run(["fusermount3", "-u", str(mounted)], check=False)
    return code


def nested_session(root, parent):
    env = os.environ.copy()
    env.pop(MARKER, None)
    for name in ("DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "HYPRLAND_CMD", "AT_SPI_BUS_ADDRESS"):
        env.pop(name, None)
    env.update(
        HOME=str(root),
        XDG_RUNTIME_DIR=str(root),
        XDG_CONFIG_HOME=str(root),
        XDG_DATA_HOME=str(root),
        XDG_CACHE_HOME=str(root),
        WAYLAND_DISPLAY=str(parent),
        HYPRLAND_NO_SD_NOTIFY="1",
        NO_XDG_ENV_UPDATE="1",
        HYPRLAND_NO_SD_VARS="1",
        XDG_CURRENT_DESKTOP="Hyprland",
        AT_SPI_BUS_ADDRESS=env["DBUS_SESSION_BUS_ADDRESS"],
        GIO_USE_VFS="local",
        GTK_USE_PORTAL="0",
    )
    subprocess.run(
        [
            "dbus-update-activation-environment",
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "XDG_RUNTIME_DIR",
            "AT_SPI_BUS_ADDRESS",
            "GIO_USE_VFS",
            "WAYLAND_DISPLAY",
        ],
        env=env,
        check=True,
    )
    config = root / "hyprland.lua"
    config.write_text(
        'hl.monitor({output="",mode="1600x900@60",position="auto",scale=1})\n'
        "hl.config({animations={enabled=false},xwayland={enabled=false}})\n",
        encoding="utf-8",
    )
    with (root / "log").open("w+", encoding="utf-8") as log:
        compositor = subprocess.Popen(["Hyprland", "-c", str(config)], env=env, stdout=log, stderr=log)
        try:
            sockets = []
            signature = []
            for _ in range(150):
                sockets = list(root.glob("wayland-*"))
                signature = list(root.glob("hypr/*/.socket.sock"))
                if signature and any(item.is_socket() for item in sockets):
                    break
                if compositor.poll() is not None:
                    break
                time.sleep(0.1)
            else:
                log.seek(0)
                print(log.read()[-4400:], file=sys.stderr)
                raise RuntimeError("nested compositor timeout")
            if compositor.poll() is not None:
                log.seek(0)
                print(log.read()[-3000:], file=sys.stderr)
                return 1
            env.update(
                WAYLAND_DISPLAY=next(item.name for item in sockets if item.is_socket()),
                HYPRLAND_INSTANCE_SIGNATURE=signature[0].parent.name,
            )
            subprocess.run(["hyprctl", "monitors", "-j"], env=env, stdout=subprocess.DEVNULL, check=True)
            env["AT_SPI_BUS_ADDRESS"] = env["DBUS_SESSION_BUS_ADDRESS"]
            registry = subprocess.Popen(["/usr/lib/at-spi2-registryd"], env=env, stdout=log, stderr=log)
            try:
                time.sleep(0.3)
                return subprocess.run(sys.argv[1:], env=env).returncode
            finally:
                registry.terminate()
                try:
                    registry.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    registry.kill()
                    registry.wait()
        finally:
            compositor.terminate()
            try:
                compositor.wait(timeout=3)
            except subprocess.TimeoutExpired:
                compositor.kill()
                compositor.wait()


if __name__ == "__main__":
    if os.environ.get(MARKER) == "1":
        raise SystemExit(run_compositor())
    raise SystemExit(launch_bus())
