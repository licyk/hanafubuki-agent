"""Build with python -m pykardia.guest.export process plugin.py Plugin package/summary.pyz."""
from dataclasses import dataclass

from pykardia.guest import Error, Guest, Host, JsonValue, Meta, Request


@dataclass
class Settings:
    pass


class Plugin(Guest[Settings]):
    Config = Settings

    @staticmethod
    def meta() -> Meta:
        return Meta.plugin("workspace-summary").provide("plugin")

    @classmethod
    def apply(cls, host: Host, config: Settings, imports: dict):
        host.provide("plugin", {})
        return cls()

    def call(self, host: Host, request: Request) -> JsonValue:
        if request.method != "userAction" or request.args.get("id") != "summary":
            return super().call(host, request)
        workspace = host.view("workspace")
        if not isinstance(workspace, dict) or workspace.get("access") not in ("read", "write"):
            raise Error("Workspace read permission is required")
        pages = []
        for root in workspace["roots"]:
            listing = host.invoke("agent", "workspace.list", {"path": root, "depth": 1})
            rows = [{"label": item["kind"], "text": item["path"]} for item in listing["entries"]]
            if listing["truncated"]:
                rows.append({"text": "The directory listing was truncated."})
            pages.append({"title": root, "rows": rows})
        return {"title": "Workspace summary", "pages": pages}
