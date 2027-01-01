# `hanafubuki-agent-ext`

Zero-dependency Python (>= 3.10) SDK for **Hanafubuki Agent Extension System v2**.

- Uses Python stdlib only (`http.server`, `urllib.request`, `json`, `hmac`) with `LoopbackThreadingHTTPServer` (no macOS `socket.getfqdn()` startup stall)
- Auto-registers contributions via `PUT /v1/contributions` on startup and supports dynamic re-registration via `app.sync_contributions()`
- Streams `text/event-stream` (`event: progress` + `event: result`) whenever `ctx.progress(...)` is invoked inside a tool handler
- Provides typed helpers for Host Bridge RPC (`POST /v1/rpc`), status widgets (`POST /v1/status/update`), UI notifications (`POST /v1/ui/notify`), and `ActionOutcome` builders

## Quick Example

```python
from hanafubuki_agent_ext import ExtensionApp, outcomes

app = ExtensionApp()


@app.tool(
    name="count_words",
    description="Counts words in a text.",
    input_schema={
        "type": "object",
        "properties": {"text": {"type": "string"}},
        "required": ["text"],
    },
    effect="readOnly",
    execution_class="concurrentRead",
    risk_class="low",
)
def count_words(args, ctx):
    ctx.progress("Counting words...")
    settings = ctx.host.settings_get()
    unit = settings.get("unit", "words")
    words = len(str(args.get("text", "")).split())
    return {
        "structured": {unit: words},
        "display": {"summary": f"{words} {unit}"},
    }


@app.action(id="ping", title="Ping extension", placements=["slash"])
def ping(_req, _ctx):
    return outcomes.notify("Pong from Python v2!", level="success")


if __name__ == "__main__":
    app.run()
```

## License

Dual-licensed under **MIT OR Apache-2.0**.
