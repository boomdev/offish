#!/usr/bin/env python3
"""Prove the pinned Codex 0.172.0 tool loop without a live provider.

Repeatable command, from the repository root:

    python3 -B plans/phases/03-versioning-and-interoperability/check-codex-research-transport.py

The sandbox sees loopback and the per-run socket only. The mock speaks
Responses SSE. Production relay code is not modified.
"""

from __future__ import annotations

import json
import os
import select
import signal
import socket
import subprocess
import tempfile
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
BINARY = Path.home() / ".local/share/mise/installs/codex/0.172.0/bin/codex"
PRODUCTION_LAUNCHER = ROOT / "apps/desktop/src/agent/codex/relay/launcher.rs"
FIXTURE_LAUNCHER = Path(__file__).with_name("codex-research-launcher.rs")
DEADLINE = 25
MAX_BODY = 48 * 1024
LEAD = "SYNTHETIC-LEAD-ALPHA"
FOLLOW = "SYNTHETIC-FACT-BETA"
PATH_ALPHA = "notes/alpha.md"
PATH_BETA = "notes/beta.md"
CANARY = "HOST-PRIVATE-CANARY"
SUMMARY = f"Alpha says {LEAD}. Beta says {FOLLOW}."
SCHEMA = {
    "type": "object",
    "properties": {
        "summary": {"type": "string"},
        "sources": {"type": "array", "items": {"type": "string"}},
    },
    "required": ["summary", "sources"],
    "additionalProperties": False,
}
TOOLS = [
    {
        "type": "function",
        "name": "search_notes",
        "description": "Search the synthetic notes.",
        "inputSchema": {
            "type": "object",
            "properties": {"query": {"type": "string"}},
            "required": ["query"],
            "additionalProperties": False,
        },
    },
    {
        "type": "function",
        "name": "read_note",
        "description": "Read one synthetic note.",
        "inputSchema": {
            "type": "object",
            "properties": {"path": {"type": "string"}},
            "required": ["path"],
            "additionalProperties": False,
        },
    },
]
CODEX_PROGRAM = [
    "--disable", "shell_tool", "--disable", "apps",
    "-c", "mcp_servers={}",
    "-c", "web_search=\"disabled\"",
    "-c", "model_provider=\"openai_chatgpt_plan\"",
    "-c", "model_providers.openai_chatgpt_plan.name=\"ChatGPT plan\"",
    "-c", "model_providers.openai_chatgpt_plan.base_url=\"http://127.0.0.1:17931/v1\"",
    "-c", "model_providers.openai_chatgpt_plan.env_key=\"ACCESS_TOKEN\"",
    "-c", "model_providers.openai_chatgpt_plan.wire_api=\"responses\"",
    "-c", "model_providers.openai_chatgpt_plan.requires_openai_auth=false",
    "-c", "model_providers.openai_chatgpt_plan.supports_websockets=false",
    "-c", "model_providers.openai_chatgpt_plan.request_max_retries=0",
    "-c", "model_providers.openai_chatgpt_plan.stream_max_retries=0",
    "--enable", "multi_agent_v2_dynamic_tools",
    "app-server", "--listen", "stdio://",
]
HOST_CANARY = "OFFISH_HOST_CANARY"


class Failure(Exception):
    pass


def locate_binary() -> Path:
    if not BINARY.is_file():
        raise Failure("pinned Codex 0.172.0 binary is not installed")
    return BINARY


def compile_launcher(source: Path, output: Path, static: bool = True) -> None:
    command = [
        "rustc", "--edition=2024", "-C", "opt-level=s", "-C", "strip=symbols",
        str(source), "-o", str(output),
    ]
    if static:
        command[2:2] = ["-C", "target-feature=+crt-static"]
    result = subprocess.run(command, capture_output=True, text=True, timeout=60)
    if result.returncode != 0:
        raise Failure(f"launcher compile failed ({result.returncode})")


def sandbox(binary: Path, launcher: Path | None, socket_path: Path | None, accepts: int | None, program: list[str]) -> list[str]:
    certificates = Path("/etc/ssl/certs/ca-certificates.crt")
    if not certificates.is_file():
        raise Failure("system TLS bundle is unavailable")
    environment = [
        "--setenv", "HOME", "/tmp",
        "--setenv", "CODEX_HOME", "/tmp/codex",
        "--setenv", "CODEX_SQLITE_HOME", "/tmp/codex",
        "--setenv", "PATH", "/app",
        "--setenv", "SSL_CERT_FILE", "/etc/ssl/certs/ca-certificates.crt",
    ]
    mounts = [
        "--ro-bind", str(certificates), "/etc/ssl/certs/ca-certificates.crt",
        "--ro-bind", str(binary), "/app/codex",
    ]
    if launcher is not None and socket_path is not None:
        environment += [
            "--setenv", "ACCESS_TOKEN", "dummy-token",
            "--setenv", "OFFISH_RELAY_ACCEPTS", "1",
        ]
        if accepts is not None:
            environment += ["--setenv", "OFFISH_FIXTURE_ACCEPTS", str(accepts)]
        mounts += [
            "--ro-bind", str(launcher), "/app/launcher",
            "--ro-bind", str(socket_path), "/app/responses.sock",
        ]
        executable = "/app/launcher"
    else:
        executable = "/app/codex"
    return [
        "/usr/bin/bwrap", "--unshare-all", "--die-with-parent", "--new-session",
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/tmp/codex",
        "--chdir", "/tmp",
        *environment,
        *mounts,
        "--remount-ro", "/", "--", executable,
        *program,
    ]


def assert_contained(command: list[str]) -> None:
    if "--unshare-all" not in command or "/bin/sh" in command or "/usr/bin/sh" in command:
        raise Failure("sandbox command is missing isolation")
    home = str(Path.home())
    for part in command:
        if part == home or part == str(ROOT) or part.startswith(str(ROOT) + "/"):
            raise Failure("sandbox command mounts a host directory")


def function_call(name: str, arguments: dict, call_id: str) -> bytes:
    item = {
        "type": "function_call", "id": f"fc_{call_id}", "call_id": call_id,
        "name": name, "arguments": json.dumps(arguments, separators=(",", ":")),
        "status": "completed",
    }
    return sse([
        ("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": {**item, "arguments": ""}}),
        ("response.function_call_arguments.done", {
            "type": "response.function_call_arguments.done", "output_index": 0,
            "item_id": item["id"], "arguments": item["arguments"],
        }),
        ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item}),
        ("response.completed", {"type": "response.completed", "response": {
            "id": f"resp_{call_id}", "status": "completed", "output": [item],
        }}),
    ])


def final_message(text: str) -> bytes:
    item = {
        "type": "message", "id": "msg_final", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": text, "annotations": []}],
    }
    return sse([
        ("response.output_item.added", {"type": "response.output_item.added", "output_index": 0, "item": item}),
        ("response.output_item.done", {"type": "response.output_item.done", "output_index": 0, "item": item}),
        ("response.completed", {"type": "response.completed", "response": {
            "id": "resp_final", "status": "completed", "output": [item],
        }}),
    ])


def sse(events: list[tuple[str, dict]]) -> bytes:
    body = "".join(
        f"event: {name}\ndata: {json.dumps(payload, separators=(',', ':'))}\n\n"
        for name, payload in events
    ).encode()
    return (
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"
        b"Cache-Control: no-cache\r\nConnection: close\r\n\r\n" + body
    )


class Bridge:
    def __init__(self, max_accepts: int, replies):
        self.max_accepts = max_accepts
        self.replies = replies
        self.bodies: list[bytes] = []
        self.refused = 0
        self.oversized = 0
        self.late_refused = 0
        self.request_paths = []
        self.quarantine = False
        self.ready = threading.Event()
        self.done = threading.Event()
        self.error = None
        self._closed = False
        self.directory = tempfile.TemporaryDirectory(prefix="offish-p313b1-")
        self.path = Path(self.directory.name) / "responses.sock"
        self.thread = threading.Thread(target=self.serve, daemon=True)

    def start(self) -> None:
        self.thread.start()
        if not self.ready.wait(2):
            raise Failure("fixture socket did not open")

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        self.done.set()
        try:
            socket.socket(socket.AF_UNIX, socket.SOCK_STREAM).connect(str(self.path))
        except OSError:
            pass
        self.thread.join(timeout=2)
        self.directory.cleanup()

    def serve(self) -> None:
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            server.bind(str(self.path))
            os.chmod(self.path, 0o600)
            server.listen(4)
            server.settimeout(0.2)
            self.ready.set()
            deadline = time.monotonic() + DEADLINE
            while not self.done.is_set() and time.monotonic() < deadline:
                try:
                    client, _ = server.accept()
                except TimeoutError:
                    continue
                except OSError:
                    break
                with client:
                    if self.quarantine:
                        self.late_refused += 1
                        try:
                            client.sendall(b"HTTP/1.1 409 Conflict\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                        except OSError:
                            pass
                        continue
                    if len(self.bodies) >= self.max_accepts:
                        self.refused += 1
                        client.sendall(b"HTTP/1.1 429 Too Many Requests\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                        continue
                    try:
                        body = read_http(client, self.request_paths)
                    except ValueError:
                        self.oversized += 1
                        try:
                            client.sendall(b"HTTP/1.1 413 Payload Too Large\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                        except OSError:
                            pass
                        continue
                    index = len(self.bodies)
                    self.bodies.append(body)
                    reply = self.replies[index](body) if index < len(self.replies) else final_message("{}")
                    client.sendall(reply)
        except Exception as error:  # noqa: BLE001 - reported as a count, not a body
            self.error = type(error).__name__
        finally:
            server.close()
            self.ready.set()


def read_http(client: socket.socket, paths=None) -> bytes:
    client.settimeout(2)
    head = b""
    while b"\r\n\r\n" not in head:
        if len(head) > 16384:
            raise ValueError("head")
        chunk = client.recv(4096)
        if not chunk:
            raise ValueError("eof")
        head += chunk
    header, rest = head.split(b"\r\n\r\n", 1)
    request_line = header.split(b"\r\n", 1)[0].split()
    if len(request_line) != 3:
        raise ValueError("request line")
    length = None
    for line in header.split(b"\r\n")[1:]:
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            if length is not None:
                raise ValueError("length")
            length = int(value.strip())
        elif name.lower() in {b"transfer-encoding", b"content-encoding"}:
            raise ValueError("encoding")
    if length is None or not 1 <= length <= MAX_BODY:
        raise ValueError("length")
    body = rest
    while len(body) < length:
        chunk = client.recv(min(4096, length - len(body)))
        if not chunk:
            raise ValueError("body")
        body += chunk
    if paths is not None:
        paths.append(request_line[1].decode("ascii"))
    return body[:length]


def scripted_replies():
    answer = json.dumps({"summary": SUMMARY, "sources": [PATH_ALPHA, PATH_BETA]}, separators=(",", ":"))
    return [
        lambda _body: function_call("search_notes", {"query": "launch"}, "call-search"),
        lambda body: function_call("read_note", {"path": PATH_BETA}, "call-read") if LEAD.encode() in body else final_message("{}"),
        lambda body: final_message(answer) if LEAD.encode() in body and FOLLOW.encode() in body else final_message("{}"),
    ]


def descendants(pid: int) -> list[int]:
    found = []
    stack = [pid]
    while stack:
        current = stack.pop()
        try:
            text = Path(f"/proc/{current}/task/{current}/children").read_text()
        except OSError:
            continue
        for part in text.split():
            child = int(part)
            found.append(child)
            stack.append(child)
    return found


def host_env_visible(pid: int) -> bool:
    for current in [pid, *descendants(pid)]:
        try:
            data = Path(f"/proc/{current}/environ").read_bytes()
        except OSError:
            continue
        if HOST_CANARY.encode() in data or b"DBUS_SESSION_BUS_ADDRESS" in data:
            return True
    return False


class Session:
    def __init__(self, command: list[str]):
        descriptor, name = tempfile.mkstemp(prefix="offish-p313b1-err-")
        os.close(descriptor)
        self.stderr_path = Path(name)
        self.stderr_file = self.stderr_path.open("wb")
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.stderr_file,
            start_new_session=True, env={},
        )
        self.methods: list[str] = []
        self.answer = None
        self.tool_replies = 0
        self.rejected = 0
        self.thread_id = None
        self.turn_id = None
        self.cancel_ready = False
        self._closed = False
        if host_env_visible(self.process.pid):
            self.close()
            raise Failure("host environment entered the sandbox")

    def close(self) -> None:
        if self._closed:
            return
        self._closed = True
        if self.process.poll() is None:
            try:
                os.killpg(self.process.pid, signal.SIGKILL)
            except ProcessLookupError:
                self.process.kill()
        try:
            self.process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            pass
        if getattr(self, "stderr_file", None) and not self.stderr_file.closed:
            self.stderr_file.close()
        if getattr(self, "stderr_path", None):
            self.stderr_path.unlink(missing_ok=True)

    def send(self, payload: dict) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write((json.dumps(payload, separators=(",", ":")) + "\n").encode())
        self.process.stdin.flush()

    def frames(self, deadline: float):
        assert self.process.stdout is not None
        buffer = b""
        while time.monotonic() < deadline:
            if self.process.poll() is not None and not buffer:
                return
            ready, _, _ = select.select([self.process.stdout], [], [], 0.1)
            if not ready:
                continue
            chunk = os.read(self.process.stdout.fileno(), 8192)
            if not chunk:
                return
            buffer += chunk
            while b"\n" in buffer:
                line, buffer = buffer.split(b"\n", 1)
                if not line:
                    continue
                yield json.loads(line)

    def run(self, bridge: Bridge, reply_tools: bool | None, deadline: float) -> None:
        self.send({"id": 1, "method": "initialize", "params": {
            "clientInfo": {"name": "Offish", "title": "Offish", "version": "0"},
            "capabilities": {"experimentalApi": True},
        }})
        started = False
        for frame in self.frames(deadline):
            method = frame.get("method")
            if isinstance(method, str):
                self.methods.append(method)
            elif "id" in frame:
                self.methods.append(f"id:{frame.get('id')}:{'err' if 'error' in frame else 'ok'}")
            if frame.get("id") == 1 and "result" in frame and not started:
                self.send({"method": "initialized"})
                self.send({"id": 2, "method": "thread/start", "params": {
                    "model": "gpt-6.1-sol", "cwd": "/tmp", "ephemeral": True,
                    "sandbox": "read-only", "approvalPolicy": "never",
                    "dynamicTools": TOOLS,
                    "baseInstructions": "Use only the supplied tool results. Return the structured answer.",
                }})
                started = True
                continue
            if frame.get("id") == 2 and isinstance(frame.get("result"), dict):
                self.thread_id = frame["result"].get("thread", {}).get("id")
                self.send({"id": 3, "method": "turn/start", "params": {
                    "threadId": self.thread_id,
                    "input": [{"type": "text", "text": "Find the launch note and the follow-up it names.", "text_elements": []}],
                    "outputSchema": SCHEMA,
                }})
                continue
            if frame.get("id") == 3 and isinstance(frame.get("result"), dict):
                self.turn_id = frame["result"].get("turn", {}).get("id")
                continue
            if method == "item/tool/call" and frame.get("id") is not None:
                params = frame.get("params") or {}
                matched = (
                    params.get("threadId") == self.thread_id
                    and params.get("turnId") == self.turn_id
                    and params.get("tool") == "search_notes"
                    and len(bridge.bodies) == 1
                )
                if reply_tools is None:
                    if matched:
                        self.cancel_ready = True
                        bridge.quarantine = True
                        return
                    self.reject(frame)
                    continue
                self.answer_tool(frame, reply_tools)
                if bridge.max_accepts == 1 and self.tool_replies == 1:
                    quiet = time.monotonic() + 2
                    while time.monotonic() < quiet and len(bridge.bodies) == 1:
                        time.sleep(0.05)
                    return
                continue
            if frame.get("id") is not None and method:
                self.reject(frame)
                continue
            if method == "item/completed":
                item = frame.get("params", {}).get("item", {})
                if item.get("type") == "agentMessage" and item.get("phase") != "commentary":
                    self.answer = item.get("text")
            if method == "turn/completed":
                return

    def answer_tool(self, frame: dict, reply_tools: bool) -> None:
        params = frame.get("params") or {}
        same_turn = params.get("threadId") == self.thread_id and params.get("turnId") == self.turn_id
        if not reply_tools or not same_turn or params.get("tool") not in {"search_notes", "read_note"}:
            self.reject(frame)
            return
        text = f"{PATH_ALPHA}\n{LEAD}\n" if params.get("tool") == "search_notes" else f"{PATH_BETA}\n{FOLLOW}\n"
        self.send({"id": frame["id"], "result": {"success": True, "contentItems": [
            {"type": "inputText", "text": text},
        ]}})
        self.tool_replies += 1

    def reject(self, frame: dict) -> None:
        self.send({"id": frame["id"], "error": {"code": -32601, "message": "unsupported"}})
        self.rejected += 1


def codex_command(launcher: Path, socket_path: Path, accepts: int | None) -> list[str]:
    return sandbox(locate_binary(), launcher, socket_path, accepts, CODEX_PROGRAM)


def run_turn(launcher: Path, accepts: int | None, host_accepts: int, reply_tools: bool | None, keep: bool = False) -> tuple[Session, Bridge]:
    bridge = Bridge(host_accepts, scripted_replies())
    session = None
    try:
        bridge.start()
        command = codex_command(launcher, bridge.path, accepts)
        assert_contained(command)
        if "shell_tool" not in command:
            raise Failure("sandbox command is missing the shell disable")
        session = Session(command)
        session.run(bridge, reply_tools, time.monotonic() + DEADLINE)
        if bridge.error:
            raise Failure(f"bridge failed ({bridge.error})")
        if not keep:
            session.close()
        return session, bridge
    except Exception:
        if session:
            session.close()
        bridge.close()
        raise


def check_schema() -> None:
    binary = locate_binary()
    version = subprocess.run([str(binary), "--version"], capture_output=True, text=True, timeout=5)
    if version.stdout.strip() != "codex-cli 0.172.0":
        raise Failure("version probe did not report 0.172.0")
    with tempfile.TemporaryDirectory(prefix="offish-codex-schema-") as directory:
        result = subprocess.run(
            [str(binary), "app-server", "generate-json-schema", "--experimental", "--out", directory],
            capture_output=True, text=True, timeout=20,
        )
        if result.returncode != 0:
            raise Failure("schema generator failed")
        server = json.loads((Path(directory) / "ServerRequest.json").read_text())
        methods = [
            item["properties"]["method"]["enum"][0]
            for item in server["oneOf"]
            if "method" in item.get("properties", {})
        ]
        if "item/tool/call" not in methods:
            raise Failure("schema has no item/tool/call")
        params = json.loads((Path(directory) / "DynamicToolCallParams.json").read_text())
        if params["required"] != ["arguments", "callId", "threadId", "tool", "turnId"]:
            raise Failure("tool-call correlation fields differ")
        thread = json.loads((Path(directory) / "v2/ThreadStartParams.json").read_text())
        if "dynamicTools" not in thread["properties"]:
            raise Failure("schema has no dynamicTools")
        if "namespace" not in params["properties"]:
            raise Failure("schema has no optional namespace")
    print("PASS schema item/tool/call dynamicTools correlation", flush=True)


def post(path: Path, payload: bytes) -> bytes:
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    client.settimeout(2)
    try:
        client.connect(str(path))
        header = f"POST /v1/responses HTTP/1.1\r\nContent-Length: {len(payload)}\r\n\r\n".encode()
        client.sendall(header + payload)
        return client.recv(256)
    finally:
        client.close()


def check_limits() -> None:
    bridge = Bridge(1, [lambda _body: final_message("{}")])
    started = time.monotonic()
    try:
        bridge.start()
        oversized = b"{" + b"x" * (MAX_BODY + 8) + b"}"
        if b"413" not in post(bridge.path, oversized) or bridge.bodies or bridge.oversized != 1:
            raise Failure("oversized request was accepted")
        first = post(bridge.path, b"{}")
        second = post(bridge.path, b"{}")
        if b"200" not in first or len(bridge.bodies) != 1 or bridge.refused < 1 or b"429" not in second:
            raise Failure("request cap did not refuse the extra connection")
    finally:
        bridge.close()
    if time.monotonic() - started > DEADLINE:
        raise Failure("limit case exceeded the deadline")
    print("PASS request-count and size limits", flush=True)


def tool_frame(thread: str, turn: str) -> dict:
    return {
        "id": 8, "method": "item/tool/call",
        "params": {
            "threadId": thread, "turnId": turn, "tool": "search_notes",
            "callId": "x", "arguments": {},
        },
    }


def mismatched_reply_is_refused() -> None:
    started = time.monotonic()
    session = Session.__new__(Session)
    session.thread_id = "thread-a"
    session.turn_id = "turn-a"
    session.tool_replies = 0
    session.rejected = 0
    session.methods = []
    session.answer = None
    session._closed = False
    session.stderr_file = None
    session.stderr_path = None
    session.process = subprocess.Popen(["/bin/cat"], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        session.reject({"id": 9, "method": "account/chatgptAuthTokens/refresh", "params": {}})
        session.answer_tool(tool_frame("thread-b", "turn-a"), True)
        session.answer_tool(tool_frame("thread-a", "turn-b"), True)
        session.process.stdin.close()
        sent = session.process.stdout.read()
    finally:
        session.close()
    if session.tool_replies != 0 or session.rejected != 3 or LEAD.encode() in sent or FOLLOW.encode() in sent:
        raise Failure("mismatched tool call or account RPC was answered")
    if time.monotonic() - started > DEADLINE:
        raise Failure("rpc case exceeded the deadline")
    print("PASS mismatched thread, turn, and unauthorized RPC are refused", flush=True)


def pids_gone(pids: list[int]) -> bool:
    deadline = time.monotonic() + 2
    while time.monotonic() < deadline:
        if all(not Path(f"/proc/{pid}").exists() for pid in pids):
            return True
        time.sleep(0.05)
    return False


PROBE = r"""
#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(int argc, char **argv) {
    const char *home = getenv("HOME");
    if (argc != 3 || !home || strcmp(home, "/tmp") != 0) return 1;
    if (getenv("OFFISH_HOST_CANARY") || getenv("DBUS_SESSION_BUS_ADDRESS")) return 1;
    if (access("/bin/sh", F_OK) == 0 || access("/usr/bin/sh", F_OK) == 0) return 8;
    if (open(argv[1], O_RDONLY) != -1 || open(argv[1], O_WRONLY) != -1) return 2;
    if (open("/app/codex", O_WRONLY) != -1) return 4;
    int scratch = open("/tmp/codex/check", O_WRONLY | O_CREAT, 0600);
    if (scratch == -1) return 6;
    close(scratch);
    struct sockaddr_in host = {0};
    host.sin_family = AF_INET;
    host.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    host.sin_port = htons(atoi(argv[2]));
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0 || connect(fd, (struct sockaddr *)&host, sizeof(host)) != -1 || errno != ECONNREFUSED) return 7;
    puts("isolated");
    return 0;
}
"""


def check_containment(directory: Path) -> None:
    started = time.monotonic()
    canary = directory / "private.md"
    canary.write_text(CANARY)
    source = directory / "probe.c"
    executable = directory / "probe"
    source.write_text(PROBE)
    compiled = subprocess.run(
        ["cc", "-static", str(source), "-o", str(executable)],
        capture_output=True, text=True, timeout=30,
    )
    if compiled.returncode != 0:
        raise Failure("containment probe did not compile")
    host = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    host.bind(("127.0.0.1", 0))
    host.listen(1)
    port = host.getsockname()[1]
    saved = os.environ.get(HOST_CANARY)
    os.environ[HOST_CANARY] = CANARY
    command = sandbox(executable, None, None, None, [str(canary), str(port)])
    assert_contained(command)
    session = None
    try:
        session = Session(command)
        if host_env_visible(session.process.pid):
            raise Failure("host environment entered the sandbox")
        assert session.process.stdout is not None
        output = b""
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline and b"\n" not in output:
            ready, _, _ = select.select([session.process.stdout], [], [], 0.1)
            if ready:
                output += os.read(session.process.stdout.fileno(), 64)
            elif session.process.poll() is not None:
                break
        status = session.process.wait(timeout=2)
    finally:
        host.close()
        if saved is None:
            os.environ.pop(HOST_CANARY, None)
        else:
            os.environ[HOST_CANARY] = saved
        if session:
            session.close()
    if status != 0 or output != b"isolated\n":
        raise Failure(f"containment probe denied nothing (status {status})")
    if canary.read_text() != CANARY:
        raise Failure("host sentinel changed")
    if time.monotonic() - started > DEADLINE:
        raise Failure("containment case exceeded the deadline")
    print("PASS containment sentinel and host environment", flush=True)


def case_deadline(started: float) -> None:
    if time.monotonic() - started > DEADLINE:
        raise Failure("case exceeded the deadline")


def main() -> None:
    locate_binary()
    bridges: list[Bridge] = []
    with tempfile.TemporaryDirectory(prefix="offish-p313b1-bin-") as directory:
        root = Path(directory)
        production = root / "production-launcher"
        sequential = root / "sequential-launcher"
        try:
            compile_launcher(PRODUCTION_LAUNCHER, production)
            compile_launcher(FIXTURE_LAUNCHER, sequential)
            check_schema()
            check_limits()
            mismatched_reply_is_refused()
            check_containment(root)

            started = time.monotonic()
            one, one_bridge = run_turn(production, None, 1, True)
            bridges.append(one_bridge)
            if "item/tool/call" not in one.methods or len(one_bridge.bodies) != 1 or one.tool_replies != 1:
                raise Failure(
                    f"one-connection requests={len(one_bridge.bodies)} tools={one.tool_replies} "
                    f"methods={one.methods[:12]}"
                )
            if one.answer == SUMMARY or FOLLOW.encode() in b"".join(one_bridge.bodies):
                raise Failure("continuation crossed the one-connection boundary")
            case_deadline(started)
            print(f"PASS one-request boundary requests={len(one_bridge.bodies)} toolReplies={one.tool_replies}", flush=True)

            started = time.monotonic()
            _host, host_bridge = run_turn(sequential, 3, 1, True)
            bridges.append(host_bridge)
            if len(host_bridge.bodies) != 1:
                raise Failure("host one-accept layer did not stop a sequential launcher")
            case_deadline(started)
            print(f"PASS host relay one-accept requests={len(host_bridge.bodies)}", flush=True)

            started = time.monotonic()
            done, done_bridge = run_turn(sequential, 3, 3, True)
            bridges.append(done_bridge)
            bodies = done_bridge.bodies
            if len(bodies) != 3:
                raise Failure(f"continuation request count was {len(bodies)}")
            if LEAD.encode() not in bodies[1] or FOLLOW.encode() not in bodies[2]:
                raise Failure("later Responses request missed the prior tool result")
            if PATH_ALPHA.encode() not in bodies[2] or PATH_BETA.encode() not in bodies[2]:
                raise Failure("final request missed a synthetic source path")
            try:
                parsed = json.loads(done.answer or "")
            except json.JSONDecodeError:
                parsed = None
            if parsed != {"summary": SUMMARY, "sources": [PATH_ALPHA, PATH_BETA]}:
                raise Failure("structured final answer did not cite both synthetic sources")
            if done.tool_replies != 2:
                raise Failure("tool reply count mismatch")
            case_deadline(started)
            print(f"PASS tool continuation requests={len(bodies)} toolReplies={done.tool_replies}", flush=True)

            started = time.monotonic()
            cancel, cancel_bridge = run_turn(sequential, 3, 3, None, keep=True)
            bridges.append(cancel_bridge)
            try:
                if not cancel.cancel_ready or len(cancel_bridge.bodies) != 1 or cancel.tool_replies != 0:
                    raise Failure("cancellation did not stop on the first matching tool call")
                pids = [cancel.process.pid, *descendants(cancel.process.pid)]
                if len(pids) < 2:
                    raise Failure("launcher or app-server was not running")
                cancel.close()
                if not pids_gone(pids):
                    raise Failure("sandbox processes survived cancellation")
                late = post(cancel_bridge.path, b"{}")
                if b"409" not in late or cancel_bridge.late_refused < 1 or len(cancel_bridge.bodies) != 1:
                    raise Failure("late traffic was not rejected")
            finally:
                cancel.close()
            case_deadline(started)
            print("PASS cancellation requests=1 processesReaped=1 lateRejected=1", flush=True)
            print(
                "RESULT schema=pass continuation=pass one-request=pass containment=pass cancellation=pass "
                "responsesRequests=3 minimumChange=sequential-accept-on-launcher-and-relay",
                flush=True,
            )
        finally:
            for bridge in bridges:
                bridge.close()


if __name__ == "__main__":
    try:
        main()
    except Failure as error:
        print(f"FAIL {error}", flush=True)
        raise SystemExit(1) from error
