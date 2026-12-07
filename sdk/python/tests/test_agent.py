"""The SDK against a real Agent.

A stub would test the SDK against itself. These start the binary's own
``app-server`` and drive it, so what is exercised is the protocol the SDK
claims to speak.
"""

from __future__ import annotations

import os
import shutil
import tempfile
import unittest

from hanafubuki_agent_sdk import Agent


def binary() -> str:
    return os.environ.get("HANAFUBUKI_AGENT", "hanafubuki-agent")


def available() -> bool:
    return shutil.which(binary()) is not None or os.path.exists(binary())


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

    def test_a_session_is_made_listed_and_resumed(self) -> None:
        session = self.agent.start_session()
        session_id = session.id
        self.assertGreater(session_id, 0)
        listed = self.agent.list_sessions()
        self.assertTrue(any(entry["sessionId"] == session_id for entry in listed))
        again = self.agent.resume_session(session.id)
        self.assertEqual(again.id, session.id)

    def test_a_turn_streams_events_and_ends(self) -> None:
        session = self.agent.start_session()
        kinds = []
        for event in session.run_streamed("Answer with the single word: pong"):
            kinds.append(event.type)
        # Whatever the model said, the stream ends with the turn's own
        # terminal event — that is the contract `run` is built on.
        self.assertEqual(kinds[-1], "turn_completed")
        self.assertEqual(kinds[0], "turn_started")


if __name__ == "__main__":
    unittest.main()
