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
