#!/usr/bin/env python3
"""Show a Cursor wrapper run without printing prompt or tool payloads."""

import argparse
from collections import Counter
from datetime import datetime, timezone
import json
from pathlib import Path
import time


HEARTBEAT_SECONDS = 15


def timestamp(milliseconds):
    if milliseconds is None:
        return "--:--:--"
    return datetime.fromtimestamp(int(milliseconds) / 1000, timezone.utc).strftime("%H:%M:%SZ")


class Progress:
    def __init__(self):
        self.counts = Counter()
        self.pending = set()
        self.last_event = "waiting for events"
        self.result = None

    def update(self, event):
        kind = event.get("type")
        subtype = event.get("subtype")
        self.last_event = f"{kind}/{subtype}" if subtype else str(kind)
        if kind == "system" and subtype == "init":
            return f"Model {json.dumps(event.get('model'))}"
        if kind == "result":
            self.result = subtype
            duration = event.get("duration_ms")
            return f"Result {subtype}" + (f" after {duration / 1000:.1f}s" if duration else "")
        if kind in ("connection", "retry"):
            return self.last_event
        if kind != "tool_call":
            return None

        call = event.get("tool_call", {})
        tool, details = next(
            ((name, details) for name, details in call.items() if name.endswith("ToolCall")),
            (call.get("function", {}).get("name", "unknown"), {}),
        )
        call_id = event.get("call_id") or call.get("toolCallId")
        path = details.get("args", {}).get("path")
        name = tool.removesuffix("ToolCall")
        description = name
        if path:
            description += f" {json.dumps(path)}"
        if subtype == "started":
            self.counts[f"{name} started"] += 1
            if call_id:
                self.pending.add(call_id)
            return f"Started {description}"
        if subtype != "completed":
            return None

        self.pending.discard(call_id)
        result = details.get("result") or {}
        outcome, payload = next(
            ((key, value) for key, value in result.items() if key != "isBackground"),
            ("unknown", None),
        )
        self.counts[f"{name} {outcome}"] += 1
        started, completed = call.get("startedAtMs"), call.get("completedAtMs")
        elapsed = f" ({(int(completed) - int(started)) / 1000:.2f}s)" if started and completed else ""
        exit_code = payload.get("exitCode") if isinstance(payload, dict) else None
        status = f", exit {exit_code}" if isinstance(exit_code, int) else ""
        return f"Completed {description} [{outcome}{status}]{elapsed}"

    def summary(self):
        tools = ", ".join(f"{name}: {count}" for name, count in sorted(self.counts.items()))
        pending = len(self.pending)
        calls = "call" if pending == 1 else "calls"
        return (
            f"Last event {self.last_event} · "
            f"{pending} tool {calls} without a completion event · {tools or 'no tool calls'}"
        )


def read_status(run, name):
    try:
        return int((run / name).read_text().strip())
    except (FileNotFoundError, ValueError):
        return None


def read_controller_status(run):
    for name in ("outcome.json", "progress.json"):
        try:
            return json.loads((run / name).read_text())
        except (FileNotFoundError, ValueError):
            continue
    return None


def controller_message(controller):
    if not controller:
        return ""
    state = controller.get("state", "unknown")
    reason = controller.get("reason")
    return f" · Supervisor {state}" + (f" ({reason})" if reason else "")


def show(run, follow):
    events = run / "events.jsonl"
    progress = Progress()
    last_event_at = last_heartbeat = time.monotonic()
    last_tool_at = None
    offset = 0
    malformed = 0
    while True:
        agent_exit = read_status(run, "agent.exit")
        catalog_exit = read_status(run, "models.exit")
        wrapper_exit = read_status(run, "wrapper.exit")
        controller = read_controller_status(run)
        if events.is_file():
            with events.open("rb") as stream:
                stream.seek(offset)
                for line in stream:
                    if follow and not line.endswith(b"\n"):
                        break
                    offset += len(line)
                    try:
                        event = json.loads(line)
                    except ValueError:
                        malformed += 1
                        continue
                    if not isinstance(event, dict):
                        malformed += 1
                        continue
                    last_event_at = time.monotonic()
                    if event.get("type") == "tool_call":
                        last_tool_at = last_event_at
                    message = progress.update(event)
                    if message:
                        print(f"{timestamp(event.get('timestamp_ms'))} {message}", flush=True)

        legacy_exit = controller is None and (agent_exit is not None or catalog_exit not in (None, 0))
        if not follow or wrapper_exit is not None or legacy_exit:
            break
        now = time.monotonic()
        if now - last_heartbeat >= HEARTBEAT_SECONDS:
            last_tool = (
                f"last tool event {now - last_tool_at:.0f}s ago" if last_tool_at is not None
                else "no tool event received"
            )
            print(
                f"Last event received {now - last_event_at:.0f}s ago · {last_tool} · "
                f"{progress.summary()}{controller_message(controller)}",
                flush=True,
            )
            last_heartbeat = now
        time.sleep(0.5)

    print(progress.summary())
    catalog_status = catalog_exit if catalog_exit is not None else "unrecorded"
    agent_status = agent_exit if agent_exit is not None else "unrecorded"
    supervisor = f" · Wrapper exit {wrapper_exit}" if wrapper_exit is not None else ""
    print(
        f"Catalog exit {catalog_status} · Cursor exit {agent_status} · "
        f"Result {progress.result or 'unrecorded'}{supervisor}{controller_message(controller)}"
    )
    stderr = run / "stderr.log"
    if stderr.is_file() and stderr.stat().st_size:
        print(f"Cursor stderr saved in {stderr}")
    if malformed or (events.is_file() and events.stat().st_size > offset):
        print("The event log contains malformed or incomplete lines.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path, help="evidence directory printed by run-cursor.sh")
    parser.add_argument("--follow", action="store_true", help="monitor until an exit is recorded")
    args = parser.parse_args()
    if not args.run.is_dir():
        parser.error("run must be an existing evidence directory")
    try:
        show(args.run, args.follow)
    except KeyboardInterrupt:
        raise SystemExit(130) from None
