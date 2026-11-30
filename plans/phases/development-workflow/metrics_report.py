"""Task projection and aggregates for the local workflow ledger."""

from collections import Counter, defaultdict
from csv import DictWriter
from math import ceil
from statistics import median

from metrics_telemetry import CODEX_FIELDS, seconds


STALLS = {"repeated-exploration", "excessive-exploration", "reasoning-without-progress", "quiet-stream"}
CSV_COMMON = ("task", "category", "strategy", "complexity", "started_at", "status")
CSV_ATTEMPT = ("attempt", "package", "started_at", "model", "effort", "effective_label", "requested_effort",
               "state", "exit", "failure_reason", "decision", "retry_reason", "elapsed_seconds",
               "first_edit_seconds", "reads_before_edit", "total_source", "subscription_usage")
CSV_FIELDS = {
    "tasks": (*CSV_COMMON, "description", "provenance", "started_source", "completed_at", "elapsed_seconds",
              "files", "added", "removed", "overlap_files", "packages", "implementation_attempts",
              "first_attempt_accepted", "stalls", "direct_intervention", "direct_reason", "complete_usage",
              *(f"{engine}_{field}_{metric}" for engine in ("codex", "cursor") for field in CODEX_FIELDS
                for metric in ("total", "known"))),
    "attempts": (*CSV_COMMON, *("attempt_started_at" if key == "started_at" else key for key in CSV_ATTEMPT),
                 "validation", *CODEX_FIELDS),
    "codex": (*CSV_COMMON, "turn", "thread", "model", "effort", "stage", "coverage", *CODEX_FIELDS),
}


def nullable_elapsed(start, end):
    return round(max(0, seconds(end) - seconds(start)), 3) if start and end else None


def sum_usage(rows, *, complete):
    return {
        field: {
            "total": sum(row[field] for row in rows) if complete and all(row.get(field) is not None for row in rows) else None,
            "known": sum(row[field] for row in rows if row.get(field) is not None)
                     if not rows or any(row.get(field) is not None for row in rows) else None,
        }
        for field in CODEX_FIELDS
    }


def tasks_from(ledger):
    tasks = {}
    attempt_reviews = {}
    for row in ledger:
        kind = row["kind"]
        ident = row.get("task")
        if kind == "task_started":
            tasks[ident] = {**row, "packages": set(), "bindings": {}, "attempts": {}, "codex": {}}
        elif kind == "review_due" or ident not in tasks:
            continue
        elif kind == "turn_bound":
            tasks[ident]["bindings"][row["turn"]] = row
        elif kind == "package":
            tasks[ident]["packages"].add(row["package"])
        elif kind == "telemetry_gap":
            tasks[ident]["telemetry_gap"] = True
        elif kind == "task_finished":
            tasks[ident]["finish"] = row
        elif kind == "attempt":
            tasks[ident]["attempts"][row["attempt"]] = row.copy()
        elif kind == "attempt_review":
            attempt_reviews[(ident, row["attempt"])] = row
        elif kind == "codex_turn":
            tasks[ident]["codex"][(row["thread"], row["turn"])] = row

    for ident, task in tasks.items():
        finish = task.get("finish", {})
        task["status"] = finish.get("status")
        task["completed_at"] = finish.get("at")
        task["elapsed_seconds"] = nullable_elapsed(task["started_at"], task["completed_at"])
        task["changes"] = finish.get("changes", {"files": None, "added": None, "removed": None, "overlap_files": None})
        task["direct_intervention"] = finish.get("direct_intervention", True if task["strategy"] == "direct" else None)
        task["direct_reason"] = finish.get("direct_reason")
        task["attempts"] = sorted(task["attempts"].values(), key=lambda row: (row["started_at"], row["attempt"]))
        for attempt in task["attempts"]:
            review = attempt_reviews.get((ident, attempt["attempt"]), {})
            attempt["decision"] = review.get("decision")
            attempt["retry_reason"] = review.get("reason")
            if attempt["state"] == "completed" and attempt["decision"] in {"retry", "rejected"}:
                attempt["failure_reason"] = review.get("reason") or "review-rejected"
        task["packages"] |= {attempt["package"] for attempt in task["attempts"]}
        task["codex"] = list(task["codex"].values())
        implemented = [attempt for attempt in task["attempts"] if attempt["state"] != "infrastructure"]
        task["implementation_attempts"] = len(implemented)
        task["first_attempt_accepted"] = None
        if implemented or task["packages"]:
            task["first_attempt_accepted"] = all(
                next((attempt["decision"] for attempt in implemented if attempt["package"] == package), None) == "accepted"
                for package in task["packages"]
            ) and task["status"] == "accepted" and not task["direct_intervention"]

        reconciled = {row["turn"] for row in task["codex"]
                      if row["coverage"] == "complete"}
        codex_ok = (task["started_source"] == "native-turn" and not task.get("telemetry_gap")
                    and bool(task["bindings"]) and set(task["bindings"]) <= reconciled
                    and all(row["coverage"] == "complete" for row in task["codex"]))
        # Missing usage from a catalog-only run is still retained on the individual attempt.
        inference_attempts = [row for row in task["attempts"] if not row.get("pre_inference")]
        packages_observed = task["packages"] <= {row["package"] for row in task["attempts"]}
        cursor_ok = packages_observed and all(row["usage"]["total"] is not None for row in inference_attempts)
        task["codex_usage"] = sum_usage([row["usage"] for row in task["codex"]], complete=codex_ok)
        if not task["codex"]:
            task["codex_usage"] = {field: {"total": None, "known": None} for field in CODEX_FIELDS}
        task["cursor_usage"] = sum_usage([row["usage"] for row in inference_attempts], complete=cursor_ok)
        if not packages_observed and not inference_attempts:
            task["cursor_usage"] = {field: {"total": None, "known": None} for field in CODEX_FIELDS}
        task["complete_usage"] = codex_ok and cursor_ok
        task["codex_coverage"] = "complete" if codex_ok else "partial" if task["codex_usage"]["total"]["known"] is not None else "unavailable"
    return list(tasks.values())


def matches(task, args):
    if args.category != "all" and task["category"] != args.category:
        return False
    if args.strategy and task["strategy"] != args.strategy:
        return False
    date = task["started_at"][:10]
    if args.start and date < args.start or args.end and date > args.end:
        return False
    if args.complexity and task["complexity"] != args.complexity:
        return False
    if not args.model and not args.effort:
        return True
    return any(
        (not args.model or (row["model"] or "").casefold() == args.model.casefold())
        and (not args.effort or (row["effort"] or "").lower().replace(" ", "-") == args.effort)
        for row in task["attempts"] + [route for turn in task["codex"] for route in codex_routes(turn)]
    )


def codex_routes(turn):
    return turn.get("routes") or [turn]


def ratio(numerator, denominator):
    return round(numerator / denominator, 4) if denominator else None


def timing(samples):
    values = sorted(value for value in samples if value is not None)
    return {
        "samples": len(values), "median": round(median(values), 3) if values else None,
        "p90": values[ceil(len(values) * 0.9) - 1] if values else None,
    }


def aggregate(tasks):
    attempts = [row for task in tasks for row in task["attempts"]]
    implementations = [row for row in attempts if row["state"] != "infrastructure"]
    accepted = [task for task in tasks if task["status"] == "accepted"]
    first_attempt = [task for task in tasks if task["first_attempt_accepted"] is not None]
    intervention_known = [task for task in tasks if task["direct_intervention"] is not None]
    delegated = [task for task in intervention_known if task["strategy"] == "delegated"]
    stalls = Counter(row["state"] for row in implementations if row["state"] in STALLS)
    models = defaultdict(list)
    for row in implementations:
        models[(row["model"], row["effort"])].append(row)
    codex_models = defaultdict(list)
    for task in tasks:
        for row in task["codex"]:
            for route in codex_routes(row):
                codex_models[(route["model"], route["effort"])].append({**route, "coverage": row["coverage"]})
    usage = {}
    for engine in ("codex", "cursor"):
        values = [task[f"{engine}_usage"]["total"] for task in tasks]
        known = [value["known"] for value in values if value["known"] is not None]
        most = sum(known) if known else None
        complete_tasks = sum(value["total"] is not None for value in values)
        usage[engine] = {
            "known_tokens": most, "tasks_with_known_usage": len(known),
            "tasks_with_complete_totals": complete_tasks,
            "known_tokens_per_accepted_task": ratio(most, len(accepted)) if most is not None else None,
            "tokens_per_accepted_task": ratio(most, len(accepted)) if most is not None and complete_tasks == len(tasks) else None,
        }
    usage["codex"]["total_sources"] = dict(Counter(
        row["source"] for task in tasks for row in task["codex"] if row["usage"]["total"] is not None
    ))
    usage["cursor"]["total_sources"] = dict(Counter(
        row["total_source"] for row in attempts if row.get("total_source") is not None
    ))
    by_cohort = defaultdict(list)
    for task in tasks:
        by_cohort[(task["category"], task["strategy"], task["complexity"])].append(task)
    cohorts = [
        {"category": key[0], "strategy": key[1], "complexity": key[2], "tasks": len(rows),
         "accepted": sum(row["status"] == "accepted" for row in rows),
         "median_files": timing([row["changes"]["files"] for row in rows])["median"],
         "median_changed_lines": timing([row["changes"]["added"] + row["changes"]["removed"]
                                         for row in rows if row["changes"]["added"] is not None
                                         and row["changes"]["removed"] is not None])["median"],
         "known_codex_tokens": sum(known) if (known := [row["codex_usage"]["total"]["known"]
                               for row in rows if row["codex_usage"]["total"]["known"] is not None]) else None,
         "complete_codex_tasks": sum(row["codex_coverage"] == "complete" for row in rows)}
        for key, rows in sorted(by_cohort.items())
    ]
    return {
        "tasks": len(tasks), "accepted_tasks": len(accepted),
        "status_counts": dict(Counter(task["status"] or "open" for task in tasks)),
        "attempts": len(implementations), "infrastructure_runs": len(attempts) - len(implementations),
        "usage": usage,
        "cursor_first_attempt_acceptance_rate": ratio(sum(row["first_attempt_accepted"] for row in first_attempt), len(first_attempt)),
        "cursor_first_attempt_eligible_tasks": len(first_attempt),
        "average_implementation_attempts_per_task": ratio(len(implementations), len(tasks)),
        "time_to_first_edit_seconds": timing([row["first_edit_seconds"] for row in implementations]),
        "time_to_acceptance_seconds": timing([row["elapsed_seconds"] for row in accepted]),
        "stall_rate": ratio(sum(stalls.values()), len(implementations)), "stalls": dict(stalls),
        "codex_direct_intervention_rate": ratio(sum(row["direct_intervention"] for row in intervention_known), len(intervention_known)),
        "direct_intervention_known_tasks": len(intervention_known),
        "delegated_fallback_rate": ratio(sum(row["direct_intervention"] for row in delegated), len(delegated)),
        "cursor_by_route": [
            {"model": key[0], "effort": key[1], "attempts": len(rows),
             "accepted_attempts": sum(row["decision"] == "accepted" for row in rows),
             "acceptance_rate": ratio(sum(row["decision"] == "accepted" for row in rows), len(rows))}
            for key, rows in sorted(models.items(), key=lambda item: str(item[0]))
        ],
        "codex_by_route": [
            {"model": key[0], "effort": key[1], "turns": len(rows),
             "usage": sum_usage([row["usage"] for row in rows], complete=all(row["coverage"] == "complete" for row in rows))}
            for key, rows in sorted(codex_models.items(), key=lambda item: str(item[0]))
        ],
        "failure_reasons": dict(Counter(row["failure_reason"] for row in attempts if row["failure_reason"]).most_common()),
        "retry_reasons": dict(Counter(row["retry_reason"] for row in attempts if row["retry_reason"] and row["decision"] == "retry").most_common()),
        "complete_usage_percentage": round(100 * sum(task["complete_usage"] for task in tasks) / len(tasks), 2) if tasks else None,
        "cohorts": cohorts,
    }


def csv_label(value):
    return "'" + value if value and value.startswith(("=", "+", "-", "@")) else value


def csv_rows(tasks, view):
    for task in tasks:
        common = {"task": task["task"], "category": task["category"], "strategy": task["strategy"],
                  "complexity": task["complexity"], "started_at": task["started_at"], "status": task["status"]}
        if view == "tasks":
            yield {**common, "description": csv_label(task["description"]), "provenance": csv_label(task.get("provenance")),
                   "started_source": task["started_source"], "completed_at": task["completed_at"],
                   "elapsed_seconds": task["elapsed_seconds"], **task["changes"],
                   "packages": len(task["packages"]), "implementation_attempts": task["implementation_attempts"],
                   "first_attempt_accepted": task["first_attempt_accepted"],
                   "stalls": sum(row["state"] in STALLS for row in task["attempts"]),
                   "direct_intervention": task["direct_intervention"], "direct_reason": task["direct_reason"],
                   "complete_usage": task["complete_usage"],
                   **{f"{engine}_{field}_{metric}": count
                      for engine in ("codex", "cursor") for field, metrics in task[f"{engine}_usage"].items()
                      for metric, count in metrics.items()}}
        elif view == "attempts":
            for row in task["attempts"]:
                yield {**common, **{f"attempt_{key}" if key == "started_at" else key: row.get(key)
                                   for key in CSV_ATTEMPT},
                       "validation": "|".join("+".join(item["checks"]) + f":{item['shell_exit']}" for item in row["validation"]),
                       **row["usage"]}
        else:
            for row in task["codex"]:
                for route in codex_routes(row):
                    for stage, usage in (route["stages"] or {"unattributed": route["usage"]}).items():
                        yield {**common, "turn": row["turn"], "thread": row["thread"], "model": route["model"],
                               "effort": route["effort"], "stage": stage, "coverage": row["coverage"], **usage}


def export_csv(tasks, view, output):
    writer = DictWriter(output, fieldnames=CSV_FIELDS[view])
    writer.writeheader()
    writer.writerows(csv_rows(tasks, view))
