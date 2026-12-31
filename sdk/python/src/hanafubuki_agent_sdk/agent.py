"""The Agent: one connection, and the sessions it serves.

The surface is deliberately small. The protocol has scores of methods; an
application needs a session, a turn, and the events a turn reports. Everything
else is reachable through :meth:`Agent.call`.
"""

from __future__ import annotations

import json
import socket
import subprocess
import threading
from typing import Any, Callable, Dict, List, Optional

from hanafubuki_agent_sdk.protocol import ActionCatalog, ActionId, ExtensionReport, ServerInfo
from hanafubuki_agent_sdk.session import Session


PROTOCOL_VERSION = 2


class AgentError(RuntimeError):
    """A call the far side refused, or one that never answered."""


class Agent:
    """A connection to one Agent, and the sessions it serves."""

    def __init__(self, connection: "_Connection", cwd: Optional[str], timeout: float) -> None:
        self._connection = connection
        self._cwd = cwd
        self._timeout = timeout
        self._pending: Dict[int, Dict[str, Any]] = {}
        self._listeners: List[Callable[[Dict[str, Any]], None]] = []
        self._next_id = 1
        self._extensions = False
        self._server: Optional[ServerInfo] = None
        self._lock = threading.Lock()
        connection.on_line(self._receive)

    @classmethod
    def connect_socket(
        cls, path: str, cwd: Optional[str] = None, timeout: float = 30.0
    ) -> "Agent":
        """Connects to a daemon on this machine at its control socket."""
        connection = _Connection(socket.socket(socket.AF_UNIX, socket.SOCK_STREAM))
        # Connected here, before the read loop starts: a `recv` on an
        # unconnected socket raises `ENOTCONN`, which the loop would read as
        # "the far side closed" and take the connection down with it.
        connection.connect(path)
        agent = cls(connection, cwd, timeout)
        return agent._initialized()

    @classmethod
    def connect_process(
        cls,
        command: str,
        args: Optional[List[str]] = None,
        cwd: Optional[str] = None,
        timeout: float = 30.0,
    ) -> "Agent":
        """Starts an ``app-server`` this SDK owns, and kills with it."""
        process = subprocess.Popen(
            [command, *(args or [])],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.DEVNULL,
            text=True,
            encoding="utf-8",
        )
        assert process.stdin is not None and process.stdout is not None
        agent = cls(_Connection.from_process(process), cwd, timeout)
        return agent._initialized()

    def info(self) -> ServerInfo:
        if self._server is None:
            raise AgentError("the Agent is not initialized")
        return self._server

    def start_session(
        self,
        mode: Optional[str] = None,
        role: Optional[str] = None,
        *,
        model: Optional[str] = None,
        workspace_roots: Optional[List[str]] = None,
        instructions_file: Optional[str] = None,
    ) -> Session:
        """Makes a session using paths on the server."""
        if workspace_roots is None and self._cwd is not None:
            workspace_roots = [self._cwd]
        result = self.call(
            "session/create",
            {
                "mode": mode,
                "role": role,
                "model": model,
                "workspaceRoots": workspace_roots,
                "instructionsFile": instructions_file,
            },
        )
        return Session(self, int(result["sessionId"]))

    def resume_session(
        self, session_id: int, from_sequence: Optional[int] = None
    ) -> Session:
        """Takes back over a session this connection did not create."""
        self.call(
            "session/resume",
            {"sessionId": session_id, "fromSequence": from_sequence},
        )
        return Session(self, session_id)

    def list_extensions(self) -> ActionCatalog:
        if not self._extensions:
            return {"revision": 0, "actions": []}
        return self.call("extensions/list", {})

    def invoke_extension(
        self, revision: int, action: ActionId, *, text: Optional[str] = None,
        session_id: Optional[int] = None,
    ) -> ExtensionReport:
        return self.call("extensions/invoke", {
            "owner": action["owner"], "localId": action["localId"], "revision": revision,
            "argument": "none" if text is None else {"text": text}, "sessionId": session_id,
        })

    def list_sessions(
        self, page_size: int = 50, *, with_turns: bool = False
    ) -> List[Dict[str, Any]]:
        """List sessions newest first, optionally excluding those with no turn."""
        result = self.call("session/list", {"pageSize": page_size, "withTurns": with_turns})
        return list(result.get("sessions") or [])

    def call(self, method: str, params: Optional[Dict[str, Any]] = None) -> Any:
        """Sends one frame and waits for its answer."""
        with self._lock:
            request_id = self._next_id
            self._next_id += 1
            done = threading.Event()
            box: Dict[str, Any] = {"done": done}
            self._pending[request_id] = box
        frame: Dict[str, Any] = {"jsonrpc": "2.0", "id": request_id, "method": method}
        if params is not None:
            frame["params"] = params
        try:
            self._connection.write(json.dumps(frame) + "\n")
        except OSError as error:
            with self._lock:
                self._pending.pop(request_id, None)
            raise AgentError(f"`{method}` could not be sent: {error}") from error
        if not done.wait(self._timeout):
            with self._lock:
                self._pending.pop(request_id, None)
            raise AgentError(f"`{method}` did not answer within {self._timeout}s")
        if "error" in box:
            raise AgentError(str(box["error"]))
        return box.get("result")

    def on_event(self, handler: Callable[[Dict[str, Any]], None]) -> Callable[[], None]:
        """Subscribes to every frame the far side pushes; returns the removal."""
        self._listeners.append(handler)

        def unsubscribe() -> None:
            if handler in self._listeners:
                self._listeners.remove(handler)

        return unsubscribe

    def close(self) -> None:
        """Ends the connection, and the process behind it when the SDK started one."""
        self._connection.close()
        with self._lock:
            for box in self._pending.values():
                box["error"] = "the connection was closed"
                box["done"].set()
            self._pending.clear()

    def __enter__(self) -> "Agent":
        return self

    def __exit__(self, *_exc: Any) -> None:
        self.close()

    def _initialized(self) -> "Agent":
        try:
            self._initialize()
        except BaseException:
            self.close()
            raise
        return self

    def _initialize(self) -> None:
        result = self.call(
            "initialize",
            {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {"approvalRequests": False, "userQuestions": False, "extensions": True},
                "clientInfo": {"name": "hanafubuki-agent-sdk", "version": "0.27.12"},
            },
        )
        version = (result or {}).get("protocolVersion")
        if version != PROTOCOL_VERSION:
            raise AgentError(f"unsupported server protocol {version}, expected {PROTOCOL_VERSION}")
        info = result.get("serverInfo")
        if not info:
            raise AgentError("the Agent answered initialize without naming itself")
        self._extensions = result.get("extensions") is True
        self._server = ServerInfo(name=info.get("name", ""), version=info.get("version", ""))

    def _receive(self, line: str) -> None:
        try:
            frame = json.loads(line)
        except json.JSONDecodeError:
            # A line that is not a frame is not the SDK's to interpret: the
            # protocol says every line is one, and a reader that guessed would
            # turn a transport fault into a phantom answer.
            return
        request_id = frame.get("id")
        if isinstance(request_id, int) and "method" not in frame:
            with self._lock:
                box = self._pending.pop(request_id, None)
            if box is None:
                return
            if "error" in frame:
                box["error"] = (frame["error"] or {}).get("message", "the request failed")
            else:
                box["result"] = frame.get("result")
            box["done"].set()
            return
        if "method" in frame:
            for listener in list(self._listeners):
                listener(frame)


class _Connection:
    """A byte stream, split into the lines the protocol travels in."""

    def __init__(self, stream: Any) -> None:
        self.stream = stream
        self.open = True
        self._handler: Optional[Callable[[str], None]] = None
        self._buffer = ""
        # Started by `connect`, once there is something to read.
        self._thread = threading.Thread(target=self._read_loop, daemon=True)

    @classmethod
    def from_process(cls, process: Any) -> "_Connection":
        connection = cls.__new__(cls)
        connection.stream = process
        connection.open = True
        connection._handler = None
        connection._buffer = ""
        connection._thread = threading.Thread(
            target=connection._read_loop, daemon=True
        )
        connection._thread.start()
        return connection

    def connect(self, path: str) -> None:
        """Connects the socket, and only then starts the read loop."""
        self.stream.connect(path)
        self._thread.start()

    def on_line(self, handler: Callable[[str], None]) -> None:
        self._handler = handler

    def write(self, text: str) -> None:
        if not self.open:
            raise OSError("the connection is closed")
        target = getattr(self.stream, "stdin", None) or self.stream
        if hasattr(target, "sendall"):
            target.sendall(text.encode("utf-8"))
        else:
            target.write(text)
            target.flush()

    def close(self) -> None:
        self.open = False
        if hasattr(self.stream, "terminate"):
            self.stream.terminate()
            return
        try:
            self.stream.close()
        except OSError:
            pass

    def _read_loop(self) -> None:
        source = getattr(self.stream, "stdout", None) or self.stream
        while self.open:
            try:
                chunk = (
                    source.readline()
                    if hasattr(source, "readline")
                    else self.stream.recv(65536).decode("utf-8")
                )
            except (OSError, ValueError):
                break
            if not chunk:
                break
            if isinstance(chunk, bytes):
                chunk = chunk.decode("utf-8")
            self._buffer += chunk
            while "\n" in self._buffer:
                line, self._buffer = self._buffer.split("\n", 1)
                if line.strip() and self._handler is not None:
                    self._handler(line)
        self.open = False
