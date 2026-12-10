"""One conversation: a prompt in, a turn's events out.

A turn is started with ``session/prompt`` and finishes with an event:
``turn_completed``, ``turn_cancelled`` or ``turn_failed``. :meth:`Session.run`
buffers the whole thing; :meth:`Session.run_streamed` yields each event as it
arrives, which is what an interface shows.
"""

from __future__ import annotations

import queue
import threading
from typing import Any, Dict, Generator, Optional

from hanafubuki_agent_sdk.protocol import AgentEvent, Turn

_END = object()


class Session:
    """One conversation of one Agent."""

    def __init__(self, agent: Any, session_id: int) -> None:
        self._agent = agent
        self.id = session_id
        self._through = 0

    def implement_plan(
        self, generation: int, revision: int, message_id: int, *, fresh: bool = False
    ) -> Dict[str, Any]:
        """Start implementing the committed proposal and return the target session and turn."""
        return self._agent.call(
            "session/implement-plan",
            {
                "sessionId": self.id,
                "generation": generation,
                "revision": revision,
                "messageId": message_id,
                "target": "fresh" if fresh else "current",
            },
        )

    def run(self, text: str, timeout: float = 1800.0) -> Turn:
        """Sends ``text`` and waits for the turn to finish."""
        events = list(self.run_streamed(text, timeout=timeout))
        final_response = "".join(
            str(event.kind.get("delta", ""))
            for event in events
            if event.type == "assistant_text_delta"
        )
        usage = None
        for event in events:
            if event.type == "history_committed" and event.kind.get("usage"):
                usage = event.kind["usage"]
        return Turn(final_response=final_response, events=events, usage=usage)

    def run_streamed(
        self, text: str, timeout: float = 1800.0
    ) -> Generator[AgentEvent, None, None]:
        """Sends ``text`` and yields each event until the turn ends.

        The generator finishes on ``turn_completed``, ``turn_cancelled`` or
        ``turn_failed`` — the same three that end ``exec --json``'s stream —
        so a caller's loop finishes exactly when the work does.
        """
        arrived: "queue.Queue[Any]" = queue.Queue()
        failure: Dict[str, str] = {}

        def listen(frame: Dict[str, Any]) -> None:
            if frame.get("method") != "session.event":
                return
            payload = (frame.get("params") or {}).get("event")
            if not payload:
                return
            event = AgentEvent.from_wire(payload)
            if event.session_id != self.id:
                return
            if event.sequence and event.sequence <= self._through:
                # Already handed on: a resume answer replays what was missed,
                # and an event the caller has seen must not appear twice.
                return
            self._through = event.sequence
            arrived.put(event)
            if event.is_terminal():
                arrived.put(_END)

        unsubscribe = self._agent.on_event(listen)
        try:
            self._agent.call(
                "session/prompt",
                {
                    "sessionId": self.id,
                    "contentBlocks": [{"type": "text", "text": text}],
                },
            )
            while True:
                try:
                    item = arrived.get(timeout=timeout)
                except queue.Empty:
                    raise TimeoutError(f"the turn did not move within {timeout}s")
                if item is _END:
                    # A turn that ended badly raises here, as the TypeScript
                    # client does: a caller that only iterates would otherwise
                    # see a stream end and never learn why.
                    if failure:
                        raise RuntimeError(failure["message"])
                    return
                event: AgentEvent = item
                if event.type in ("turn_cancelled", "turn_failed"):
                    failure["message"] = str(
                        event.kind.get("message") or f"the turn ended: {event.type}"
                    )
                yield event
        finally:
            unsubscribe()

    def cancel(self) -> None:
        """Stops the turn that is running."""
        self._agent.call("session/cancel", {"sessionId": self.id})

    def snapshot(self) -> Dict[str, Any]:
        """The session as the Agent has it now, its turn's phase included."""
        return self._agent.call("session/snapshot", {"sessionId": self.id})
