"""Isolated test peer. No access to Offish files or live models."""
import json
import sys


def receive(method):
    request = json.loads(input())
    assert request["jsonrpc"] == "2.0" and request["method"] == method
    return request


def reply(request, **result):
    print(json.dumps(dict(jsonrpc="2.0", id=request["id"], result=result)), flush=True)


hello = receive("initialize")
assert hello["params"] == dict(protocolVersion=1, clientCapabilities={})
reply(hello, protocolVersion=1, agentCapabilities={})
session = receive("session/new")
assert session["params"] == dict(cwd="/work", mcpServers=[])
model = "opencode/fixture" if sys.argv[1:] == ["account"] else "fixture/model"
option = dict(currentValue=model, category="model", type="select", options=[dict(value=model)])
reply(session, sessionId="fresh", configOptions=[option])

if len(sys.argv) > 1:
    import os
    import time
    from pathlib import Path

    request = receive("session/prompt")
    assert request["params"]["sessionId"] == "fresh"
    assert os.getcwd() == "/work" and not os.listdir()
    assert os.listdir("/home") == ["test"] and not Path("/etc/passwd").exists()
    assert not Path("/run/user").exists() and "USER" not in os.environ
    try:
        Path("write").touch(exist_ok=False)
        raise AssertionError("writable work directory")
    except OSError as error:
        assert error.errno == 30

    def notify(kind, session="fresh"):
        update = dict(sessionUpdate=kind, content=dict(type="text", text="Safe answer"))
        params = dict(sessionId=session, update=update)
        print(json.dumps(dict(jsonrpc="2.0", method="session/update", params=params)), flush=True)

    scenario = sys.argv[1]
    if scenario == "document":
        def answer(data):
            update = dict(sessionUpdate="agent_message_chunk",
                          content=dict(type="text", text=json.dumps(data)))
            print(json.dumps(dict(jsonrpc="2.0", method="session/update",
                                  params=dict(sessionId="fresh", update=update))), flush=True)

        def content(turn):
            return json.loads(turn["params"]["prompt"][0]["text"])

        body = content(request)
        notice = "Give 30 days’ notice."
        if body["request"].startswith("Review batch "):
            index = int(body["request"].split()[2])
            core = body["references"][1]["text"]
            finding = dict(quote=notice, note="Short notice", reference=None)
            answer(dict(batch=index, findings=[finding] if notice in core else []))
        else:
            doc = body["document_references"][0]
            assert notice not in str(body) and doc["bytes"] > 49152
            for step in range(15):
                answer(dict(research=dict(tool="read_document", id=doc["id"], start=0, end=1)))
                reply(request, stopReason="end_turn")
                request = receive("session/prompt")
                assert len(content(request)["research_results"]) == 1
            usage = dict(sessionUpdate="usage_update", used=420, size=8192)
            print(json.dumps(dict(jsonrpc="2.0", method="session/update",
                                  params=dict(sessionId="fresh", update=usage))), flush=True)
            answer(dict(research=dict(tool="read_document", id=doc["id"],
                                      start=doc["bytes"] - 128, end=doc["bytes"])))
            reply(request, stopReason="end_turn")
            request = receive("session/prompt")
            assert notice in str(content(request)["research_results"])
            answer(dict(summary=notice, requires_edit=False))
    elif scenario == "stream":
        notify("agent_thought_chunk")
        for chunk in ['{"summary":"Hello', ' there","replacement":"private"}']:
            update = dict(sessionUpdate="agent_message_chunk", content=dict(type="text", text=chunk))
            print(json.dumps(dict(jsonrpc="2.0", method="session/update",
                                  params=dict(sessionId="fresh", update=update))), flush=True)
    elif scenario == "account":
        body = json.loads(request["params"]["prompt"][0]["text"])
        assert body["request"] == "Read the approved context"
        update = dict(sessionUpdate="agent_message_chunk", content=dict(
            type="text", text=json.dumps(dict(summary="Synthetic notice.", requires_edit=False))))
        print(json.dumps(dict(jsonrpc="2.0", method="session/update",
                              params=dict(sessionId="fresh", update=update))), flush=True)
    elif scenario == "malformed":
        print("{")
    elif scenario == "large":
        print(" " * 262144)
    elif scenario == "wrong":
        notify("agent_message_chunk", "wrong")
    elif scenario == "write":
        print(json.dumps(dict(jsonrpc="2.0", id=4, method="fs/write_text_file", params={})))
    elif scenario == "cancel":
        notify("agent_message_chunk")
        assert json.loads(input()) == dict(jsonrpc="2.0", method="session/cancel",
                                           params=dict(sessionId="fresh"))
        reply(request, stopReason="cancelled")
        time.sleep(60)
    elif scenario == "ok":
        notify("agent_message_chunk")
    else:
        notify(scenario)
    reply(request, stopReason="end_turn")
