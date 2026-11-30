import contextlib
import csv
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
import uuid

import metrics
from metrics_telemetry import collect_codex, find_turn, process_start

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = Path(__file__).with_name("metrics.py")
PARENT = str(uuid.uuid4())
CHILD = str(uuid.uuid4())
FIRST = str(uuid.uuid4())
SECOND = str(uuid.uuid4())
OTHER = str(uuid.uuid4())


def at(second):
    return f"2026-11-29T20:00:{second:02d}.000Z"


def usage(n):
    return dict(input_tokens=n, cached_input_tokens=n // 2, output_tokens=n,
                reasoning_output_tokens=n // 3, total_tokens=2 * n)


def event(second, kind, **payload):
    return {"timestamp": at(second), "type": kind, "payload": payload}


def begin(second, turn, root=None, model="gpt-6.2-sol"):
    root = root or turn
    return [
        event(second, "event_msg", type="task_started", turn_id=turn, root_turn_id=root),
        event(second, "turn_context", turn_id=turn, root_turn_id=root, model=model, effort="medium"),
    ]


def tokens(second, total, last):
    return event(second, "event_msg", type="token_count",
                 info={"total_token_usage": usage(total), "last_token_usage": usage(last)})


def complete(second, turn, root=None):
    return event(second, "event_msg", type="task_complete", turn_id=turn, root_turn_id=root or turn)


def write_rows(path, rows):
    path.write_text("".join(json.dumps(row) + "\n" for row in rows))


def rollout(root, thread, rows, parent=None, prefix="rollout"):
    source = "exec" if parent is None else {"subagent": {"thread_spawn": {"parent_thread_id": parent}}}
    path = root / f"{prefix}-{thread}.jsonl"
    write_rows(path, [event(0, "session_meta", id=thread, source=source), *rows])
    return path


class TelemetryTests(unittest.TestCase):
    def test_resumed_totals_metadata_duplicates_and_specialist_root_turn(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            child_turn = str(uuid.uuid4())
            parent_rows = [*begin(1, OTHER), tokens(2, 10, 10), complete(3, OTHER),
                           *begin(4, FIRST), tokens(5, 30, 20), tokens(6, 30, 20), complete(8, FIRST),
                           *begin(9, SECOND), tokens(10, 9, 9), complete(11, SECOND)]
            rollout(root, PARENT, parent_rows)
            rollout(root, PARENT, parent_rows, prefix="resumed-copy")
            rollout(root, CHILD, [*begin(6, child_turn, FIRST, "gpt-6.2-astra"), tokens(7, 5, 5),
                                  complete(8, child_turn, FIRST)], PARENT)
            bindings = {turn: {"turn": turn, "root_turn": turn, "thread": PARENT, "task": "task", "at": at(start)}
                        for turn, start in ((FIRST, 4), (SECOND, 9))}
            result = collect_codex(root, bindings, {FIRST: [{"stage": "review", "at": at(6)}]})
            per_turn = {row["turn"]: row for row in result}
            self.assertEqual(set(per_turn), {FIRST, SECOND, child_turn})
            self.assertEqual(sum(row["usage"]["total"] for row in result), 68)
            self.assertEqual(per_turn[FIRST]["stages"]["planning"]["total"], 40)
            self.assertEqual(per_turn[child_turn]["stages"]["review"]["total"], 10)
            self.assertEqual(per_turn[child_turn]["model"], "gpt-6.2-astra")
            self.assertTrue(all(row["coverage"] == "complete" for row in result))
            self.assertIsNone(find_turn(root, PARENT))
            self.assertEqual(find_turn(root, PARENT, FIRST)["turn"], FIRST)

    def test_native_route_transition_preserves_route_totals(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rollout(root, PARENT, [*begin(1, FIRST), tokens(2, 10, 10),
                                  event(3, "turn_context", turn_id=FIRST, model="gpt-6.2-astra", effort="high"),
                                  tokens(4, 30, 20), complete(5, FIRST)])
            native = {"task": "task", "thread": PARENT, "turn": FIRST, "root_turn": FIRST, "at": at(1)}
            result, = collect_codex(root, {FIRST: native}, {})
            self.assertEqual({route["model"]: route["usage"]["total"] for route in result["routes"]},
                             {"gpt-6.2-sol": 20, "gpt-6.2-astra": 40})

    def test_partial_session_delta_retains_only_observed_usage(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rollout(root, PARENT, [*begin(1, FIRST), tokens(2, 90, 10)])
            native = {"task": "task", "thread": PARENT, "turn": FIRST, "root_turn": FIRST, "at": at(1)}
            result, = collect_codex(root, {FIRST: native}, {})
            self.assertEqual(result["coverage"], "partial")
            self.assertEqual(result["usage"]["total"], 20)
            self.assertFalse(result["terminal"])

    def test_cumulative_jump_does_not_charge_unobserved_requests_to_task(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            rollout(root, PARENT, [*begin(1, OTHER), tokens(2, 10, 10), complete(3, OTHER),
                                  *begin(4, FIRST), tokens(5, 100, 11), complete(6, FIRST)])
            native = {"task": "task", "thread": PARENT, "turn": FIRST, "root_turn": FIRST, "at": at(4)}
            result, = collect_codex(root, {FIRST: native}, {})
            self.assertEqual(result["coverage"], "partial")
            self.assertEqual(result["usage"]["total"], 22)


class LifecycleTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = Path(temp.name)
        self.repo = self.temp / "repo"
        subprocess.run(["git", "clone", "--quiet", "--local", "--no-hardlinks", str(ROOT), str(self.repo)],
                       check=True, capture_output=True)
        # The checked-out commit predates this feature's ignore entry.
        with (self.repo / ".gitignore").open("a") as ignore:
            ignore.write("/.offish-metrics/\n")
        self.home = self.temp / "codex"
        self.sessions = self.home / "sessions"
        self.sessions.mkdir(parents=True)
        self.logs = self.repo / ".codex/work/logs"
        self.logs.mkdir(parents=True)
        self.env = {**os.environ, "CODEX_HOME": str(self.home), "CODEX_THREAD_ID": PARENT}
        self.ledger = self.repo / ".offish-metrics/events.jsonl"

    def command(self, *args):
        return [sys.executable, "-B", str(SCRIPT), "--repo", str(self.repo), *args]

    def call(self, *args):
        completed = subprocess.run(self.command(*args), env=self.env, check=True, capture_output=True, text=True)
        return completed.stdout.strip()

    def attempt(self, task, name, state, data=None):
        run = self.logs / f"cursor.{name}"
        run.mkdir()
        marker = {"task": task, "package": "slice", "attempt": name, "at": at(11 if name == "failure" else 12),
                  "pid": 0, "birth": None, "effort": "medium"}
        (run / "metrics.json").write_text(json.dumps(marker))
        (run / "progress.json").write_text(json.dumps({
            "model": "Grok 4.7 256K Medium", "elapsed_seconds": 20,
            "first_edit_seconds": None if data is None else 12, "reads_before_first_edit": 4,
        }))
        (run / "outcome.json").write_text(json.dumps({"state": state, "exit": 0 if state == "completed" else 76}))
        if data is not None:
            (run / "usage.json").write_text(json.dumps(data))
            write_rows(run / "events.jsonl", [
                {"type": "tool_call", "subtype": "completed", "tool_call": {"shellToolCall": {
                    "args": {"command": "node --test DO_NOT_COPY_A_SECRET"},
                    "result": {"success": {"exitCode": 0, "stdout": "DO_NOT_COPY_RAW_OUTPUT"}},
                }}},
            ])
        return run

    def test_attempts_missing_usage_rollup_filters_and_csv(self):
        rollout(self.sessions, PARENT, [*begin(1, FIRST), tokens(2, 15, 15), complete(3, FIRST)])
        begin_args = ("start", "Add an editor behavior", "--complexity", "moderate", "--turn", FIRST)
        task = self.call(*begin_args)
        self.assertEqual(self.call(*begin_args), task)
        self.call("package", task, "slice")
        failed = self.attempt(task, "failure", "repeated-exploration")
        self.call("review", task, str(failed), "--decision", "retry", "--reason", "exact-anchors")
        success = self.attempt(task, "success", "completed", {"inputTokens": 14, "outputTokens": 6, "reasoningTokens": 2})
        self.call("review", task, str(success), "--decision", "accepted")
        file = self.repo / "apps/desktop/layout.mjs"
        file.write_text(file.read_text() + "further text\n")
        summary = self.call("finish", task, "--status", "accepted")
        self.assertIn("Codex tokens 30", summary)
        self.assertIn("Cursor tokens 20 observed (incomplete)", summary)
        query = ("report", "--model", "Grok 4.7", "--effort", "medium", "--complexity", "moderate",
                 "--from", "2026-11-29", "--to", "2026-11-29")
        report = json.loads(self.call(*query))
        self.assertEqual(report["accepted_tasks"], 1)
        self.assertEqual(report["attempts"], 2)
        self.assertEqual(report["stall_rate"], 0.5)
        self.assertEqual(report["cursor_first_attempt_acceptance_rate"], 0)
        self.assertEqual(report["usage"]["codex"]["tokens_per_accepted_task"], 30)
        self.assertIsNone(report["usage"]["cursor"]["tokens_per_accepted_task"])
        self.assertEqual(report["retry_reasons"], {"exact-anchors": 1})
        self.assertEqual(report["time_to_first_edit_seconds"], {"median": 12, "p90": 12, "samples": 1})
        self.assertEqual(report["cursor_by_route"][0]["acceptance_rate"], 0.5)
        tasks = list(csv.DictReader(io.StringIO(self.call("csv"))))
        empty_csv = csv.DictReader(io.StringIO(self.call("csv", "--complexity", "trivial")))
        self.assertEqual(empty_csv.fieldnames, list(tasks[0]))
        self.assertEqual((tasks[0]["files"], tasks[0]["added"], tasks[0]["removed"]), ("1", "1", "0"))
        attempts = list(csv.DictReader(io.StringIO(self.call("csv", "--view", "attempts"))))
        self.assertEqual(attempts[1]["validation"], "node --test:0")
        self.assertNotIn("DO_NOT_COPY", self.ledger.read_text())
        initial = self.ledger.read_bytes()
        self.call(*query)
        self.assertEqual(self.ledger.read_bytes(), initial)

    def test_crash_before_finish_and_append_fragment_recovery(self):
        task = self.call("start", "Interrupted task", "--complexity", "simple", "--no-session")
        self.call("package", task, "slice")
        run = self.logs / "cursor.crash"
        run.mkdir()
        marker = {"task": task, "package": "slice", "attempt": "crash", "at": at(25),
                  "pid": os.getpid(), "birth": process_start(os.getpid()), "effort": "medium"}
        (run / "metrics.json").write_text(json.dumps(marker))
        self.assertEqual(json.loads(self.call("report"))["attempts"], 0)
        marker["pid"] = 0
        (run / "metrics.json").write_text(json.dumps(marker))
        with self.ledger.open("ab") as stream:
            stream.write(b'{"truncated":')
        self.call("start", "New task", "--complexity", "simple", "--no-session")
        report = json.loads(self.call("report"))
        self.assertEqual(report["status_counts"], {"abandoned": 1, "open": 1})
        self.assertEqual(report["failure_reasons"], {"interrupted": 1})
        self.assertNotIn("truncated", self.ledger.read_text())

    def test_concurrent_registration_and_next_task_reconcile_final_counter(self):
        path = rollout(self.sessions, PARENT, [*begin(1, FIRST), tokens(2, 15, 15)])
        task = self.call("start", "First task", "--complexity", "simple")
        workers = [subprocess.Popen(self.command("package", task, "slice"), env=self.env,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE) for _ in range(3)]
        for worker in workers:
            _, error = worker.communicate(timeout=5)
            self.assertEqual(worker.returncode, 0, error)
        self.assertIn("30 observed (incomplete)", self.call("finish", task, "--status", "accepted"))
        self.assertIn("Cursor tokens unavailable", self.call("summary", task))
        with path.open("a") as stream:
            for row in [tokens(3, 25, 10), complete(4, FIRST), *begin(5, SECOND)]:
                stream.write(json.dumps(row) + "\n")
        self.call("start", "Next task", "--complexity", "simple")
        entries = [json.loads(line) for line in self.ledger.read_text().splitlines()]
        self.assertEqual(sum(row["kind"] == "package" for row in entries), 1)
        final = [row for row in entries if row["kind"] == "codex_turn" and row["task"] == task][-1]
        self.assertEqual(final["coverage"], "complete")
        self.assertEqual(final["usage"]["total"], 50)

    def test_historical_import_deduplication_and_cohort_isolation(self):
        rollout(self.sessions, PARENT, [*begin(1, FIRST), tokens(2, 16, 16), complete(3, FIRST)])
        manifest = self.temp / "direct.json"
        manifest.write_text(json.dumps({
            "description": "Reviewed historical feature", "provenance": "Verified local acceptance record",
            "complexity": "simple", "status": "accepted", "completed_at": at(3),
            "turns": [{"thread": PARENT, "turn": FIRST}], "changes": {"files": 2, "added": 12, "removed": 4},
        }))
        ident = self.call("import-direct", str(manifest))
        self.assertEqual(self.call("import-direct", str(manifest)), ident)
        self.assertEqual(json.loads(self.call("report"))["tasks"], 0)
        history = json.loads(self.call("report", "--category", "historical", "--strategy", "direct"))
        self.assertEqual(history["tasks"], 1)
        self.assertEqual(history["usage"]["codex"]["tokens_per_accepted_task"], 32)
        self.assertEqual(history["codex_direct_intervention_rate"], 1)

    def test_review_threshold_count_and_idempotence(self):
        with metrics.ledger(self.repo) as (rows, append):
            for i in range(22):
                task = str(i)
                append("task_started", task, {
                    "task": task, "category": "development" if i < 20 else "diagnostic",
                    "strategy": "delegated", "complexity": "simple", "started_at": at(1),
                    "started_source": "collector-clock",
                })
                append("task_finished", task, {"task": task, "at": at(5), "status": "failed"})
            with contextlib.redirect_stdout(io.StringIO()):
                metrics.milestone(rows, append)
                metrics.milestone(rows, append)
            review, = [row for row in rows if row["kind"] == "review_due"]
            self.assertEqual(review["closed_development_tasks"], 20)
            self.assertEqual(review["aggregate"]["tasks"], 20)


if __name__ == "__main__":
    unittest.main()
