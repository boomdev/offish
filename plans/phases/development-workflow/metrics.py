#!/usr/bin/env python3
"""Record and report Offish workflow metrics without invoking a model."""

import argparse
from collections import defaultdict
from contextlib import contextmanager
from datetime import date
import fcntl
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import uuid

from metrics_report import aggregate, export_csv, matches, tasks_from
from metrics_telemetry import (STAGES, baseline, change_size, collect_codex, cursor_attempt,
                               find_turn, git, now, read_json, seconds, session_root, sha)


SCHEMA = 1
CATEGORIES = ("development", "workflow", "diagnostic", "smoke", "historical")
COMPLEXITIES = ("trivial", "simple", "moderate", "complex")
STRATEGIES = ("delegated", "direct")
STATUSES = ("accepted", "partially-completed", "failed", "abandoned")
REASONS = ("clarified-specification", "exact-anchors", "reduced-context", "narrowed-scope",
           "review-finding", "validation-failure", "effort-change", "partial-resume", "infrastructure",
           "out-of-scope", "insufficient-evidence", "other")
DIRECT_REASONS = ("historical-direct", "planned-direct", "three-attempt-fallback", "approved-direct", "other")
ROUTING_REVIEW_AT = 20


class MetricsError(Exception):
    pass


def simple_name(value):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,79}", value):
        raise argparse.ArgumentTypeError("use a short identifier containing letters, digits, dots, dashes or underscores")
    return value


def task_text(value):
    value = value.strip()
    if not 1 <= len(value) <= 160 or any(ord(char) < 32 for char in value):
        raise argparse.ArgumentTypeError("use a short, single-line, non-sensitive label")
    return value


def iso_date(value):
    return date.fromisoformat(value).isoformat()


def repo_root(path):
    return Path(os.fsdecode(git(path, "rev-parse", "--show-toplevel")).strip()).resolve()


@contextmanager
def ledger(repo):
    path = repo / ".offish-metrics"
    if path.is_symlink():
        raise MetricsError("The metrics directory must be a local directory.")
    path.mkdir(mode=0o700, exist_ok=True)
    with (path / "events.jsonl").open("a+b") as stream:
        fcntl.flock(stream, fcntl.LOCK_EX)
        stream.seek(0)
        rows = []
        for line in stream:
            if not line.endswith(b"\n"):
                # A killed writer can leave one fragment. Preserve all valid records.
                stream.truncate(stream.tell() - len(line))
                os.fsync(stream.fileno())
                break
            row = json.loads(line)
            if row.get("schema") != SCHEMA:
                raise MetricsError("Unsupported metrics schema.")
            rows.append(row)
        ids = {row["id"] for row in rows}

        def append(kind, identity, data):
            ident = f"{kind}:{identity}"
            if ident in ids:
                return
            row = {"schema": SCHEMA, "kind": kind, "id": ident, **data}
            stream.seek(0, os.SEEK_END)
            stream.write((json.dumps(row, sort_keys=True, ensure_ascii=True) + "\n").encode())
            stream.flush()
            os.fsync(stream.fileno())
            rows.append(row)
            ids.add(ident)

        yield rows, append


def selected_turn(root, session, turn):
    session = session or os.environ.get("CODEX_THREAD_ID") or os.environ.get("CODEX_SESSION_ID")
    if session:
        try:
            uuid.UUID(session)
        except ValueError:
            return None
    return find_turn(root, session, turn)


def get_task(rows, task):
    for row in rows:
        if row["kind"] == "task_started" and row["task"] == task:
            return row
    raise MetricsError("Unknown task identifier.")


def bind(rows, append, task, native, initial_stage):
    if native is None:
        return
    existing = next((row for row in rows if row["kind"] == "turn_bound" and row["turn"] == native["turn"]), None)
    if existing and existing["task"] != task:
        raise MetricsError("This native Codex turn is already owned by a different task.")
    append("turn_bound", native["turn"], {"task": task, **native, "stage": initial_stage})


def unfinished(rows, task):
    get_task(rows, task)
    return not any(row["kind"] == "task_finished" and row["task"] == task for row in rows)


def finish(rows, append, task, status, direct_reason, finished_at=None, changes=None):
    if not unfinished(rows, task):
        return
    record = get_task(rows, task)
    if changes is None:
        changes = change_size(Path(record["checkout"]), record.get("baseline"))
    if record["strategy"] == "direct" and direct_reason is None:
        direct_reason = "planned-direct"
    append("task_finished", task, {"task": task, "at": finished_at or now(), "status": status,
                                  "changes": changes, "direct_intervention": bool(direct_reason),
                                  "direct_reason": direct_reason})


def start(rows, append, args, root, repo):
    checkout = str(repo_root(args.checkout or repo))
    native = None if args.no_session else selected_turn(root, args.session, args.turn)
    if args.turn and native is None:
        raise MetricsError("The requested native turn could not be located.")
    for row in rows:
        if row["kind"] == "turn_bound" and native and row["turn"] == native["turn"]:
            other = get_task(rows, row["task"])
            if (other["description"], other["checkout"], other["category"], other["strategy"], other["complexity"]) != (
                args.description, checkout, args.category, args.strategy, args.complexity
            ):
                raise MetricsError("This native turn already belongs to a task. Resume it or wait for a new turn.")
            return row["task"]
    ident = str(uuid.uuid4())
    for row in tuple(rows):
        if not (row["kind"] == "task_started" and row["checkout"] == checkout and row["category"] == args.category):
            continue
        if not unfinished(rows, row["task"]):
            continue
        if (row["description"], row["strategy"], row["complexity"]) == (args.description, args.strategy, args.complexity):
            bind(rows, append, row["task"], native, "planning")
            return row["task"]
        # A new task in the same checkout supersedes an unclosed task in this cohort.
        append("task_finished", row["task"], {"task": row["task"], "at": now(), "status": "abandoned",
               "direct_intervention": True if row["strategy"] == "direct" else None, "direct_reason": None,
               "end_reason": "superseded-by-new-task", "changes": change_size(Path(checkout), None)})
    append("task_started", ident, {"task": ident, "checkout": checkout, "description": args.description,
           "category": args.category, "complexity": args.complexity, "strategy": args.strategy,
           "started_at": native["at"] if native else now(),
           "started_source": "native-turn" if native else "collector-clock",
           "baseline": None if args.no_baseline else baseline(Path(checkout)), "provenance": None})
    bind(rows, append, ident, native, "planning")
    return ident


def refresh(rows, append, root, task=None):
    selected = {row["task"]: row for row in rows if row["kind"] == "task_started" and (task is None or row["task"] == task)}
    bindings = {row["turn"]: row for row in rows if row["kind"] == "turn_bound" and row["task"] in selected}
    stages = defaultdict(list)
    routes = defaultdict(set)
    for owner, row in selected.items():
        routes[Path(row["checkout"])].add(owner)
    for row in rows:
        if row.get("task") not in selected:
            continue
        if row["kind"] == "stage":
            stages[row["turn"]].append(row)
        if row["kind"] == "package":
            routes[Path(row["checkout"])].add(row["task"])
    for group in stages.values():
        group.sort(key=lambda row: seconds(row["at"]))

    cache = {(row["thread"], row["turn"]): row for row in rows if row["kind"] == "codex_turn"}
    for data in collect_codex(root, bindings, stages):
        previous = cache.get((data["thread"], data["turn"]))
        if previous and (seconds(previous["last_at"]) > seconds(data["last_at"])
                         or previous["coverage"] == "complete" and data["coverage"] != "complete"):
            continue
        digest = sha(json.dumps(data, sort_keys=True).encode())
        append("codex_turn", digest, data)

    captured = {row["attempt"] for row in rows if row["kind"] == "attempt"}
    registered = {(row["task"], row["package"], row["checkout"]) for row in rows if row["kind"] == "package"}
    for checkout, owners in routes.items():
        for path in (checkout / ".codex/work/logs").glob("cursor.*/metrics.json"):
            marker = read_json(path)
            ident = marker.get("attempt")
            owner, package = marker.get("task"), marker.get("package")
            if (not ident or ident in captured or owner not in owners or
                    (owner, package, str(checkout)) not in registered):
                continue
            data = cursor_attempt(path.parent, marker)
            if data:
                append("attempt", ident, data)
                captured.add(ident)


def compact(task):
    def tokens(engine):
        value = task[f"{engine}_usage"]["total"]
        calculated = engine == "cursor" and any(
            attempt.get("total_source") == "calculated-input-plus-output" for attempt in task["attempts"]
        )
        note = " (includes calculated input + output)" if calculated else ""
        if value["total"] is not None:
            return f'{value["total"]:,}{note}'
        return f'{value["known"]:,} observed (incomplete){note}' if value["known"] is not None else "unavailable"

    elapsed = f'{task["elapsed_seconds"]:.1f}s' if task["elapsed_seconds"] is not None else "open"
    direct = task["direct_reason"] or ("yes" if task["direct_intervention"] else
                                     "none" if task["direct_intervention"] is False else "unrecorded")
    print(f'Codex tokens {tokens("codex")} · Cursor tokens {tokens("cursor")} · '
          f'{task["implementation_attempts"]} implementation attempts · {elapsed} · Direct Codex {direct}')


def milestone(rows, append, *, output=None):
    population = [task for task in tasks_from(rows) if task["category"] == "development"]
    finished = sum(task["status"] is not None for task in population)
    if finished < ROUTING_REVIEW_AT or any(row["kind"] == "review_due" for row in rows):
        return
    evidence = aggregate(population)
    notes = []
    if evidence["stalls"]:
        top = max(evidence["stalls"], key=evidence["stalls"].get)
        notes.append(f"Most frequent reported stall: {top}. Review its traces and corrective attempts.")
    if evidence["retry_reasons"]:
        top = next(iter(evidence["retry_reasons"]))
        notes.append(f"Most frequent recorded retry reason: {top}.")
    if evidence["complete_usage_percentage"] != 100:
        notes.append("Some usage is incomplete. Compare telemetry coverage before comparing token cost.")
    if not any(row["strategy"] == "direct" and row["accepted"] for row in evidence["cohorts"]):
        notes.append("The development cohort has no accepted direct baseline. Compare separately documented historical cohorts if available.")
    notes.append("Compare scope and complexity before drawing conclusions about savings or changing routing.")
    append("review_due", str(ROUTING_REVIEW_AT), {"at": now(), "closed_development_tasks": finished,
            "aggregate": evidence, "observations": notes})
    print("Workflow review threshold reached. Read the local aggregate with 'metrics.py report --review'.",
          file=output or sys.stdout)


def import_direct(rows, append, args, root, repo):
    data = read_json(args.manifest)
    description = task_text(data["description"])
    provenance = task_text(data["provenance"])
    complexity = data["complexity"]
    status = data["status"]
    if complexity not in COMPLEXITIES or status not in STATUSES or not data.get("turns"):
        raise MetricsError("Historical imports require a complexity, final status and verified native turn references.")
    turns = [selected_turn(root, row["thread"], row["turn"]) for row in data["turns"]]
    if any(turn is None for turn in turns):
        raise MetricsError("One or more historical native turns are unavailable.")
    turn_ids = sorted({turn["turn"] for turn in turns})
    ident = str(uuid.uuid5(uuid.NAMESPACE_URL, "offish-direct:" + ",".join(turn_ids)))
    for row in rows:
        if row["kind"] == "turn_bound" and row["turn"] in turn_ids and row["task"] != ident:
            raise MetricsError("A historical turn already belongs to another task.")
    started = min(turns, key=lambda row: seconds(row["at"]))["at"]
    completed = data["completed_at"]
    if not completed.endswith("Z") or seconds(completed) < seconds(started):
        raise MetricsError("Historical completion must be a UTC timestamp after task start.")
    supplied = data.get("changes") or {}
    changes = {key: supplied.get(key) for key in ("files", "added", "removed", "overlap_files")}
    if any(value is not None and (type(value) is not int or value < 0) for value in changes.values()):
        raise MetricsError("Historical scope counts must be nonnegative integers or null.")
    append("task_started", ident, {"task": ident, "checkout": str(repo), "description": description,
           "category": "historical", "complexity": complexity, "strategy": "direct", "started_at": started,
           "started_source": "native-turn", "baseline": None, "provenance": provenance})
    for turn in turns:
        bind(rows, append, ident, turn, "unattributed")
    finish(rows, append, ident, status, "historical-direct", completed, changes)
    refresh(rows, append, root, ident)
    return ident


def add_selection(parser):
    parser.add_argument("--category", choices=(*CATEGORIES, "all"), default="development")
    parser.add_argument("--strategy", choices=STRATEGIES)
    parser.add_argument("--from", dest="start", type=iso_date)
    parser.add_argument("--to", dest="end", type=iso_date)
    parser.add_argument("--complexity", choices=COMPLEXITIES)
    parser.add_argument("--model")
    parser.add_argument("--effort", type=lambda value: value.lower().replace(" ", "-"))


def add_native(parser):
    parser.add_argument("--session")
    parser.add_argument("--turn")


def arguments():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[3])
    sub = parser.add_subparsers(dest="action", required=True)
    begin = sub.add_parser("start")
    begin.add_argument("description", type=task_text)
    begin.add_argument("--complexity", choices=COMPLEXITIES, required=True)
    begin.add_argument("--category", choices=CATEGORIES[:-1], default="development")
    begin.add_argument("--strategy", choices=STRATEGIES, default="delegated")
    begin.add_argument("--checkout", type=Path)
    begin.add_argument("--no-session", action="store_true")
    begin.add_argument("--no-baseline", action="store_true")
    add_native(begin)
    stage = sub.add_parser("stage", help="bind the current Codex turn and mark a workflow stage")
    stage.add_argument("task", type=simple_name)
    stage.add_argument("stage", choices=STAGES)
    add_native(stage)
    package = sub.add_parser("package")
    package.add_argument("task", type=simple_name)
    package.add_argument("package", type=simple_name)
    package.add_argument("--checkout", type=Path)
    review = sub.add_parser("review", help="record independent acceptance or a retry for a Cursor run")
    review.add_argument("task", type=simple_name)
    review.add_argument("run", type=Path, help="Cursor evidence directory")
    review.add_argument("--decision", choices=("accepted", "retry", "rejected"), required=True)
    review.add_argument("--reason", choices=REASONS)
    end = sub.add_parser("finish")
    end.add_argument("task", type=simple_name)
    end.add_argument("--status", choices=STATUSES, required=True)
    end.add_argument("--direct-reason", choices=DIRECT_REASONS)
    one = sub.add_parser("summary")
    one.add_argument("task", type=simple_name)
    report = sub.add_parser("report")
    add_selection(report)
    report.add_argument("--review", action="store_true")
    export = sub.add_parser("csv")
    add_selection(export)
    export.add_argument("--view", choices=("tasks", "attempts", "codex"), default="tasks")
    historic = sub.add_parser("import-direct")
    historic.add_argument("manifest", type=Path)
    return parser.parse_args()


def run(args, repo, root, rows, append):
    action = args.action
    if action == "start":
        # The previous task may have gained its final native counters after finish returned.
        previous = next((row for row in reversed(rows) if row["kind"] == "task_finished"), None)
        ident = start(rows, append, args, root, repo)
        if previous is not None and previous["task"] != ident:
            refresh(rows, append, root, previous["task"])
        milestone(rows, append, output=sys.stderr)
        print(ident)
    elif action == "stage":
        if not unfinished(rows, args.task):
            raise MetricsError("The task is already closed.")
        native = selected_turn(root, args.session, args.turn)
        if not native:
            append("telemetry_gap", f"{args.task}:{args.stage}", {"task": args.task, "stage": args.stage, "at": now()})
            print("Native Codex turn unavailable. Stage usage will be null.", file=sys.stderr)
            return
        bind(rows, append, args.task, native, args.stage)
        recent = next((row for row in reversed(rows) if row["kind"] == "stage" and row["turn"] == native["turn"]), None)
        if recent is None or recent["stage"] != args.stage:
            append("stage", str(uuid.uuid4()), {"task": args.task, "turn": native["turn"], "at": now(), "stage": args.stage})
    elif action == "package":
        task = get_task(rows, args.task)
        if not unfinished(rows, args.task):
            raise MetricsError("The task is already closed.")
        checkout = str(repo_root(args.checkout or Path(task["checkout"])))
        previous = next((row for row in rows if row["kind"] == "package" and row["task"] == args.task
                         and row["package"] == args.package), None)
        if previous and checkout != previous["checkout"]:
            raise MetricsError("Package already has a different checkout. Register a distinct key.")
        append("package", f"{args.task}:{args.package}", {"task": args.task, "package": args.package, "checkout": checkout, "at": now()})
    elif action == "review":
        get_task(rows, args.task)
        marker = read_json(args.run / "metrics.json")
        if marker.get("task") != args.task:
            raise MetricsError("This run is not linked to the selected task.")
        data = next((row for row in rows if row["kind"] == "attempt" and row["attempt"] == marker["attempt"]), None)
        if data is None:
            known = any(row["kind"] == "package" and row["task"] == args.task and row["package"] == marker["package"]
                        and (Path(row["checkout"]) / ".codex/work/logs") == args.run.resolve().parent for row in rows)
            if known and (data := cursor_attempt(args.run, marker)) is not None:
                append("attempt", marker["attempt"], data)
        if data is None:
            raise MetricsError("This attempt is still running or its package has not been registered.")
        if args.decision == "accepted" and data["state"] != "completed":
            raise MetricsError("Accept only a completed Cursor run.")
        if args.decision == "retry" and not args.reason:
            raise MetricsError("A retry requires a reason.")
        past = next((row for row in rows if row["kind"] == "attempt_review" and row["attempt"] == marker["attempt"]), None)
        if past and (past["decision"], past["reason"]) != (args.decision, args.reason):
            raise MetricsError("This attempt already has an independent review decision.")
        append("attempt_review", marker["attempt"],
               {"task": args.task, "attempt": marker["attempt"], "decision": args.decision, "reason": args.reason, "at": now()})
    elif action in {"finish", "summary"}:
        get_task(rows, args.task)
        if action == "finish":
            finish(rows, append, args.task, args.status, args.direct_reason)
        refresh(rows, append, root, args.task)
        compact(next(row for row in tasks_from(rows) if row["task"] == args.task))
        if action == "finish":
            milestone(rows, append)
    elif action == "import-direct":
        print(import_direct(rows, append, args, root, repo))
    else:
        refresh(rows, append, root)
        if action == "report" and args.review:
            review = next((row for row in rows if row["kind"] == "review_due"), None)
            print(json.dumps(review, indent=2, sort_keys=True))
        else:
            selected = [task for task in tasks_from(rows) if matches(task, args)]
            if action == "csv":
                export_csv(selected, args.view, sys.stdout)
            else:
                print(json.dumps(aggregate(selected), indent=2, sort_keys=True))


def main():
    args = arguments()
    os.umask(0o077)
    try:
        repo = repo_root(args.repo)
        with ledger(repo) as (rows, append):
            run(args, repo, session_root(), rows, append)
    except (OSError, ValueError, MetricsError, KeyError, TypeError, subprocess.CalledProcessError,
            argparse.ArgumentTypeError) as error:
        print(f"Metrics collection could not complete ({type(error).__name__}). "
              + (str(error) if isinstance(error, MetricsError) else "Inspect the local input or ledger."), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
