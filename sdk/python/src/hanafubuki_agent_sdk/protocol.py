"""The frames, and the payloads this SDK names.

The protocol is JSON-RPC 2.0 with one object a line, declared once in
``hanafubuki-agent-app-server-protocol``. What is restated here is only what a
caller of the SDK touches; anything else is reachable through
``Agent.call``, so an older SDK keeps working against a newer Agent.
"""

from __future__ import annotations

from dataclasses import dataclass, field
from typing import Any, Dict, List, Optional, TypedDict


@dataclass
class ServerInfo:
    """What the far side says it is."""

    name: str
    version: str


@dataclass
class AgentEvent:
    """One event of a session, as ``session.event`` carries it.

    ``kind["type"]`` is the Rust enum's discriminant, so a reader switches on
    it and skips what it does not know: a new one may appear in any release.
    """

    session_id: int
    sequence: int
    kind: Dict[str, Any]
    turn_id: Optional[str] = None

    @classmethod
    def from_wire(cls, payload: Dict[str, Any]) -> "AgentEvent":
        return cls(
            session_id=int(payload.get("sessionId", 0)),
            sequence=int(payload.get("sequence", 0)),
            kind=payload.get("kind") or {},
            turn_id=payload.get("turnId"),
        )

    @property
    def type(self) -> str:
        return str(self.kind.get("type", ""))

    def is_terminal(self) -> bool:
        return self.type in ("turn_completed", "turn_cancelled", "turn_failed")


@dataclass
class Turn:
    """What a buffered turn came to."""

    final_response: str
    events: List[AgentEvent] = field(default_factory=list)
    usage: Optional[Dict[str, Any]] = None


class ActionId(TypedDict):
    owner: str
    localId: str


class _ActionDescriptor(TypedDict):
    id: ActionId
    title: str
    input: str
    placements: List[str]


class ActionDescriptor(_ActionDescriptor, total=False):
    statusField: str
    statusPages: List[ReportPage]


class ActionCatalog(TypedDict):
    revision: int
    actions: List[ActionDescriptor]


class _ReportText(TypedDict):
    text: str


class ReportRow(_ReportText, total=False):
    label: str


class ReportPage(TypedDict):
    title: str
    rows: List[ReportRow]


class ExtensionReport(TypedDict):
    title: str
    pages: List[ReportPage]
