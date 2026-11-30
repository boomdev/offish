import json
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
import tempfile
import time
from types import SimpleNamespace
import unittest


ROOT = Path(__file__).resolve().parents[3]
RUNNER = ROOT / ".codex" / "cursor_runner.py"
runner = runpy.run_path(str(RUNNER))

FAKE_AGENT = r"""
import json
import os
from pathlib import Path
import sys
import time

def emit(**event):
    print(json.dumps(event), flush=True)

mode = os.environ["OFFISH_TEST_AGENT"]
if sys.argv[1:] == ["models"]:
    print("grok-4.7-medium - Grok 4.7 Medium\ngrok-4.7-high - Grok 4.7 High")
    sys.exit(0)
if mode == "permission":
    sys.exit("EACCES: permission denied creating Cursor session directory")

model = sys.argv[sys.argv.index("--model") + 1]
assert "--force" in sys.argv and sys.argv[sys.argv.index("--sandbox") + 1] == "enabled"
label = {"grok-4.7-medium": "Medium", "grok-4.7-high": "High"}[model]
emit(type="system", subtype="init", model="Grok 4.7 256K " + ("Extra High" if mode == "wrong" else label))
if mode == "wrong":
    time.sleep(20)

def action(subtype, ident, name, args):
    emit(type="tool_call", subtype=subtype, call_id=str(ident), tool_call={name: {"args": args}})

if mode == "building":
    action("started", 1, "shellToolCall", {"command": "node --test"})
    time.sleep(1.8)
    action("completed", 1, "shellToolCall", {"command": "node --test"})
else:
    target = Path("apps/desktop/layout.mjs")
    args = {"path": str(target)}
    action("started", 1, "editToolCall", args)
    if mode == "cosmetic":
        target.write_text(target.read_text() + "\n// Just looking around\n")
    elif mode == "retry":
        assert "const editorMin = 281;" in target.read_text()
        target.write_text(target.read_text().replace("const editorMin = 281;", "const editorMin = 283;"))
    else:
        target.write_text(target.read_text().replace("const editorMin = 280;", "const editorMin = 281;"))
    action("completed", 1, "editToolCall", args)
if mode in {"stall", "cosmetic"}:
    for ident in range(2, 5):
        action("started", ident, "readToolCall", {"path": "file.mjs", "limit": 20})
        action("completed", ident, "readToolCall", {"path": "file.mjs", "limit": 20})
    time.sleep(20)
if mode == "quiet":
    time.sleep(20)
emit(type="result", subtype="success", is_error=False, result="Validated", usage={"outputTokens": 12})
"""


class ClassificationTests(unittest.TestCase):
    def test_exploration_and_quiet_states(self):
        args = SimpleNamespace(read_limit=15, repeat_limit=3, first_edit_seconds=90, idle_seconds=120)
        progress = runner["Progress"](args, "baseline", 0)
        progress.observe({"type": "system", "subtype": "init", "model": "Grok 4.7 Medium"}, 1)
        self.assertEqual(progress.classify(91)[0], "quiet-stream")
        progress.observe({"type": "thinking", "subtype": "delta"}, 92)
        self.assertEqual(progress.classify(92)[0], "reasoning-without-progress")

        for i in range(15):
            progress.observe({
                "type": "tool_call", "subtype": "completed", "call_id": str(i),
                "tool_call": {"grepToolCall": {"args": {"pattern": str(i)}}},
            }, 94)
        self.assertEqual(progress.classify(94)[0], "excessive-exploration")
        progress.acknowledge_change("implementation", 95)
        self.assertEqual(progress.classify(95), ("implementing", None))
        progress.acknowledge_change("baseline", 96)
        self.assertEqual(progress.last_progress, 95)
        progress.observe({"type": "thinking", "subtype": "delta"}, 215)
        self.assertEqual(progress.classify(215), ("reasoning-without-progress", "no meaningful progress within limit"))

    def test_equivalent_search_ignores_output_preferences_but_preserves_filters(self):
        key = runner["exploration_key"]
        plain = {"pattern": "text", "path": "file"}
        self.assertEqual(
            key("grepToolCall", plain),
            key("grepToolCall", {**plain, "outputMode": "count", "offset": 0, "multiline": False}),
        )
        self.assertNotEqual(key("grepToolCall", plain), key("grepToolCall", {**plain, "glob": "*.mjs"}))
        self.assertNotEqual(
            key("globToolCall", {"globPattern": "a.*"}),
            key("globToolCall", {"globPattern": "b.*"}),
        )


class ProcessTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name)
        self.root = self.base / "repo"
        subprocess.run(
            ["git", "clone", "--quiet", "--local", "--no-hardlinks", str(ROOT), str(self.root)],
            check=True, capture_output=True,
        )
        self.logs = self.root / ".codex/work/logs"
        self.logs.mkdir(parents=True)
        (self.logs.parent / "spec.md").write_text("Implement and validate the assigned change.\n")
        self.agent = self.base / "agent"
        self.agent.write_text(f"#!{sys.executable}\n{FAKE_AGENT}")
        self.agent.chmod(0o700)

    def start(self, mode, effort="medium", **settings):
        options = [word for name, value in settings.items()
                   for word in (f"--{name.replace('_', '-')}", str(value))]
        return subprocess.Popen(
            [sys.executable, "-B", str(RUNNER), "--effort", effort, *options, ".codex/work/spec.md"],
            cwd=self.root,
            env={**os.environ, "PATH": f"{self.base}:{os.environ['PATH']}", "OFFISH_TEST_AGENT": mode},
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )

    def collect(self, process, code):
        try:
            output, errors = process.communicate(timeout=12)
        except subprocess.TimeoutExpired:
            process.terminate()
            process.communicate(timeout=8)
            raise
        self.assertEqual(process.returncode, code, (output, errors))
        evidence = next(line.split(": ", 1)[1] for line in output.splitlines()
                        if line.startswith("Cursor evidence directory: "))
        run = self.root / evidence
        self.assertEqual((run / "wrapper.exit").read_text(), f"{code}\n")
        return run, json.loads((run / "outcome.json").read_text())

    def test_stall_preserves_partial_edits_and_allows_a_corrected_retry(self):
        run, result = self.collect(self.start("stall"), 76)
        self.assertEqual(result["state"], "repeated-exploration")
        self.assertIn("3 substantially identical", result["reason"])
        self.assertIn("apps/desktop/layout.mjs", (run / "status.after").read_text())
        self.assertIsNotNone(json.loads((run / "progress.json").read_text())["first_edit_seconds"])
        (self.logs.parent / "spec.md").write_text("Preserve the partial change and correct the width.\n")
        retry, result = self.collect(self.start("retry"), 0)
        self.assertEqual(result["state"], "completed")
        self.assertIn("Grok 4.7 256K Medium", (retry / "model.txt").read_text())
        self.assertEqual((retry / "report.md").read_text(), "Validated\n")
        self.assertEqual(json.loads((retry / "usage.json").read_text()), {"outputTokens": 12})

    def test_cosmetic_edits_do_not_count(self):
        run, _ = self.collect(self.start("cosmetic"), 76)
        progress = json.loads((run / "progress.json").read_text())
        self.assertIsNone(progress["first_edit_seconds"])
        self.assertEqual(progress["reads_before_first_edit"], 3)

    def test_active_validation_is_not_stopped_by_inactivity_limits(self):
        _, result = self.collect(self.start("building", first_edit_seconds=1, idle_seconds=1), 0)
        self.assertEqual(result["state"], "completed")

    def test_unknown_route_is_infrastructure(self):
        run, result = self.collect(self.start("wrong"), 69)
        self.assertEqual(result["state"], "infrastructure")
        self.assertIn("unexpected model or effort", result["reason"])
        self.assertIn("Extra High", (run / "model.txt").read_text())

    def test_explicit_high_route_is_honored(self):
        run, result = self.collect(self.start("building", effort="high"), 0)
        self.assertEqual(result["state"], "completed")
        self.assertIn("Grok 4.7 256K High", (run / "model.txt").read_text())

    def test_records_task_correlation_without_changing_execution(self):
        run, result = self.collect(self.start("retryable", metrics_task="task-1", metrics_package="slice-1"), 0)
        marker = json.loads((run / "metrics.json").read_text())
        self.assertEqual((marker["task"], marker["package"], marker["effort"]), ("task-1", "slice-1", "medium"))
        self.assertIn("attempt", marker)
        self.assertEqual(result["state"], "completed")

    def test_explicit_deadline_can_interrupt_active_tool(self):
        run, result = self.collect(self.start("building", timeout=1), 124)
        self.assertEqual(result["state"], "deadline")
        self.assertEqual((run / "agent.exit").read_text(), "143\n")

    def test_permission_reason_is_infrastructure(self):
        _, result = self.collect(self.start("permission"), 69)
        self.assertIn("permission or session storage", result["reason"])

    def test_external_termination_records_reason_and_preserves_evidence(self):
        process = self.start("quiet")
        limit = time.monotonic() + 5
        while time.monotonic() < limit:
            if any('"model": "Grok' in file.read_text() for file in self.logs.glob("*/progress.json")):
                break
            time.sleep(0.05)
        process.send_signal(signal.SIGTERM)
        run, result = self.collect(process, 143)
        self.assertEqual(result["state"], "interrupted")
        self.assertIn("SIGTERM", result["reason"])
        self.assertEqual((run / "agent.exit").read_text(), "143\n")
        self.assertTrue((run / "status.after").is_file())


if __name__ == "__main__":
    unittest.main()
