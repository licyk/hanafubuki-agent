"""Host Bridge HTTP client for v2 extensions (`$HANAFUBUKI_AGENT_HOST_URL`)."""

from __future__ import annotations

import json
import os
import urllib.error
import urllib.request
from typing import Any, Mapping


class HostBridgeError(RuntimeError):
    """Raised when a Host Bridge request fails or returns an error payload."""

    def __init__(self, message: str, status: int | None = None) -> None:
        super().__init__(message)
        self.status = status


class HostClient:
    """Thin stdlib client for the Agent Host Bridge loopback API."""

    def __init__(
        self,
        host_url: str,
        token: str,
        *,
        port: int = 0,
        plugin_id: str = "",
        data_dir: str = "",
        root_dir: str = "",
        timeout: float = 15.0,
    ) -> None:
        self.host_url = host_url.rstrip("/")
        self.token = token
        self.port = port
        self.plugin_id = plugin_id
        self.data_dir = data_dir
        self.root_dir = root_dir
        self.timeout = timeout
        # Bypass environment HTTP proxies for local loopback requests.
        self._opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    @classmethod
    def from_env(cls, env: Mapping[str, str] | None = None) -> "HostClient":
        source = env if env is not None else os.environ
        return cls(
            host_url=source.get("HANAFUBUKI_AGENT_HOST_URL", ""),
            token=source.get("HANAFUBUKI_AGENT_HOST_TOKEN", ""),
            port=int(source.get("HANAFUBUKI_AGENT_EXT_PORT", "0") or "0"),
            plugin_id=source.get("HANAFUBUKI_AGENT_EXT_ID", ""),
            data_dir=source.get("PLUGIN_DATA", ""),
            root_dir=source.get("PLUGIN_ROOT", ""),
        )

    def request(self, method: str, path: str, body: Any = None) -> Any:
        if not self.host_url:
            raise HostBridgeError("HANAFUBUKI_AGENT_HOST_URL is not configured")
        data: bytes | None = None
        headers = {"Authorization": f"Bearer {self.token}"}
        if body is not None:
            data = json.dumps(body, ensure_ascii=False).encode("utf-8")
            headers["Content-Type"] = "application/json"
        req = urllib.request.Request(
            f"{self.host_url}{path}",
            data=data,
            headers=headers,
            method=method.upper(),
        )
        try:
            with self._opener.open(req, timeout=self.timeout) as resp:
                raw = resp.read().decode("utf-8")
                return json.loads(raw) if raw.strip() else None
        except urllib.error.HTTPError as err:
            raw = err.read().decode("utf-8", errors="replace")
            try:
                parsed = json.loads(raw)
                msg = parsed.get("error") if isinstance(parsed, dict) else None
            except json.JSONDecodeError:
                msg = None
            raise HostBridgeError(msg or f"Host Bridge HTTP {err.code}: {raw.strip()}", err.code) from err
        except urllib.error.URLError as err:
            raise HostBridgeError(f"Host Bridge connection failed: {err.reason}") from err

    def health(self) -> dict[str, Any]:
        return self.request("GET", "/v1/health") or {}

    def set_contributions(self, snapshot: dict[str, Any]) -> dict[str, Any]:
        return self.request("PUT", "/v1/contributions", snapshot) or {}

    def update_status(
        self,
        widget_id: str,
        *,
        text: str | None = None,
        label: str | None = None,
        tone: str | None = None,
        tooltip: str | None = None,
        remove: bool = False,
    ) -> dict[str, Any]:
        payload: dict[str, Any] = {"id": widget_id, "remove": remove}
        if text is not None:
            payload["text"] = text
        if label is not None:
            payload["label"] = label
        if tone is not None:
            payload["tone"] = tone
        if tooltip is not None:
            payload["tooltip"] = tooltip
        return self.request("POST", "/v1/status/update", payload) or {}

    def notify(self, message: str, *, level: str = "info") -> dict[str, Any]:
        return self.request("POST", "/v1/ui/notify", {"level": level, "message": message}) or {}

    def rpc(self, method: str, params: dict[str, Any] | None = None) -> Any:
        res = self.request("POST", "/v1/rpc", {"method": method, "params": params or {}})
        if isinstance(res, dict) and res.get("ok") is False:
            raise HostBridgeError(str(res.get("error") or f"RPC {method} failed"))
        return res.get("result") if isinstance(res, dict) else res

    def settings_get(self) -> dict[str, Any]:
        result = self.rpc("settings.get", {})
        return result if isinstance(result, dict) else {}

    def host_info(self) -> dict[str, Any]:
        result = self.rpc("host.info", {})
        return result if isinstance(result, dict) else {}
