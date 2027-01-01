"""hello-python-http: a hanafubuki-agent v2 Python HTTP extension."""

from __future__ import annotations

import json
import os
import threading
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ["HANAFUBUKI_AGENT_EXT_PORT"])
HOST_URL = os.environ["HANAFUBUKI_AGENT_HOST_URL"]
TOKEN = os.environ["HANAFUBUKI_AGENT_HOST_TOKEN"]


def host_request(method: str, path: str, payload: dict) -> dict:
    req = urllib.request.Request(
        HOST_URL + path,
        data=json.dumps(payload).encode("utf-8"),
        headers={
            "Authorization": "Bearer " + TOKEN,
            "Content-Type": "application/json",
        },
        method=method,
    )
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read().decode("utf-8"))


def register() -> None:
    host_request(
        "PUT",
        "/v1/contributions",
        {
            "tools": [
                {
                    "name": "count_words",
                    "description": "Counts whitespace-separated words in a text.",
                    "inputSchema": {
                        "type": "object",
                        "properties": {"text": {"type": "string"}},
                        "required": ["text"],
                    },
                    "effect": "readOnly",
                    "executionClass": "concurrentRead",
                    "riskClass": "low",
                }
            ],
            "actions": [
                {
                    "id": "status",
                    "title": "hello-python-http status",
                    "input": "none",
                    "placements": ["slash", "sidebar"],
                }
            ],
        },
    )


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt: str, *args: object) -> None:
        pass

    def send_json(self, code: int, body: dict) -> None:
        encoded = json.dumps(body).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(encoded)))
        self.end_headers()
        self.wfile.write(encoded)

    def do_GET(self) -> None:
        if self.path == "/health":
            self.send_json(200, {"ok": True, "protocol": "hanafubuki-agent-ext/2"})
        else:
            self.send_json(404, {"error": "not found"})

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length > 0 else b"{}"
        data = json.loads(raw.decode("utf-8"))
        if self.path == "/v2/tool/invoke":
            settings = host_request("POST", "/v1/rpc", {"method": "settings.get", "params": {}}).get(
                "result", {}
            )
            unit = settings.get("unit", "words")
            text = data.get("arguments", {}).get("text", "")
            count = len(str(text).split())
            self.send_json(
                200,
                {
                    "structured": {unit: count},
                    "display": {
                        "summary": f"{count} {unit}",
                        "blocks": [{"type": "fields", "rows": [{"label": unit, "text": str(count)}]}],
                    },
                },
            )
        elif self.path == "/v2/action/invoke":
            info = host_request("POST", "/v1/rpc", {"method": "host.info", "params": {}}).get(
                "result", {}
            )
            self.send_json(
                200,
                {
                    "kind": "view",
                    "title": "hello-python-http",
                    "pages": [
                        {
                            "title": "Runtime",
                            "blocks": [
                                {
                                    "type": "fields",
                                    "rows": [
                                        {"label": "Owner", "text": str(info.get("owner", "hello-python-http"))},
                                        {"label": "Data Dir", "text": str(info.get("dataDir", ""))},
                                    ],
                                }
                            ],
                        }
                    ],
                },
            )
        elif self.path == "/v2/shutdown":
            self.send_json(200, {"ok": True})
            threading.Thread(target=self.server.shutdown, daemon=True).start()
        else:
            self.send_json(404, {"error": "not found"})


if __name__ == "__main__":
    server = ThreadingHTTPServer(("127.0.0.1", PORT), Handler)
    register()
    print(f"[hello-python-http] listening on 127.0.0.1:{PORT}", flush=True)
    server.serve_forever()
