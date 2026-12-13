"""The SDK against a real Agent.

A stub would test the SDK against itself. These start the binary's own
``app-server`` and drive it, so what is exercised is the protocol the SDK
claims to speak.
"""

from __future__ import annotations

import os
import shutil
import socket
import subprocess
import tempfile
import time
import unittest

from hanafubuki_agent_sdk import Agent


def binary() -> str:
    return os.environ.get("HANAFUBUKI_AGENT", "hanafubuki-agent")


def available() -> bool:
    if shutil.which(binary()) is not None or os.path.exists(binary()):
        return True
    if "HANAFUBUKI_AGENT" in os.environ:
        raise FileNotFoundError(binary())
    return False


def models_available() -> bool:
    """Whether a model can actually answer.

    A session needs a Provider configured, so the runner gets one pointed at
    nothing — that is what lets the protocol tests run. A *turn* needs a model
    that replies, which a runner has no way to reach, so that one test is
    skipped there. `HANAFUBUKI_SDK_MODEL` names a model that does answer when
    a machine has one.
    """
    return bool(os.environ.get("HANAFUBUKI_SDK_MODEL"))


@unittest.skipUnless(available(), "the hanafubuki-agent binary is not on this machine")
class TheAgent(unittest.TestCase):
    def setUp(self) -> None:
        self.directory = tempfile.mkdtemp(prefix="hanafubuki-sdk-")
        self.agent = Agent.connect_process(
            binary(),
            [
                "--data-dir",
                os.path.join(self.directory, "data"),
                "app-server",
                "--transport",
                "stdio",
            ],
            cwd=self.directory,
        )

    def tearDown(self) -> None:
        self.agent.close()
        shutil.rmtree(self.directory, ignore_errors=True)

    def test_the_agent_says_what_it_is(self) -> None:
        self.assertEqual(self.agent.info().name, "hanafubuki-agent")
        self.assertTrue(self.agent.info().version)

    def test_extension_catalog_and_unknown_action(self) -> None:
        catalog = self.agent.list_extensions()
        self.assertIsInstance(catalog["actions"], list)
        with self.assertRaisesRegex(RuntimeError, "unknown action"):
            self.agent.invoke_extension(catalog["revision"], {"owner": "missing", "localId": "missing"})

    def test_a_session_is_made_listed_and_resumed(self) -> None:
        initial = self.agent.start_session()
        roots = self.agent.call("fs/roots", {"sessionId": initial.id})
        self.assertEqual(os.path.realpath(roots["roots"][0]), os.path.realpath(self.directory))
        workspace = tempfile.mkdtemp(dir=self.directory)
        session = self.agent.start_session(model="initial-model", workspace_roots=[workspace])
        self.assertEqual(session.snapshot()["model"], "initial-model")
        roots = self.agent.call("fs/roots", {"sessionId": session.id})
        self.assertEqual(os.path.realpath(roots["roots"][0]), os.path.realpath(workspace))
        session_id = session.id
        self.assertGreater(session_id, 0)
        listed = self.agent.list_sessions()
        self.assertTrue(any(entry["sessionId"] == session_id for entry in listed))
        started = self.agent.list_sessions(with_turns=True)
        self.assertFalse(any(entry["sessionId"] == session_id for entry in started))
        again = self.agent.resume_session(session.id)
        self.assertEqual(again.id, session.id)

    @unittest.skipUnless(models_available(), "no model can be reached")
    def test_a_turn_streams_events_and_ends(self) -> None:
        session = self.agent.start_session()
        kinds = []
        for event in session.run_streamed("Answer with the single word: pong"):
            kinds.append(event.type)
        # Whatever the model said, the stream ends with the turn's own
        # terminal event — that is the contract `run` is built on.
        self.assertEqual(kinds[-1], "turn_completed")
        self.assertEqual(kinds[0], "turn_started")
        started = self.agent.list_sessions(with_turns=True)
        self.assertTrue(any(entry["sessionId"] == session.id for entry in started))


@unittest.skipUnless(available(), "the hanafubuki-agent binary is not on this machine")
@unittest.skipUnless(hasattr(socket, "AF_UNIX"), "this Python has no AF_UNIX sockets")
class TheAgentAtASocket(unittest.TestCase):
    """The path a host on this machine takes: a daemon's control socket.

    The read loop used to start before the socket was connected, and a `recv`
    on an unconnected socket raises — so every call failed with "the
    connection is closed" while the same code worked over stdio. Only a test
    that takes this path catches that.
    """

    def setUp(self) -> None:
        self.directory = tempfile.mkdtemp(prefix="hanafubuki-sdk-socket-")
        self.path = os.path.join(self.directory, "s", "agent.sock")
        self.server = subprocess.Popen(
            [
                binary(),
                "--data-dir",
                os.path.join(self.directory, "data"),
                "app-server",
                "--transport",
                "socket",
                "--socket-path",
                self.path,
            ],
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        deadline = time.time() + 30
        while not os.path.exists(self.path):
            if time.time() > deadline:
                self.fail("the socket was never bound")
            time.sleep(0.05)
        self.agent = Agent.connect_socket(self.path, cwd=self.directory)

    def tearDown(self) -> None:
        self.agent.close()
        self.server.terminate()
        self.server.wait(timeout=10)
        shutil.rmtree(self.directory, ignore_errors=True)

    def test_extension_catalog_and_unknown_action(self) -> None:
        catalog = self.agent.list_extensions()
        self.assertIsInstance(catalog["actions"], list)
        with self.assertRaisesRegex(RuntimeError, "unknown action"):
            self.agent.invoke_extension(catalog["revision"], {"owner": "missing", "localId": "missing"})

    def test_a_session_is_made_over_a_socket(self) -> None:
        self.assertEqual(self.agent.info().name, "hanafubuki-agent")
        session = self.agent.start_session()
        self.assertGreater(session.id, 0)
        self.assertTrue(self.agent.list_sessions())


if __name__ == "__main__":
    unittest.main()
