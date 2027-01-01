"""Threaded loopback HTTP/SSE server for Hanafubuki Agent v2 Python extensions."""

from __future__ import annotations

import hmac
import json
import socketserver
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any, Callable
from urllib.parse import urlsplit

from .client import HostClient

PROTOCOL_VERSION = "hanafubuki-agent-ext/2"


class LoopbackThreadingHTTPServer(ThreadingHTTPServer):
    """ThreadingHTTPServer that skips `socket.getfqdn()` during bind.

    Avoids multi-second mDNS stalls on macOS when binding `127.0.0.1`.
    """

    daemon_threads = True

    def server_bind(self) -> None:
        socketserver.TCPServer.server_bind(self)
        host, port = self.server_address[:2]
        self.server_name = str(host)
        self.server_port = int(port)


class ToolContext:
    """Context passed to `@app.tool` handlers, including SSE progress streaming."""

    def __init__(
        self,
        host: HostClient,
        call: dict[str, Any],
        emit_progress: Callable[[str, float | None], None],
    ) -> None:
        self.host = host
        self.call = call
        self._emit_progress = emit_progress

    def progress(self, message: str, percent: float | None = None) -> None:
        self._emit_progress(message, percent)


def _normalize_tool_result(value: Any) -> dict[str, Any]:
    if value is None:
        return {"text": ""}
    if isinstance(value, str):
        return {"text": value}
    if isinstance(value, dict) and any(
        key in value for key in ("text", "structured", "images", "display", "contextFragment")
    ):
        return value
    return {"structured": value}


class ExtensionApp:
    """Decorator-based HTTP/SSE runtime for v2 Agent extensions."""

    def __init__(
        self,
        host: HostClient | None = None,
        *,
        require_auth: bool | None = None,
    ) -> None:
        self.host = host or HostClient.from_env()
        self.require_auth = bool(self.host.token) if require_auth is None else require_auth
        self._tools: dict[str, tuple[dict[str, Any], Callable[..., Any]]] = {}
        self._actions: dict[str, tuple[dict[str, Any], Callable[..., Any]]] = {}
        self._context_sections: dict[str, tuple[dict[str, Any], Callable[..., Any]]] = {}
        self._prompt: tuple[str, Callable[..., Any]] | None = None
        self._before_tool: Callable[..., Any] | None = None
        self._after_tool: Callable[..., Any] | None = None
        self._continuation: Callable[..., Any] | None = None
        self._on_start: list[Callable[[HostClient], None]] = []
        self._on_stop: list[Callable[[HostClient], None]] = []

    def tool(
        self,
        name: str,
        description: str,
        input_schema: dict[str, Any] | None = None,
        *,
        timeout_secs: int | None = None,
        effect: str | None = None,
        execution_class: str | None = None,
        risk_class: str | None = None,
        display_fields: list[str] | None = None,
        group: str | None = None,
    ) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
        spec: dict[str, Any] = {
            "name": name,
            "description": description,
            "inputSchema": input_schema or {"type": "object", "properties": {}},
        }
        if timeout_secs is not None:
            spec["timeoutSecs"] = timeout_secs
        if effect is not None:
            spec["effect"] = effect
        if execution_class is not None:
            spec["executionClass"] = execution_class
        if risk_class is not None:
            spec["riskClass"] = risk_class
        if display_fields is not None:
            spec["displayFields"] = display_fields
        if group is not None:
            spec["group"] = group

        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self._tools[name] = (spec, fn)
            return fn

        return decorator

    def action(
        self,
        id: str,
        title: str,
        *,
        input: str | None = None,
        placements: list[str] | None = None,
    ) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
        spec: dict[str, Any] = {"id": id, "title": title}
        if input is not None:
            spec["input"] = input
        if placements is not None:
            spec["placements"] = placements

        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self._actions[id] = (spec, fn)
            return fn

        return decorator

    def context_section(
        self,
        kind: str,
        *,
        slot: str | None = None,
    ) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
        spec: dict[str, Any] = {"kind": kind}
        if slot is not None:
            spec["slot"] = slot

        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self._context_sections[kind] = (spec, fn)
            return fn

        return decorator

    def prompt(self, *, slot: str = "capabilities") -> Callable[[Callable[..., Any]], Callable[..., Any]]:
        def decorator(fn: Callable[..., Any]) -> Callable[..., Any]:
            self._prompt = (slot, fn)
            return fn

        return decorator

    def before_tool_use(self, fn: Callable[..., Any]) -> Callable[..., Any]:
        self._before_tool = fn
        return fn

    def after_tool_use(self, fn: Callable[..., Any]) -> Callable[..., Any]:
        self._after_tool = fn
        return fn

    def continuation(self, fn: Callable[..., Any]) -> Callable[..., Any]:
        self._continuation = fn
        return fn

    def on_start(self, fn: Callable[[HostClient], None]) -> Callable[[HostClient], None]:
        self._on_start.append(fn)
        return fn

    def on_stop(self, fn: Callable[[HostClient], None]) -> Callable[[HostClient], None]:
        self._on_stop.append(fn)
        return fn

    def build_snapshot(self) -> dict[str, Any]:
        snapshot: dict[str, Any] = {
            "tools": [spec for spec, _ in self._tools.values()],
            "contextSections": [spec for spec, _ in self._context_sections.values()],
            "actions": [spec for spec, _ in self._actions.values()],
        }
        if self._prompt is not None:
            snapshot["prompt"] = {"slot": self._prompt[0]}
        if any((self._before_tool, self._after_tool, self._continuation)):
            snapshot["hooks"] = {
                "beforeToolUse": self._before_tool is not None,
                "afterToolUse": self._after_tool is not None,
                "continuation": self._continuation is not None,
            }
        return snapshot

    def sync_contributions(self) -> None:
        if self.host.host_url:
            self.host.set_contributions(self.build_snapshot())

    def create_server(self, port: int | None = None) -> LoopbackThreadingHTTPServer:
        app = self
        bind_port = self.host.port if port is None else port

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, fmt: str, *args: object) -> None:
                pass

            def _authorized(self) -> bool:
                if not app.require_auth or not app.host.token:
                    return True
                auth = self.headers.get("Authorization", "")
                if not auth.startswith("Bearer "):
                    return False
                return hmac.compare_digest(auth[7:], app.host.token)

            def _send_json(self, status: int, body: Any) -> None:
                raw = json.dumps(body, ensure_ascii=False).encode("utf-8")
                self.send_response(status)
                self.send_header("Content-Type", "application/json; charset=utf-8")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def _read_json(self) -> dict[str, Any]:
                length = int(self.headers.get("Content-Length", "0") or "0")
                if length <= 0:
                    return {}
                raw = self.rfile.read(length).decode("utf-8")
                parsed = json.loads(raw)
                return parsed if isinstance(parsed, dict) else {}

            def do_GET(self) -> None:
                if not self._authorized():
                    self._send_json(401, {"error": "unauthorized"})
                    return
                path = urlsplit(self.path).path
                if path == "/health":
                    self._send_json(200, {"ok": True, "protocol": PROTOCOL_VERSION})
                else:
                    self._send_json(404, {"error": "not found"})

            def do_POST(self) -> None:
                if not self._authorized():
                    self._send_json(401, {"error": "unauthorized"})
                    return
                path = urlsplit(self.path).path
                try:
                    payload = self._read_json()
                except json.JSONDecodeError as err:
                    self._send_json(400, {"error": f"invalid JSON: {err}"})
                    return

                try:
                    if path == "/v2/tool/invoke":
                        self._handle_tool(payload)
                        return
                    if path == "/v2/action/invoke":
                        entry = app._actions.get(str(payload.get("id", "")))
                        if entry is None:
                            self._send_json(404, {"error": f"unknown action: {payload.get('id')}"})
                            return
                        result = entry[1](payload, app.host)
                        self._send_json(200, result)
                        return
                    if path == "/v2/context":
                        entry = app._context_sections.get(str(payload.get("kind", "")))
                        text = entry[1](payload, app.host) if entry is not None else None
                        self._send_json(200, {"text": text})
                        return
                    if path == "/v2/prompt":
                        text = app._prompt[1](payload, app.host) if app._prompt is not None else None
                        self._send_json(200, {"text": text})
                        return
                    if path == "/v2/hook/before-tool":
                        out = app._before_tool(payload, app.host) if app._before_tool else None
                        self._send_json(200, out)
                        return
                    if path == "/v2/hook/after-tool":
                        out = app._after_tool(payload, app.host) if app._after_tool else None
                        self._send_json(200, out)
                        return
                    if path == "/v2/hook/continuation":
                        out = app._continuation(payload, app.host) if app._continuation else None
                        self._send_json(200, out)
                        return
                    if path == "/v2/shutdown":
                        self._send_json(200, {"ok": True})
                        for callback in app._on_stop:
                            try:
                                callback(app.host)
                            except Exception:
                                pass
                        threading.Thread(target=self.server.shutdown, daemon=True).start()
                        return
                    self._send_json(404, {"error": "not found"})
                except Exception as err:
                    self._send_json(500, {"error": str(err)})

            def _handle_tool(self, payload: dict[str, Any]) -> None:
                entry = app._tools.get(str(payload.get("name", "")))
                if entry is None:
                    self._send_json(404, {"error": f"unknown tool: {payload.get('name')}"})
                    return
                accepts_sse = "text/event-stream" in self.headers.get("Accept", "")
                streaming = False

                def write_sse(event: str, data: dict[str, Any]) -> None:
                    frame = f"event: {event}\ndata: {json.dumps(data, ensure_ascii=False)}\n\n"
                    self.wfile.write(frame.encode("utf-8"))
                    self.wfile.flush()

                def emit_progress(message: str, percent: float | None) -> None:
                    nonlocal streaming
                    if not accepts_sse:
                        return
                    if not streaming:
                        streaming = True
                        self.send_response(200)
                        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
                        self.send_header("Cache-Control", "no-cache")
                        self.send_header("Connection", "close")
                        self.end_headers()
                    frame: dict[str, Any] = {"text": str(message)}
                    if percent is not None:
                        frame["percent"] = percent
                    write_sse("progress", frame)

                ctx = ToolContext(app.host, payload.get("call") or {}, emit_progress)
                try:
                    raw = entry[1](payload.get("arguments") or {}, ctx)
                    normalized = _normalize_tool_result(raw)
                    if streaming:
                        write_sse("result", normalized)
                    else:
                        self._send_json(200, normalized)
                except Exception as err:
                    if streaming:
                        write_sse("error", {"error": str(err)})
                    else:
                        self._send_json(500, {"error": str(err)})

        return LoopbackThreadingHTTPServer(("127.0.0.1", bind_port), Handler)

    def run(self, port: int | None = None, *, register: bool = True) -> None:
        server = self.create_server(port=port)
        if register and self.host.host_url:
            self.sync_contributions()
        for callback in self._on_start:
            callback(self.host)
        try:
            server.serve_forever()
        finally:
            server.server_close()
