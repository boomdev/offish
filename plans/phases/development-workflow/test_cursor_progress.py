import contextlib
import io
import json
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch


monitor = runpy.run_path(str(Path(__file__).with_name("show-cursor-progress.py")))
show = monitor["show"]


class CursorProgressTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.run_dir = Path(directory.name)
        self.events = self.run_dir / "events.jsonl"

    def write_events(self, *events):
        self.events.write_text("".join(json.dumps(event) + "\n" for event in events))

    def output(self, follow=False):
        result = io.StringIO()
        with contextlib.redirect_stdout(result):
            show(self.run_dir, follow)
        return result.getvalue()

    def test_summarizes_tools_without_payloads(self):
        tool_call = {
            "toolCallId": "shell-1",
            "startedAtMs": "1000",
            "shellToolCall": {"args": {"command": "PRIVATE_COMMAND"}},
        }
        started = {"type": "tool_call", "subtype": "started", "tool_call": tool_call}
        completed_call = {
            **tool_call,
            "completedAtMs": "1250",
            "shellToolCall": {
                "result": {"isBackground": False, "success": {"exitCode": 2, "stdout": "PRIVATE_OUTPUT"}}
            },
        }
        self.write_events(
            {"type": "user", "message": "PRIVATE_PROMPT"},
            started,
            {"type": "tool_call", "subtype": "completed", "tool_call": completed_call},
            {"type": "thinking", "text": "PRIVATE_THOUGHT"},
            {"type": "result", "subtype": "success", "result": "PRIVATE_REPORT"},
        )
        (self.run_dir / "agent.exit").write_text("0\n")
        output = self.output()
        self.assertIn("Completed shell [success, exit 2] (0.25s)", output)
        self.assertIn("0 tool calls without a completion event", output)
        self.assertIn("Cursor exit 0 · Result success", output)
        self.assertNotIn("PRIVATE", output)

    def test_reports_interruption_with_partial_event(self):
        self.write_events({
            "type": "tool_call",
            "subtype": "started",
            "call_id": "edit-1",
            "tool_call": {"editToolCall": {"args": {"path": "example.mjs"}}},
        })
        with self.events.open("a") as log:
            log.write('{"type":')
        output = self.output()
        self.assertIn('Started edit "example.mjs"', output)
        self.assertIn("1 tool call without a completion event", output)
        self.assertIn("Cursor exit unrecorded · Result unrecorded", output)
        self.assertIn("malformed or incomplete", output)

    def test_follow_reports_heartbeat_and_reads_final_events(self):
        self.events.write_text('{"type":"result"')

        def finish(_delay):
            with self.events.open("a") as log:
                log.write(',"subtype":"success"}\n')
            (self.run_dir / "agent.exit").write_text("0\n")

        with patch("time.monotonic", side_effect=[0, 15, 16]), patch("time.sleep", side_effect=finish):
            output = self.output(follow=True)
        self.assertIn("Last event received 15s ago", output)
        self.assertIn("Cursor exit 0 · Result success", output)
        self.assertNotIn("malformed", output)

    def test_follow_stops_when_catalog_fails(self):
        (self.run_dir / "models.exit").write_text("1\n")
        self.assertIn("Catalog exit 1 · Cursor exit unrecorded", self.output(follow=True))

    def test_follow_waits_for_supervisor_after_agent_exit(self):
        (self.run_dir / "agent.exit").write_text("143\n")
        (self.run_dir / "progress.json").write_text('{"state":"reasoning-without-progress"}')

        def finish(_delay):
            (self.run_dir / "outcome.json").write_text(
                '{"state":"repeated-exploration","reason":"3 substantially identical calls"}'
            )
            (self.run_dir / "wrapper.exit").write_text("76\n")

        with patch("time.sleep", side_effect=finish):
            output = self.output(follow=True)
        self.assertIn("Wrapper exit 76 · Supervisor repeated-exploration (3 substantially identical calls)", output)


if __name__ == "__main__":
    unittest.main()
