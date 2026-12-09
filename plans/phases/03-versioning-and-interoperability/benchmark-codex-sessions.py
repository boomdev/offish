#!/usr/bin/env python3
"""Measure App Server continuation against Offish's bounded replay, offline."""

import argparse
import json
from pathlib import Path
import runpy
import statistics
import tempfile
import time

FIXTURE = runpy.run_path(str(Path(__file__).with_name("check-codex-research-transport.py")))
FACT = "ALDER-REFERENCE-713"
DECISION = "REJECTED-PASSIVE-VOICE"
OLD = "OLD-DATE-2031-02-10"
NEW = "CURRENT-DATE-2031-02-17"
SCHEMA = FIXTURE["SCHEMA"]


def scripted_response(summary):
    text = json.dumps({"summary": summary, "sources": []})
    item = {
        "type": "message", "id": "msg_probe", "role": "assistant", "phase": "final_answer",
        "status": "in_progress", "content": [{"type": "output_text", "text": "", "annotations": []}],
    }
    complete = {**item, "status": "completed", "content": [{"type": "output_text", "text": text, "annotations": []}]}
    packets = [
        ("response.created", {"response": {"id": "resp_probe", "status": "in_progress"}}),
        ("response.output_item.added", {"output_index": 0, "item": item}),
        ("response.output_text.delta", {
            "output_index": 0, "content_index": 0, "item_id": item["id"], "delta": text,
        }),
        ("response.output_item.done", {"output_index": 0, "item": complete}),
        ("response.completed", {"response": {
            "id": "resp_probe", "status": "completed", "output": [complete],
            "usage": {"input_tokens": 400, "input_tokens_details": {"cached_tokens": 120},
                      "output_tokens": 50, "output_tokens_details": {"reasoning_tokens": 0},
                      "total_tokens": 450},
        }}),
    ]
    return FIXTURE["sse"]([(name, {"type": name, **payload}) for name, payload in packets])


def rpc(session, frames, number, method, params):
    session.send({"id": number, "method": method, "params": params})
    for frame in frames:
        if frame.get("id") == number and not frame.get("method"):
            return frame
        if frame.get("id") is not None and frame.get("method"):
            session.reject(frame)
    raise RuntimeError(f"No response to {method}")


def run(binary, launcher, home, thread, payload=None, operation=None, observe=None,
        *, auto_compact=False, compact=False, probe_limit=1):
    bridge = FIXTURE["Bridge"](probe_limit, [observe] * probe_limit if observe else [])
    session = None
    started = time.monotonic()
    try:
        bridge.start()
        program = [part for part in FIXTURE["CODEX_PROGRAM"] if part not in (
            "--enable", "multi_agent_v2_dynamic_tools",
        )]
        if auto_compact:
            program[:0] = ["-c", "model_auto_compact_token_limit=300"]
        # Only the empty per-chat synthetic store differs from the baseline sandbox.
        command = FIXTURE["sandbox"](binary, launcher, bridge.path, None, program)
        if probe_limit == 2:
            # Use the launcher's existing multi-request transport in this local
            # experiment. The mock rejects a third request. Offish stays at one.
            command[command.index("OFFISH_RELAY_ACCEPTS") + 1] = "6"
        FIXTURE["assert_contained"](command)
        if home is not None:
            index = command.index("--remount-ro")
            command[index:index] = ["--bind", str(home), "/tmp/codex"]
        session = FIXTURE["Session"](command)
        frames = session.frames(time.monotonic() + 8)
        initialized = rpc(session, frames, 1, "initialize", {
            "clientInfo": {"name": "OffishSessionProbe", "version": "1"},
        })
        if "error" in initialized:
            raise RuntimeError("Initialize failed")
        session.send({"method": "initialized"})
        if operation:
            response = rpc(session, frames, 2, operation, {"threadId": thread})
            if bridge.bodies:
                raise RuntimeError("A local lifecycle call contacted the fixture")
            return {"success": "result" in response, "error_code": response.get("error", {}).get("code")}
        policy = {"cwd": "/tmp", "sandbox": "read-only", "approvalPolicy": "never"}
        if thread:
            result = rpc(session, frames, 2, "thread/resume", {**policy, "threadId": thread})
        else:
            result = rpc(session, frames, 2, "thread/start", {
                **policy, "model": "gpt-6.1-sol", "ephemeral": home is None,
                "baseInstructions": "Use the current approved revision and retain user decisions.",
            })
        if "error" in result:
            raise RuntimeError(f"Thread {('resumption' if thread else 'start')} failed ({result['error']['code']})")
        thread = result["result"]["thread"]["id"]
        ready = time.monotonic()
        if compact:
            session.send({"id": 3, "method": "thread/compact/start", "params": {"threadId": thread}})
        else:
            session.send({"id": 3, "method": "turn/start", "params": {
                "threadId": thread, "input": [{"type": "text", "text": json.dumps(payload), "text_elements": []}],
                "outputSchema": SCHEMA,
            }})
        first = None
        answer = None
        turn_id = None
        usage_events = []
        completed_at = None
        compacted = False
        completed_status = None
        for frame in frames:
            params = frame.get("params", {})
            method = frame.get("method")
            if frame.get("id") == 3 and not method:
                if compact:
                    if "error" in frame:
                        raise RuntimeError(f"Compaction was refused ({frame['error'].get('code')})")
                    continue
                turn_id = frame.get("result", {}).get("turn", {}).get("id")
                if not turn_id:
                    raise RuntimeError("Turn did not start")
            if frame.get("id") is not None and method:
                session.reject(frame)
            if method == "thread/tokenUsage/updated" and params.get("threadId") == thread and params.get("turnId") == turn_id:
                usage_events.append(params.get("tokenUsage", {}).get("last"))
            if params.get("threadId") != thread:
                continue
            if compact and method == "turn/started":
                turn_id = params["turn"]["id"]
            if turn_id and method == "item/completed" and params.get("turnId") == turn_id:
                compacted |= params["item"]["type"] == "contextCompaction"
            if (method == "item/agentMessage/delta" and params.get("turnId") == turn_id
                    and params.get("delta") and first is None):
                first = time.monotonic()
            if method == "item/completed" and params.get("turnId") == turn_id:
                item = params["item"]
                if item["type"] == "agentMessage":
                    answer = json.loads(item["text"])["summary"]
            if method == "turn/completed" and params["turn"]["id"] == turn_id:
                completed_status = params["turn"]["status"]
                if completed_status != "completed" and not (compact or auto_compact):
                    raise RuntimeError("Turn did not complete")
                completed_at = time.monotonic()
                break
        if compact or auto_compact:
            return {
                "thread": thread, "status": completed_status, "context_compacted": compacted,
                "paths": bridge.request_paths, "bytes": [len(body) for body in bridge.bodies],
                "refused_exchanges": bridge.refused, "duration_ms": round((time.monotonic() - ready) * 1000, 1),
                "usage_notification": usage_events[-1] if usage_events else None,
                "fixture_error": bridge.error,
            }
        if not first or answer is None or completed_at is None or len(bridge.bodies) != 1 or bridge.error:
            raise RuntimeError("Incomplete fixture exchange")
        return {
            "thread": thread, "answer": answer, "request_bytes": len(bridge.bodies[0]),
            "startup_ms": round((ready - started) * 1000, 1),
            "first_delta_ms": round((first - ready) * 1000, 1),
            "total_ms": round((completed_at - started) * 1000, 1),
            "usage_notification": usage_events[-1] if usage_events else None,
        }
    finally:
        if session:
            session.close()
        bridge.close()


def replay(history):
    recent = []
    remaining = 8 * 1024
    for entry in reversed(history[-4:]):
        remaining -= len(json.dumps(entry, ensure_ascii=False, separators=(",", ":")).encode()) + 1
        if remaining < 0:
            break
        recent.append(entry)
    return list(reversed(recent))


def check_evidence(evidence):
    expected = {
        "bounded_replay": (False, False, False, True),
        "native_resume": (True, True, True, True),
    }
    for arm, markers in expected.items():
        actual = evidence[arm]
        keys = ("early_fact", "prior_decision", "stale_snapshot", "current_revision")
        if tuple(actual[key] for key in keys) != markers:
            raise RuntimeError(f"Unexpected continuation markers in {arm}")
    expected_lifecycle = {
        "wrong_store_resume": False,
        "wrong_store_reverse_resume": False,
        "local_delete": True,
        "resume_after_delete": False,
    }
    for operation, success in expected_lifecycle.items():
        if evidence[operation]["success"] != success:
            raise RuntimeError(f"Unexpected lifecycle result for {operation}")
    if not evidence["foreign_turn_isolated"]:
        raise RuntimeError("The foreign chat received markers from the native thread")


def benchmark(binary, launcher, scratch):
    durable = scratch / "durable"
    foreign = scratch / "other-chat"
    durable.mkdir(mode=0o700)
    foreign.mkdir(mode=0o700)
    requests = [
        f"Remember the approved term {FACT} and user decision {DECISION}.",
        f"Approved snapshot revision r1 gives {OLD}.",
        *[f"Continue with the synthetic document exercise, step {i}." for i in range(2, 12)],
        f"Revision r2 supersedes the earlier snapshot. The current approved date is {NEW}.",
        "Recall the original term, user decision, and current date.",
    ]
    paired = {}
    evidence = {}
    for variant, home in [("bounded_replay", None), ("native_resume", durable)]:
        thread = None
        history = []
        measured = []
        for index, request in enumerate(requests):
            payload = {"request": request}
            if home is None:
                payload["conversation_history"] = replay(history)
            markers = {}

            def observe(body):
                wire = json.dumps(json.loads(body)["input"])
                markers.update({key: value in wire for key, value in [
                    ("early_fact", FACT), ("prior_decision", DECISION), ("stale_snapshot", OLD),
                    ("current_revision", NEW),
                ]})
                answer = "Acknowledged."
                if index == len(requests) - 1:
                    answer = ";".join(key for key, present in markers.items() if present)
                return scripted_response(answer)

            result = run(binary, launcher, home, thread, payload, observe=observe)
            thread = result.pop("thread") if home else None
            result.pop("thread", None)
            history.append({"prompt": request, "answer": result.pop("answer")})
            measured.append(result)
            if index == len(requests) - 1:
                evidence[variant] = {**markers, **result}
        paired[variant] = {
            "turns": len(measured),
            "median": {metric: statistics.median(row[metric] for row in measured)
                       for metric in ("request_bytes", "startup_ms", "first_delta_ms", "total_ms")},
            "usage_events": sum(row["usage_notification"] is not None for row in measured),
        }
        if home:
            foreign_markers = []

            def observe_foreign(body):
                wire = json.dumps(json.loads(body)["input"])
                foreign_markers.extend(marker for marker in (FACT, DECISION, OLD, NEW) if marker in wire)
                return scripted_response("Acknowledged.")

            foreign_turn = run(binary, launcher, foreign, None, {"request": "Independent conversation."},
                               observe=observe_foreign)
            evidence["foreign_turn_isolated"] = foreign_turn["thread"] != thread and not foreign_markers
            evidence["wrong_store_resume"] = run(binary, launcher, foreign, thread, operation="thread/resume")
            evidence["wrong_store_reverse_resume"] = run(
                binary, launcher, home, foreign_turn["thread"], operation="thread/resume",
            )
            evidence["local_delete"] = run(binary, launcher, home, thread, operation="thread/delete")
            evidence["resume_after_delete"] = run(binary, launcher, home, thread, operation="thread/resume")
    check_evidence(evidence)
    return {"series": paired, "final_probe": evidence}


def exercise_compaction(binary, launcher, scratch):
    results = {}
    for kind, probe_limit in (("explicit", 1), ("automatic", 1), ("automatic_two_exchange_probe", 2)):
        home = scratch / kind
        home.mkdir(mode=0o700)
        before = run(binary, launcher, home, None, {"request": f"Keep the synthetic term {FACT}."},
                     observe=lambda _: scripted_response("Acknowledged."))
        compacted = run(binary, launcher, home, before["thread"], {"request": "Continue after compaction."},
                        compact=kind == "explicit", auto_compact=kind != "explicit", probe_limit=probe_limit,
                        observe=lambda _: scripted_response(f"Synthetic compaction summary contains {FACT}."))
        observed = {}

        def verify(body):
            wire = json.dumps(json.loads(body)["input"])
            observed.update(term=FACT in wire, current=NEW in wire, rejected=DECISION in wire)
            return scripted_response("Acknowledged.")

        after = run(binary, launcher, home, before["thread"], {
            "request": "Inspect the current synthetic document after restart.",
            "offish_working_state": {"revision": NEW, "proposal_state": DECISION},
        }, observe=verify)
        if after["thread"] != before["thread"] or not observed.get("current") or not observed.get("rejected"):
            raise RuntimeError("The resumed turn omitted the current working state")
        compacted.pop("thread")
        results[kind] = {**compacted, "after_restart": observed}
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=FIXTURE["BINARY"])
    parser.add_argument("--compaction", action="store_true", help="Probe the ordinary budget during compaction")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="offish-session-benchmark-") as directory:
        scratch = Path(directory)
        launcher = scratch / "launcher"
        FIXTURE["compile_launcher"](FIXTURE["PRODUCTION_LAUNCHER"], launcher)
        result = (exercise_compaction if args.compaction else benchmark)(args.binary.resolve(), launcher, scratch)
        print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
