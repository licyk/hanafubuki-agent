"""Drive the hanafubuki-agent from another application.

    from hanafubuki_agent_sdk import Agent

    with Agent.connect_socket("/run/hanafubuki-agent/app-server.sock") as agent:
        session = agent.start_session()
        turn = session.run("Diagnose the failing test")
        print(turn.final_response)

The terms are the protocol's: a **session** is a conversation, and a **turn**
is one prompt and everything it caused. (The Codex SDK calls a session a
*thread*; that name is an alias, so a migration is a rename rather than a
rewrite.)
"""

from hanafubuki_agent_sdk.agent import Agent, AgentError
from hanafubuki_agent_sdk.protocol import AgentEvent, ServerInfo, Turn
from hanafubuki_agent_sdk.session import Session

__all__ = [
    "Agent",
    "AgentError",
    "AgentEvent",
    "ServerInfo",
    "Session",
    "Turn",
]
