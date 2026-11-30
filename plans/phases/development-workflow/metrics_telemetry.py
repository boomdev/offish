"""Read selected fields from Git and native telemetry. Never return raw log content."""

from collections import defaultdict
from datetime import datetime, timezone
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import subprocess


CODEX_FIELDS = {
    "input": "input_tokens", "cached_input": "cached_input_tokens",
    "output": "output_tokens", "reasoning": "reasoning_output_tokens",
    "total": "total_tokens",
}
CURSOR_FIELDS = {
    "input": "inputTokens", "cached_input": "cacheReadTokens", "output": "outputTokens",
    "reasoning": "reasoningTokens", "total": "totalTokens",
}
VALIDATION = re.compile(
    r"\b(?:git diff --check|node --(?:test|check)|cargo (?:fmt|test|check|clippy|build)"
    r"|npm (?:--prefix [\w./-]+ )?(?:ci|test|run (?:build|lint|test|check))|pytest|unittest|bash -n)\b"
)
TURN_END = {"task_complete", "task_aborted", "turn_aborted"}
STAGES = ("planning", "review", "rework", "direct", "unattributed")


def now():
    return datetime.now(timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def seconds(value):
    return datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp()


def number(value):
    return value if type(value) is int and value >= 0 else None


def duration(value):
    return value if type(value) in (int, float) and math.isfinite(value) and value >= 0 else None


def records(path):
    try:
        with path.open("rb") as stream:
            for line in stream:
                if not line.endswith(b"\n"):
                    break
                try:
                    row = json.loads(line)
                except (ValueError, UnicodeError):
                    continue
                if isinstance(row, dict):
                    yield row
    except FileNotFoundError:
        return


def read_json(path):
    try:
        value = json.loads(path.read_text())
        return value if isinstance(value, dict) else {}
    except (FileNotFoundError, ValueError):
        return {}


def git(repo, *args):
    return subprocess.check_output(["git", "-C", os.fspath(repo), *args])


def sha(value):
    return hashlib.sha256(value).hexdigest()


def fingerprint(path):
    try:
        mode = path.lstat().st_mode
        if stat.S_ISLNK(mode):
            return "link:" + sha(os.fsencode(os.readlink(path)))
        if stat.S_ISREG(mode):
            with path.open("rb") as stream:
                return f"{bool(mode & 0o111)}:" + hashlib.file_digest(stream, "sha256").hexdigest()
        if stat.S_ISDIR(mode):
            return "gitlink:" + git(path, "rev-parse", "HEAD").decode().strip()
    except FileNotFoundError:
        return "missing"
    return None


def working_paths(repo, head):
    changed = git(repo, "diff", "--name-only", "--no-renames", "-z", head, "--")
    untracked = git(repo, "ls-files", "--others", "--exclude-standard", "-z")
    return set(filter(None, changed.split(b"\0"))), set(filter(None, untracked.split(b"\0")))


def baseline(repo):
    head = git(repo, "rev-parse", "HEAD").decode().strip()
    changed, untracked = working_paths(repo, head)
    return {"head": head, "dirty": {sha(name): fingerprint(repo / os.fsdecode(name)) for name in changed | untracked}}


def change_size(repo, initial):
    if not initial:
        return {"files": None, "added": None, "removed": None, "overlap_files": None}
    changed, untracked = working_paths(repo, initial["head"])
    dirty = initial["dirty"]
    files = {
        sha(name): name for name in changed | untracked
        if sha(name) not in dirty or fingerprint(repo / os.fsdecode(name)) != dirty[sha(name)]
    }
    reverted = set(dirty) - {sha(name) for name in changed | untracked}
    overlap = (set(files) & set(dirty)) | reverted
    result = {"files": len(files) + len(reverted), "added": 0, "removed": 0, "overlap_files": len(overlap)}
    if overlap:
        return dict(result, added=None, removed=None)
    stats = git(repo, "diff", "--numstat", "--no-renames", "--no-ext-diff", "--no-textconv",
                "-z", initial["head"], "--")
    for block in filter(None, stats.split(b"\0")):
        added, removed, name = block.split(b"\t", 2)
        if sha(name) in files:
            if added == b"-":
                return dict(result, added=None, removed=None)
            result["added"] += int(added)
            result["removed"] += int(removed)
    for name in files.values():
        if name not in untracked:
            continue
        path = repo / os.fsdecode(name)
        if path.is_symlink():
            result["added"] += 1
        elif path.is_file():
            content = path.read_bytes()
            if b"\0" in content[:8192]:
                return dict(result, added=None, removed=None)
            result["added"] += content.count(b"\n") + bool(content and not content.endswith(b"\n"))
    return result


def rollout_metadata(path):
    for row in records(path):
        if row.get("type") == "session_meta":
            data = row.get("payload", {})
            spawn = (data.get("source") or {}).get("subagent", {}) if isinstance(data.get("source"), dict) else {}
            relation = spawn.get("thread_spawn", {}) if isinstance(spawn, dict) else {}
            return data.get("id"), relation.get("parent_thread_id")
        # A rollout with no leading metadata cannot establish its session identity.
        break
    return None, None


def session_root():
    return Path(os.environ.get("CODEX_HOME", Path.home() / ".codex")) / "sessions"


def find_turn(root, session, explicit=None):
    if not session:
        return None
    found = {}
    ended = set()
    for path in root.rglob(f"*-{session}.jsonl"):
        if rollout_metadata(path)[0] != session:
            continue
        for row in records(path):
            payload = row.get("payload", {})
            if row.get("type") != "event_msg":
                continue
            if payload.get("type") in TURN_END:
                ended.add(payload.get("turn_id"))
            elif payload.get("type") == "task_started":
                turn = payload.get("turn_id")
                if turn and (explicit is None or turn == explicit):
                    found[turn] = {
                        "thread": session, "turn": turn, "at": row["timestamp"],
                        "root_turn": payload.get("root_turn_id") or turn,
                    }
    candidates = (row for turn, row in found.items() if explicit or turn not in ended)
    return max(candidates, key=lambda entry: seconds(entry["at"]), default=None)


def token_fields(usage, fields):
    return {key: number(usage.get(source)) for key, source in fields.items()}


def delta_usage(summary, last, prior):
    total = token_fields(summary, CODEX_FIELDS)
    individual = token_fields(last, CODEX_FIELDS)
    if not any(value is not None for value in total.values()):
        return None, prior, False
    result = {}
    reset = any(value is not None and prior.get(key) is not None and value < prior[key]
                for key, value in total.items())
    observed_delta = (total["total"] - prior["total"]
                      if total["total"] is not None and prior.get("total") is not None else None)
    gap = observed_delta is not None and observed_delta > 0 and individual["total"] is not None and observed_delta != individual["total"]
    complete = not gap
    for key, value in total.items():
        before = prior.get(key)
        if value is None:
            result[key] = None
        elif before is None or reset:
            result[key] = individual[key]
            if result[key] is None or result[key] != value:
                complete = False
        elif gap:
            # A jump can include requests from an unobserved turn. Retain only
            # the explicitly reported last request when it fits inside the jump.
            result[key] = individual[key] if individual["total"] <= observed_delta else None
        else:
            result[key] = value - before
    return result, total, complete


def session_turns(paths, bindings, stages, thread):
    # Merge overlapping rollout segments by native timestamp and projected fields only.
    rows = {}
    for path in paths:
        for row in records(path):
            payload = row.get("payload", {})
            kind = row.get("type")
            subtype = payload.get("type")
            if kind == "turn_context":
                data = {key: payload.get(key) for key in ("turn_id", "root_turn_id", "model", "effort")}
            elif kind == "event_msg" and subtype in {"task_started", *TURN_END}:
                data = {key: payload.get(key) for key in ("turn_id", "root_turn_id")}
                # Some older sessions place the root only in turn_attribution.
                data["root_turn_id"] = data["root_turn_id"] or (payload.get("turn_attribution") or {}).get("root_turn_id")
            elif kind == "event_msg" and subtype == "token_count" and isinstance(payload.get("info"), dict):
                info = payload["info"]
                data = {key: info.get(key) or {} for key in ("total_token_usage", "last_token_usage")}
                data["turn_id"] = payload.get("turn_id")
            else:
                continue
            at = row.get("timestamp")
            if at:
                rows.setdefault((at, kind, subtype, json.dumps(data, sort_keys=True)), (at, kind, subtype, data))

    turns = {}
    prior = {}
    current = None
    for at, kind, subtype, data in sorted(rows.values(), key=lambda row: seconds(row[0])):
        if data.get("turn_id"):
            current = data["turn_id"]
        if not current:
            if subtype == "token_count":
                _, prior, _ = delta_usage(data["total_token_usage"], data["last_token_usage"], prior)
            continue
        turn = turns.setdefault(current, {"model": None, "effort": None, "complete": False, "last_at": at,
                                         "terminal": False, "usage": [], "sound": True, "root": current})
        turn["last_at"] = at
        if data.get("root_turn_id"):
            turn["root"] = data["root_turn_id"]
        if kind == "turn_context":
            turn.update(model=data["model"], effort=data["effort"])
        elif subtype in TURN_END:
            turn.update(terminal=True, complete=subtype == "task_complete")
        elif subtype == "token_count":
            delta, prior, sound = delta_usage(data["total_token_usage"], data["last_token_usage"], prior)
            if data["total_token_usage"] or data["last_token_usage"]:
                turn["sound"] &= sound
            if delta and any(value for value in delta.values() if value is not None):
                turn["usage"].append((at, delta, turn["model"], turn["effort"]))

    result = []
    for ident, turn in turns.items():
        binding = bindings.get(ident) or bindings.get(turn["root"])
        if binding is None:
            continue
        if ident == binding["turn"] and thread != binding["thread"]:
            continue
        stage_entries = stages.get(binding["turn"], [])
        groups = defaultdict(list)
        route_groups = defaultdict(lambda: defaultdict(list))
        for at, usage, model, effort in turn["usage"]:
            phase = binding.get("stage", "planning")
            for stage in stage_entries:
                if seconds(stage["at"]) > seconds(at):
                    break
                phase = stage["stage"]
            groups[phase].append(usage)
            route_groups[(model, effort)][phase].append(usage)
        by_stage = {stage: strict_sum(values) for stage, values in groups.items()}
        by_route = [
            {"model": model, "effort": effort, "stages": {stage: strict_sum(values) for stage, values in stages.items()},
             "usage": strict_sum([value for values in stages.values() for value in values])}
            for (model, effort), stages in route_groups.items()
        ]
        result.append({
            "task": binding["task"], "thread": thread, "turn": ident, "root_turn": turn["root"],
            "model": turn["model"], "effort": turn["effort"], "terminal": turn["terminal"],
            "coverage": ("complete" if turn["complete"] and turn["sound"] and turn["usage"]
                         and by_stage and all(v["total"] is not None for v in by_stage.values()) else
                         "partial" if turn["usage"] else "unavailable"),
            "usage": strict_sum(list(by_stage.values())) if by_stage else token_fields({}, CODEX_FIELDS),
            "stages": by_stage, "routes": by_route, "last_at": turn["last_at"], "source": "codex-rollout-delta",
        })
    return result


def strict_sum(values):
    return {key: sum(row[key] for row in values) if all(row.get(key) is not None for row in values)
            else None for key in CODEX_FIELDS}


def collect_codex(root, bindings, stages):
    if not bindings:
        return []
    wanted = {row["thread"] for row in bindings.values()}
    earliest = min(seconds(row["at"]) for row in bindings.values()) - 86400
    related = defaultdict(list)
    parents = {}
    # Read one metadata line per recent rollout to discover native specialist descendants.
    for path in root.rglob("*.jsonl"):
        try:
            if path.stat().st_mtime < earliest and not any(path.name.endswith(f"-{key}.jsonl") for key in wanted):
                continue
        except FileNotFoundError:
            continue
        thread, parent = rollout_metadata(path)
        if thread:
            related[thread].append(path)
            parents[thread] = parent
    reachable = set(wanted)
    while True:
        extra = {thread for thread, parent in parents.items() if parent in reachable} - reachable
        if not extra:
            break
        reachable.update(extra)
    results = []
    for thread in sorted(reachable):
        results.extend(session_turns(related[thread], bindings, stages, thread))
    return results


def process_start(pid):
    if type(pid) is not int or pid < 1:
        return None
    try:
        fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
        return fields[19] if fields[0] != "Z" else None
    except (OSError, IndexError):
        return None


def cursor_attempt(run, marker):
    outcome = read_json(run / "outcome.json")
    progress = read_json(run / "progress.json")
    if not outcome and marker.get("birth") and process_start(marker.get("pid")) == marker["birth"]:
        return None
    usage_payload = read_json(run / "usage.json")
    validation = []
    native_model = progress.get("model")
    native_duration = None
    for event in records(run / "events.jsonl"):
        if event.get("type") == "system" and event.get("subtype") == "init":
            native_model = event.get("model")
        if event.get("type") == "result":
            if isinstance(event.get("usage"), dict):
                usage_payload = usage_payload or event["usage"]
            if number(event.get("duration_ms")) is not None:
                native_duration = event["duration_ms"] / 1000
        if event.get("type") != "tool_call" or event.get("subtype") != "completed":
            continue
        shell = (event.get("tool_call") or {}).get("shellToolCall") or {}
        args = shell.get("args") or {}
        command = args.get("command")
        known = VALIDATION.findall(command) if isinstance(command, str) else []
        if known:
            finished = ((shell.get("result") or {}).get("success") or {})
            names = [re.sub(r"^npm --prefix [\w./-]+ ", "npm ", name) for name in known]
            validation.append({"checks": names, "shell_exit": number(finished.get("exitCode"))})
    usage = token_fields(usage_payload, CURSOR_FIELDS)
    source = "measured" if usage["total"] is not None else None
    if usage["total"] is None and all(usage[key] is not None for key in ("input", "output")):
        usage["total"] = usage["input"] + usage["output"]
        source = "calculated-input-plus-output"
    allowed = {"completed", "infrastructure", "interrupted", "deadline", "agent-error", "workflow-changed",
               "repeated-exploration", "excessive-exploration", "reasoning-without-progress", "quiet-stream"}
    state = outcome.get("state") if outcome.get("state") in allowed else "interrupted"
    reason = outcome.get("reason")
    failure = None if state == "completed" else state
    if isinstance(reason, str):
        for phrase, label in (
            ("authentication", "authentication"), ("permission or session storage", "permission"),
            ("network", "network"), ("account catalog", "catalog"), ("unexpected model", "unverified-route"),
            ("first meaningful edit overdue", "first-edit-overdue"),
            ("no meaningful progress", "progress-overdue"),
        ):
            if phrase in reason:
                failure = label
                break
    # Recognize only native Grok labels emitted by this wrapper's supported route.
    match = re.fullmatch(r"(Grok [0-9]+\.[0-9]+)(?: [0-9]+K)? +(Medium|High|Extra High|Low)",
                         native_model if isinstance(native_model, str) else "")
    model, effort = (match[1], match[2].lower().replace(" ", "-")) if match else (None, None)
    return {
        "task": marker["task"], "package": marker["package"], "attempt": marker["attempt"],
        "started_at": marker["at"], "model": model, "effort": effort, "effective_label": native_model if match else None,
        "requested_effort": marker.get("effort"), "state": state, "exit": number(outcome.get("exit")),
        "failure_reason": failure, "pre_inference": not (run / "events.jsonl").exists() and state == "infrastructure",
        "elapsed_seconds": duration(progress.get("elapsed_seconds", native_duration)),
        "first_edit_seconds": duration(progress.get("first_edit_seconds")),
        "reads_before_edit": number(progress.get("reads_before_first_edit")), "validation": validation,
        "usage": usage, "total_source": source, "subscription_usage": None,
    }
