# hanafubuki-agent SDK (Python)

Drive the Agent from another application: a session, a turn, and the events
it reports.

```python
from hanafubuki_agent_sdk import Agent

with Agent.connect_socket("/run/hanafubuki-agent/app-server.sock") as agent:
    session = agent.start_session()
    turn = session.run("Diagnose the failing test")
    print(turn.final_response)

    for event in session.run_streamed("Now fix it"):
        print(event.type)
```

`Agent.connect_socket` reaches a daemon on this machine
(`hanafubuki-agent daemon start`); `Agent.connect_process` starts an
`app-server` this SDK owns and kills with the connection.

The terms are the protocol's: a **session** is a conversation, a **turn** is
one prompt and everything it caused. Anything the SDK does not name is
reachable through `agent.call(method, params)`.
