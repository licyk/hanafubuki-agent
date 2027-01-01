"""Unit tests for the zero-dependency Python v2 extension SDK."""

from __future__ import annotations

import json
import threading
import unittest
import urllib.request
from http.server import BaseHTTPRequestHandler

from hanafubuki_agent_ext import (
    ExtensionApp,
    HostClient,
    LoopbackThreadingHTTPServer,
    PROTOCOL_VERSION,
    outcomes,
)


class MockBridge:
    def __init__(self, token: str) -> None:
        self.token = token
        self.contributions: list[dict] = []
        self.statuses: list[dict] = []
        self.rpcs: list[dict] = []
        bridge = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, fmt: str, *args: object) -> None:
                pass

            def _send(self, code: int, body: dict) -> None:
                raw = json.dumps(body).encode("utf-8")
                self.send_response(code)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            def _read(self) -> dict:
                n = int(self.headers.get("Content-Length", "0") or "0")
                return json.loads(self.rfile.read(n).decode("utf-8")) if n > 0 else {}

            def do_PUT(self) -> None:
                if self.headers.get("Authorization") != f"Bearer {bridge.token}":
                    self._send(401, {"error": "unauthorized"})
                    return
                if self.path == "/v1/contributions":
                    bridge.contributions.append(self._read())
                    self._send(200, {"ok": True})
                    return
                self._send(404, {"error": "not found"})

            def do_POST(self) -> None:
                if self.headers.get("Authorization") != f"Bearer {bridge.token}":
                    self._send(401, {"error": "unauthorized"})
                    return
                body = self._read()
                if self.path == "/v1/status/update":
                    bridge.statuses.append(body)
                    self._send(200, {"ok": True})
                    return
                if self.path == "/v1/rpc":
                    bridge.rpcs.append(body)
                    self._send(200, {"ok": True, "result": {"unit": "tokens"}})
                    return
                self._send(404, {"error": "not found"})

        self.server = LoopbackThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.server.server_port}"

    def close(self) -> None:
        self.server.shutdown()
        self.server.server_close()


class ExtensionSdkTest(unittest.TestCase):
    def test_contributions_sse_progress_and_action(self) -> None:
        token = "py-test-token"
        bridge = MockBridge(token)
        host = HostClient(bridge.url, token)
        app = ExtensionApp(host=host)

        @app.tool(
            "count_words",
            "Counts words with progress.",
            effect="readOnly",
            execution_class="concurrentRead",
            risk_class="low",
        )
        def count_words(args, ctx):
            ctx.progress("counting...")
            unit = ctx.host.settings_get().get("unit", "words")
            n = len(str(args.get("text", "")).split())
            return {"structured": {unit: n}, "display": {"summary": f"{n} {unit}"}}

        @app.action("ping", "Ping", placements=["slash"])
        def ping(_req, _host):
            return outcomes.notify("pong", level="success")

        server = app.create_server(port=0)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            app.sync_contributions()
            self.assertEqual(len(bridge.contributions), 1)
            self.assertEqual(bridge.contributions[0]["tools"][0]["name"], "count_words")

            opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
            base = f"http://127.0.0.1:{server.server_port}"

            health_req = urllib.request.Request(
                f"{base}/health", headers={"Authorization": f"Bearer {token}"}
            )
            with opener.open(health_req, timeout=5) as resp:
                self.assertEqual(json.loads(resp.read()), {"ok": True, "protocol": PROTOCOL_VERSION})

            tool_req = urllib.request.Request(
                f"{base}/v2/tool/invoke",
                data=json.dumps({"name": "count_words", "arguments": {"text": "one two three"}}).encode(),
                headers={
                    "Authorization": f"Bearer {token}",
                    "Content-Type": "application/json",
                    "Accept": "text/event-stream, application/json",
                },
                method="POST",
            )
            with opener.open(tool_req, timeout=5) as resp:
                self.assertIn("text/event-stream", resp.headers.get("Content-Type", ""))
                body = resp.read().decode("utf-8")
                self.assertIn("event: progress", body)
                self.assertIn("counting...", body)
                self.assertIn("event: result", body)
                self.assertIn('"tokens": 3', body)

            action_req = urllib.request.Request(
                f"{base}/v2/action/invoke",
                data=json.dumps({"id": "ping"}).encode(),
                headers={
                    "Authorization": f"Bearer {token}",
                    "Content-Type": "application/json",
                },
                method="POST",
            )
            with opener.open(action_req, timeout=5) as resp:
                self.assertEqual(
                    json.loads(resp.read()),
                    {"kind": "notify", "level": "success", "message": "pong"},
                )

            host.update_status("sync", text="ok", tone="success")
            self.assertEqual(len(bridge.statuses), 1)
        finally:
            server.shutdown()
            server.server_close()
            bridge.close()


if __name__ == "__main__":
    unittest.main()
