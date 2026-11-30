#!/usr/bin/env python3
"""Run and supervise Offish's sandboxed Cursor executor."""

import argparse
from collections import Counter
from datetime import datetime, timezone
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time
import uuid


ROUTES = {
    "medium": ("grok-4.7-medium", "Medium"),
    "high": ("grok-4.7-high", "High"),
    "extra-high": ("grok-4.7-xhigh", "Extra High"),
}
DEFAULT_EFFORT = "medium"
READ_TOOLS = {"readToolCall", "grepToolCall", "globToolCall", "read", "grep", "glob"}
WRITE_TOOLS = {"editToolCall", "writeToolCall", "applyPatchToolCall", "edit", "write", "apply_patch"}
SHELL_TOOLS = {"shellToolCall", "shell"}
EXCLUDES = (":(exclude).codex", ":(exclude).cursor", ":(exclude)AGENTS.md", ":(exclude).gitignore")
STARTUP_SECONDS = 60
STALL_EXIT = 76
VALIDATION_COMMAND = re.compile(r"(?:^|[;&|]\s*)\s*(?:cargo|npm|pnpm|yarn|pytest|make|ctest)\b|\b(?:node\s+--(?:test|check)|unittest|git\s+diff\s+--check)\b")
SOURCE_COMMENTS = {".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".rs", ".css"}


def git(*args):
    return subprocess.check_output(["git", *args])


def workflow_hash():
    files = [Path("AGENTS.md"), Path(".gitignore")]
    for directory in (".codex", ".cursor"):
        for root, folders, names in os.walk(directory):
            if root == ".codex" and "work" in folders:
                folders.remove("work")
            files.extend(Path(root, name) for name in names)
    return "".join(
        f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path}\n"
        for path in sorted(files) if path.is_file()
    )


def substantive(line, comment_filter):
    line = line.strip()
    return bool(line) and not (comment_filter and line.startswith((b"//", b"/*", b"*/")))


def workspace_signature():
    """Approximate implementation progress from net working-tree content."""
    diff = git("diff", "--no-ext-diff", "--no-textconv", "--no-color", "--no-renames",
               "--ignore-space-at-eol", "--ignore-blank-lines", "--unified=0", "HEAD", "--", ".", *EXCLUDES)
    digest = hashlib.sha256()
    for section in re.split(rb"(?m)^diff --git ", diff)[1:]:
        header, _, _ = section.partition(b"\n")
        suffix = Path(os.fsdecode(header.rsplit(b" b/", 1)[-1].rstrip(b'"'))).suffix
        changes = []
        in_hunk = False
        for line in section.splitlines()[1:]:
            if line.startswith(b"@@ "):
                in_hunk = True
            elif in_hunk and line[:1] in (b"+", b"-") and substantive(line[1:], suffix in SOURCE_COMMENTS):
                changes.append(line[:1] + line[1:].rstrip())
            elif line in (b"GIT binary patch",) or line.startswith(b"Binary files "):
                changes.append(section)
                break
        if changes:
            digest.update(b"\0".join((header, *changes)) + b"\0")

    for name in git("ls-files", "-z", "--others", "--exclude-standard", "--", ".", *EXCLUDES).split(b"\0"):
        if not name:
            continue
        path = Path(os.fsdecode(name))
        try:
            if path.is_symlink():
                content = os.fsencode(os.readlink(path))
            elif path.is_file():
                content = path.read_bytes()
            else:
                continue
        except FileNotFoundError:
            continue
        lines = [line.rstrip() for line in content.splitlines()
                 if substantive(line, path.suffix in SOURCE_COMMENTS)]
        if lines:
            digest.update(b"\0".join((name, *lines)) + b"\0")
    return digest.hexdigest()


def tool_details(event):
    call = event.get("tool_call") or {}
    name, details = next(
        ((key, value) for key, value in call.items() if key.endswith("ToolCall")),
        (None, {}),
    )
    if name is None:
        function = call.get("function") or {}
        args = function.get("arguments")
        name, details = function.get("name", "unknown"), {"args": args if isinstance(args, dict) else {}}
    return event.get("call_id") or call.get("toolCallId"), name, details


def exploration_key(name, args):
    # Ignore presentation flags. Keep range, path, pattern and essential search qualifiers.
    aliases = {"query": "pattern", "targetDirectory": "path"}
    keys = {
        aliases.get(key, key): value
        for key, value in args.items()
        if key in {"path", "targetDirectory", "pattern", "query", "offset", "limit",
                   "glob", "globPattern", "type", "multiline", "caseSensitive", "caseInsensitive", "fixedStrings"}
        and value is not None
    }
    for key in ("caseSensitive", "caseInsensitive", "multiline", "fixedStrings"):
        if keys.get(key) is False:
            del keys[key]
    if name in {"grep", "grepToolCall"} and keys.get("offset") == 0:
        del keys["offset"]
    if name in {"read", "readToolCall"} and keys.get("offset") == 1:
        del keys["offset"]
    return name, json.dumps(keys, sort_keys=True)


class Progress:
    def __init__(self, args, signature, started):
        self.args = args
        self.seen = {signature}
        self.signature = signature
        self.started = self.last_event = self.last_progress = started
        self.initialized = None
        self.model = None
        self.first_edit = None
        self.reads_before_edit = 0
        self.reads_since_progress = 0
        self.duplicates_before_edit = 0
        self.exploration = Counter()
        self.pending = {}
        self.last_kind = "startup"
        self.result = None

    def acknowledge_change(self, signature, now):
        if signature == self.signature:
            return
        self.signature = signature
        if signature in self.seen:
            return
        self.seen.add(signature)
        if self.first_edit is None:
            self.first_edit = round(now - self.started, 2)
        self.last_progress = now
        self.reads_since_progress = 0
        self.exploration.clear()

    def observe(self, event, now):
        kind, subtype = event.get("type"), event.get("subtype")
        self.last_event = now
        self.last_kind = kind
        if kind == "system" and subtype == "init":
            self.initialized = now
            self.model = event.get("model")
            self.last_progress = now
        if kind == "result":
            self.result = event
        if kind != "tool_call":
            return False

        call_id, name, details = tool_details(event)
        args = details.get("args") or {}
        if subtype == "started":
            if call_id:
                self.pending[call_id] = (name, args, now)
            return False
        if subtype != "completed":
            return False
        _, initial_args, _ = self.pending.pop(call_id, (name, {}, now))
        args = args or initial_args
        if name in READ_TOOLS:
            key = exploration_key(name, args)
            self.exploration[key] += 1
            self.reads_since_progress += 1
            if self.first_edit is None:
                self.reads_before_edit += 1
                self.duplicates_before_edit += self.exploration[key] > 1
        if name in SHELL_TOOLS and VALIDATION_COMMAND.search(str(args.get("command", ""))):
            # Give a completed build or check time to be interpreted. A build can fail.
            self.last_progress = now
        return name in WRITE_TOOLS or name in SHELL_TOOLS

    def classify(self, now):
        if self.result is not None:
            return "terminal-result", None
        if self.pending:
            if any(name in WRITE_TOOLS for name, _, _ in self.pending.values()):
                return "editing", None
            if any(name in SHELL_TOOLS for name, _, _ in self.pending.values()):
                validation = any(
                    name in SHELL_TOOLS and VALIDATION_COMMAND.search(str(args.get("command", "")))
                    for name, args, _ in self.pending.values()
                )
                return "validation-running" if validation else "shell-running", None
            return "tool-running", None
        if self.initialized is None:
            timed_out = now - self.started >= STARTUP_SECONDS
            return "starting", "Cursor did not emit initialization metadata" if timed_out else None
        repeats = max(self.exploration.values(), default=0)
        if self.args.repeat_limit and repeats >= self.args.repeat_limit:
            return "repeated-exploration", f"{repeats} substantially identical completed read/search calls"
        if self.args.read_limit and self.reads_since_progress >= self.args.read_limit:
            return "excessive-exploration", f"{self.reads_since_progress} completed read/search calls since progress"
        first_limit = self.args.first_edit_seconds
        idle_limit = self.args.idle_seconds
        first_overdue = (self.first_edit is None and first_limit
                         and now - max(self.initialized, self.last_progress) >= first_limit)
        idle_overdue = self.first_edit is not None and idle_limit and now - self.last_progress >= idle_limit
        if first_overdue or idle_overdue:
            quiet = now - self.last_event >= min(30, first_limit or idle_limit, idle_limit or first_limit)
            label = "quiet-stream" if quiet else "reasoning-without-progress"
            reason = "first meaningful edit overdue" if first_overdue else "no meaningful progress within limit"
            return label, reason
        if self.first_edit is not None:
            return "implementing", None
        if self.last_kind in {"thinking", "assistant"}:
            return "model-active", None
        return "exploring", None

    def summary(self, now, state, reason=None):
        return {
            "state": state, "reason": reason, "model": self.model,
            "elapsed_seconds": round(now - self.started, 2),
            "first_edit_seconds": self.first_edit,
            "reads_before_first_edit": self.reads_before_edit,
            "duplicates_before_first_edit": self.duplicates_before_edit,
            "reads_since_progress": self.reads_since_progress,
            "pending_tools": [{"name": name, "seconds": round(now - started, 2)}
                              for name, _, started in self.pending.values()],
            "last_event_seconds_ago": round(now - self.last_event, 2),
        }


class Events:
    def __init__(self, path):
        self.path = path
        self.offset = 0

    def read(self, final=False):
        with self.path.open("rb") as stream:
            stream.seek(self.offset)
            for line in stream:
                if not final and not line.endswith(b"\n"):
                    break
                self.offset += len(line)
                try:
                    item = json.loads(line)
                except ValueError:
                    continue
                if isinstance(item, dict):
                    yield item


def write_progress(run, data):
    temporary = run / ".progress.tmp"
    temporary.write_text(json.dumps(data, indent=2) + "\n")
    temporary.replace(run / "progress.json")


def stop(process, signum=signal.SIGTERM):
    try:
        os.killpg(process.pid, signum)
    except ProcessLookupError:
        return process.wait()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass
    # A child can remain after the group leader exits.
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    return process.wait()


def process_exit(code):
    return 128 - code if code < 0 else code


def model_matches(label, expected):
    return bool(label and re.fullmatch(r"Grok 4\.7(?: [0-9]+K)? +" + re.escape(expected), label))


def infrastructure_reason(file):
    if not file.is_file():
        return None
    with file.open("rb") as stream:
        stream.seek(max(0, file.stat().st_size - 64_000))
        error = stream.read().decode(errors="replace").lower()
    for words, category in (
        (r"not (?:logged|signed) in|authentication (?:failed|required)|login required|invalid api key", "authentication"),
        (r"permission denied|read-only file system|eacces|eperm|enoent:.*(?:mkdir|\.cursor)", "permission or session storage"),
        (r"could not resolve|enotfound|econnrefused|econnreset|network (?:error|unreachable)", "network"),
    ):
        if re.search(words, error):
            return f"Cursor reported a {category} failure"
    return None


def snapshot(run, suffix):
    for key, flags in {
        "head": ("rev-parse", "HEAD"),
        "status": ("status", "--porcelain=v1", "--untracked-files=all"),
        "unstaged": ("diff", "--stat"),
        "staged": ("diff", "--cached", "--stat"),
    }.items():
        (run / f"{key}.{suffix}").write_bytes(git(*flags))
    (run / f"workflow.{suffix}").write_text(workflow_hash())


def orchestrate(run, spec, args, interruption):
    model, effort = ROUTES[args.effort]
    (run / "route.requested").write_text(f"{model} {effort}\n")
    write_progress(run, {"state": "checking-model-catalog"})

    with (run / "models.out").open("wb") as output, (run / "models.err").open("wb") as error:
        catalog = subprocess.Popen(["agent", "models"], stdin=subprocess.DEVNULL, stdout=output,
                                   stderr=error, start_new_session=True)
        try:
            start = time.monotonic()
            while catalog.poll() is None and interruption[0] is None and time.monotonic() - start < STARTUP_SECONDS:
                time.sleep(0.1)
        finally:
            catalog_code = catalog.returncode if catalog.poll() is not None else stop(catalog, interruption[0] or signal.SIGTERM)
            (run / "models.exit").write_text(f"{process_exit(catalog_code)}\n")
    if interruption[0]:
        return 128 + interruption[0], "interrupted", f"received {signal.Signals(interruption[0]).name} during catalog lookup"
    available = {line.split(maxsplit=1)[0] for line in (run / "models.out").read_text(errors="replace").splitlines() if line.split()}
    if catalog_code or model not in available:
        reason = infrastructure_reason(run / "models.err")
        return 69, "infrastructure", reason or f"could not verify {model} in the account catalog"

    snapshot(run, "before")
    signature = workspace_signature()
    prompt = "Act as Offish's Cursor executor and implement the specification below.\n\n" + spec.read_text()
    command = ["agent", "-p", "--force", "--sandbox", "enabled", "--model", model,
               "--output-format", "stream-json", prompt]
    if interruption[0]:
        return 128 + interruption[0], "interrupted", f"received {signal.Signals(interruption[0]).name} before Cursor launch"
    events_path = run / "events.jsonl"
    transition = None
    started = time.monotonic()
    progress = Progress(args, signature, started)
    events = Events(events_path)
    with events_path.open("wb") as output, (run / "stderr.log").open("wb") as error:
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=output, stderr=error,
                                   start_new_session=True)
        try:
            last_update = float("-inf")
            while True:
                now = time.monotonic()
                polled = process.poll()
                for event in events.read(final=polled is not None):
                    if progress.observe(event, now):
                        progress.acknowledge_change(workspace_signature(), now)
                if progress.initialized is not None and not model_matches(progress.model, effort):
                    transition = 69, "infrastructure", "Cursor initialization reported an unexpected model or effort"
                elif interruption[0]:
                    transition = 128 + interruption[0], "interrupted", f"received {signal.Signals(interruption[0]).name}"
                elif polled is None:
                    if args.timeout and now - started >= args.timeout:
                        transition = 124, "deadline", "explicit execution deadline reached"
                    else:
                        state, reason = progress.classify(now)
                        if reason:
                            transition = (69 if state == "starting" else STALL_EXIT), state, reason
                        if now - last_update >= 1:
                            write_progress(run, progress.summary(now, state))
                            last_update = now
                if transition or polled is not None:
                    break
                time.sleep(0.2)
        finally:
            if transition or process.poll() is None:
                code = stop(process, interruption[0] or signal.SIGTERM)
            else:
                code = process.returncode
            (run / "agent.exit").write_text(f"{process_exit(code)}\n")

    now = time.monotonic()
    for event in events.read(final=True):
        if progress.observe(event, now):
            progress.acknowledge_change(workspace_signature(), now)
    if progress.model:
        (run / "model.txt").write_text(f"{progress.model}\n")
    if progress.result and isinstance(progress.result.get("usage"), dict):
        (run / "usage.json").write_text(json.dumps(progress.result["usage"], indent=2) + "\n")
    snapshot(run, "after")
    if (run / "workflow.before").read_bytes() != (run / "workflow.after").read_bytes():
        transition = 65, "workflow-changed", "workflow controls changed during execution"
    if transition is None:
        infrastructure = infrastructure_reason(run / "stderr.log") if code else None
        if infrastructure:
            transition = 69, "infrastructure", infrastructure
        elif not model_matches(progress.model, effort):
            transition = 69, "infrastructure", "Cursor exited without verified initialization metadata"
        elif code:
            transition = process_exit(code), "agent-error", f"Cursor exited {process_exit(code)}"
        else:
            result = progress.result or {}
            report = result.get("result")
            if result.get("subtype") == "success" and result.get("is_error") is False and isinstance(report, str) and report.strip():
                (run / "report.md").write_text(report.rstrip() + "\n")
                transition = 0, "completed", None
            else:
                transition = 74, "agent-error", "Cursor exited without a successful terminal report"
    write_progress(run, progress.summary(now, transition[1], transition[2]))
    return transition


def nonnegative(value):
    number = int(value)
    if number < 0:
        raise argparse.ArgumentTypeError("expected a nonnegative integer")
    return number


def record_metrics_link(run, args):
    if not args.metrics_task:
        return
    pid = os.getpid()
    try:
        birth = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]
    except (OSError, IndexError):
        birth = None
    link = {
        "task": args.metrics_task, "package": args.metrics_package, "attempt": str(uuid.uuid4()),
        "at": datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z"),
        "pid": pid, "birth": birth, "effort": args.effort,
    }
    try:
        temporary = run / ".metrics.tmp"
        temporary.write_text(json.dumps(link) + "\n")
        temporary.replace(run / "metrics.json")
    except OSError:
        print("Cursor metrics link could not be saved. Continuing with execution.", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, epilog="Set a stall threshold to 0 to disable that check.")
    parser.add_argument("spec", type=Path)
    parser.add_argument("--effort", choices=ROUTES, default=DEFAULT_EFFORT)
    parser.add_argument("--read-limit", type=nonnegative, default=15)
    parser.add_argument("--repeat-limit", type=nonnegative, default=3)
    parser.add_argument("--first-edit-seconds", type=nonnegative, help="default: 90 for Medium, 135 for High or Extra High")
    parser.add_argument("--idle-seconds", type=nonnegative, default=120)
    parser.add_argument("--timeout", type=nonnegative, default=0, help="explicit hard deadline in seconds (0 disables)")
    parser.add_argument("--metrics-task", help="local workflow task ID")
    parser.add_argument("--metrics-package", help="registered local workflow package key")
    args = parser.parse_args()
    if bool(args.metrics_task) != bool(args.metrics_package):
        parser.error("--metrics-task and --metrics-package must be supplied together")
    for value in (args.metrics_task, args.metrics_package):
        if value and not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,79}", value):
            parser.error("invalid metrics identifier")
    if args.first_edit_seconds is None:
        args.first_edit_seconds = 90 if args.effort == "medium" else 135

    os.umask(0o077)
    os.chdir(os.fsdecode(git("rev-parse", "--show-toplevel")).rstrip("\n"))
    work = Path(".codex/work")
    spec = args.spec.resolve()
    valid_spec = (
        work.resolve() == Path.cwd() / work and work.resolve() in spec.parents
        and spec.suffix == ".md" and spec.is_file() and spec.stat().st_size
    )
    if not valid_spec:
        parser.error("expected a nonempty Markdown specification under .codex/work/")
    logs = work / "logs"
    logs.mkdir(parents=True, exist_ok=True)
    interruption = [None]

    def received(signum, _frame):
        if interruption[0] is None:
            interruption[0] = signum

    signal.signal(signal.SIGINT, received)
    signal.signal(signal.SIGTERM, received)
    with (work / "cursor.lock").open("a") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            print("A Cursor execution is already active in this checkout.", flush=True)
            return 75
        run = Path(tempfile.mkdtemp(prefix="cursor.", dir=logs))
        record_metrics_link(run, args)
        print(f"Cursor evidence directory: {run}", flush=True)
        try:
            code, state, reason = orchestrate(run, spec, args, interruption)
        except (OSError, subprocess.CalledProcessError) as error:
            code, state, reason = 69, "infrastructure", f"Runner operation failed ({type(error).__name__}). See available logs."
        if interruption[0] and code == 0:
            code, state, reason = 128 + interruption[0], "interrupted", f"received {signal.Signals(interruption[0]).name}"
        record = {"exit": code, "state": state, "reason": reason}
        (run / "outcome.json").write_text(json.dumps(record, indent=2) + "\n")
        (run / "wrapper.exit").write_text(f"{code}\n")
        if code:
            print(f"Cursor {state} (exit {code}). {reason}. Evidence: {run}", flush=True)
        else:
            print(f"Cursor reported model: {(run / 'model.txt').read_text().strip()}\nReport: {run / 'report.md'}", flush=True)
        return code


if __name__ == "__main__":
    raise SystemExit(main())
