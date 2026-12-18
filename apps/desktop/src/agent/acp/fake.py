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
option = dict(category="model", type="select", options=[dict(value="fixture/model")])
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
    if scenario == "malformed":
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
