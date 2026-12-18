"""Loopback model for the installed OpenCode test, inside bubblewrap only."""
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path


class Model(BaseHTTPRequestHandler):
    def do_POST(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        assert b"UNAPPROVED_CANARY" not in data and b"private.md" not in data
        if sys.argv[1:] == ["console"]:
            answer = "verified" if self.headers.get("Authorization") == "Bearer access-example" else "missing"
            if json.loads(data)["model"] != "deepseek-v4.1-flash-free":
                answer = "unexpected model"
        elif b"Amend contract pair" in data:
            assert b"Alpha" in data and b"Bravo" in data and b"Private sentinel" not in data
            answer = json.dumps(dict(summary="Two amendments", replacement=json.dumps(["First", "Second"])))
        else:
            assert b"Thirty days" in data and b"What notice is required?" in data
            answer = "Notice is thirty days."
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for delta, reason in [
            ({"role": "assistant", "content": answer[:5]}, None),
            ({"content": answer[5:]}, None),
            ({}, "stop"),
        ]:
            event = dict(
                id="fixture", object="chat.completion.chunk", created=1,
                model="notice", choices=[dict(index=0, delta=delta, finish_reason=reason)],
            )
            self.wfile.write(b"data: " + json.dumps(event).encode() + b"\n\n")
        self.wfile.write(b"data: [DONE]\n\n")


if Path.cwd() != Path("/work") or Path.home() != Path("/home/test") or Path("/etc").exists():
    raise SystemExit("Requires the Offish test sandbox")

server = HTTPServer(("127.0.0.1", 0), Model)
config = Path.home() / ".config/opencode"
config.mkdir(parents=True, exist_ok=True)
provider = dict(
    name="Fixture", env=["FIXTURE_API_KEY"],
    package="@opencode/ai/providers/openai-compatible",
    settings=dict(baseURL=f"http://127.0.0.1:{server.server_port}/v1"),
    models=dict(notice=dict(name="Notice")),
)
with (config / "opencode.json").open("x") as file:
    if sys.argv[1:] == ["console"]:
        json.dump(dict(providers=dict(opencode=dict(settings=provider["settings"]))), file)
    else:
        json.dump(dict(model="fixture/notice", providers=dict(fixture=provider)), file)
os.environ["FIXTURE_API_KEY"] = "dummy"
if os.fork():
    server.server_close()
    os.execv("/usr/bin/opencode", ["opencode", "acp"])
os.close(0)
os.close(1)
server.serve_forever()
