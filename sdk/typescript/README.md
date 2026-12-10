# hanafubuki-agent SDK (TypeScript)

Drive the Agent from another application: a session, a turn, and the events
it reports.

```ts
import { Agent } from "@hanafubuki/agent-sdk";

const agent = await Agent.connect({ socket: "/path/from/daemon-status.sock" });
const session = await agent.startSession();
const turn = await session.run("Diagnose the failing test");
console.log(turn.finalResponse);

const streamed = session.runStreamed("Now fix it");
for await (const event of streamed) {
  console.log(event.kind.type);
}
```

`Agent.connect` takes a target:

- `{ socket }` — a daemon on this machine (`hanafubuki-agent daemon start`).
- `{ command, args }` — a process this SDK starts, which ends with the
  connection.

Both transports negotiate protocol version 2. Use the socket path printed by
`hanafubuki-agent daemon status`. Closing a socket leaves accepted work on the server.
An explicit connection `cwd` supplies the default workspace for new sessions.
Pass `workspaceRoots` and `instructionsFile` when creating a session to select paths on the server.

The terms are the protocol's: a **session** is a conversation, a **turn** is
one prompt and everything it caused. Anything the SDK does not name is
reachable through `agent.call(method, params)`.
