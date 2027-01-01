# `@hanafubuki/agent-extension-sdk`

Zero-dependency TypeScript / Node.js ESM SDK for **Hanafubuki Agent Extension System v2**.

- Speaks `hanafubuki-agent-ext/2` over `127.0.0.1:$HANAFUBUKI_AGENT_EXT_PORT`
- Automatically publishes `PUT /v1/contributions` on startup and supports runtime hot-re-registration via `syncContributions()`
- Streams `text/event-stream` (`event: progress` + `event: result`) whenever `ctx.progress(...)` is called
- Provides typed helpers for Host Bridge RPC (`POST /v1/rpc`), status widgets (`POST /v1/status/update`), UI notifications (`POST /v1/ui/notify`), and WebSocket events (`GET /v1/events`)

## Quick Example

```js
import { outcomes, startAgentExtension } from "@hanafubuki/agent-extension-sdk";

await startAgentExtension({
  tools: [
    {
      name: "greet",
      description: "Greets a user.",
      inputSchema: {
        type: "object",
        properties: { name: { type: "string" } },
        required: ["name"],
      },
      effect: "readOnly",
      executionClass: "concurrentRead",
      riskClass: "low",
      async handler(args, ctx) {
        ctx.progress("Reading settings...");
        const settings = await ctx.host.settingsGet();
        const prefix = settings.greeting || "Hello";
        return {
          text: `${prefix}, ${args.name}!`,
          display: { summary: `${prefix}, ${args.name}!` },
        };
      },
    },
  ],
  actions: [
    {
      id: "hello",
      title: "Say hello",
      placements: ["slash"],
      handler: () => outcomes.notify("Hello from v2 extension!", "success"),
    },
  ],
});
```

## License

Dual-licensed under **MIT OR Apache-2.0**.
