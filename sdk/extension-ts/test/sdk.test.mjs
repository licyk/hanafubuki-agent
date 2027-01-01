import test from "node:test";
import assert from "node:assert/strict";
import http from "node:http";

import { HostClient, defineAgentExtension, outcomes } from "../index.mjs";

function startMockHostBridge(token) {
  const recorded = { contributions: [], statuses: [], rpcs: [] };
  const server = http.createServer(async (req, res) => {
    if (req.headers.authorization !== `Bearer ${token}`) {
      res.writeHead(401, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ error: "unauthorized" }));
      return;
    }
    const chunks = [];
    for await (const c of req) chunks.push(c);
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString("utf8")) : {};
    if (req.method === "PUT" && req.url === "/v1/contributions") {
      recorded.contributions.push(body);
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ ok: true }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/status/update") {
      recorded.statuses.push(body);
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ ok: true }));
      return;
    }
    if (req.method === "POST" && req.url === "/v1/rpc") {
      recorded.rpcs.push(body);
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end(JSON.stringify({ ok: true, result: { greeting: "Hi" } }));
      return;
    }
    res.writeHead(404);
    res.end();
  });
  return new Promise((resolve) => {
    server.listen(0, "127.0.0.1", () => {
      const { port } = server.address();
      resolve({
        url: `http://127.0.0.1:${port}`,
        recorded,
        close: () => new Promise((done) => server.close(done)),
      });
    });
  });
}

test("defineAgentExtension registers contributions, streams SSE progress, and invokes actions", async () => {
  const token = "test-secret-token";
  const bridge = await startMockHostBridge(token);
  const host = new HostClient({ hostUrl: bridge.url, token });

  const ext = defineAgentExtension({
    host,
    tools: [
      {
        name: "echo_stream",
        description: "Streams progress and returns structured text",
        effect: "readOnly",
        executionClass: "concurrentRead",
        riskClass: "low",
        async handler(args, ctx) {
          ctx.progress("step 1");
          const settings = await ctx.host.settingsGet();
          return {
            text: `${settings.greeting}, ${args.name}!`,
            structured: { greeted: args.name },
          };
        },
      },
    ],
    actions: [
      {
        id: "ping",
        title: "Ping",
        placements: ["slash"],
        handler: () => outcomes.notify("pong", "success"),
      },
    ],
  });

  const started = await ext.start({ port: 0 });
  try {
    assert.equal(bridge.recorded.contributions.length, 1);
    assert.equal(bridge.recorded.contributions[0].tools[0].name, "echo_stream");

    const health = await fetch(`http://127.0.0.1:${started.port}/health`, {
      headers: { Authorization: `Bearer ${token}` },
    });
    assert.equal(health.status, 200);
    assert.deepEqual(await health.json(), { ok: true, protocol: "hanafubuki-agent-ext/2" });

    const sseRes = await fetch(`http://127.0.0.1:${started.port}/v2/tool/invoke`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
        Accept: "text/event-stream, application/json",
      },
      body: JSON.stringify({ name: "echo_stream", arguments: { name: "Ada" } }),
    });
    assert.equal(sseRes.status, 200);
    assert.match(sseRes.headers.get("content-type") || "", /text\/event-stream/);
    const sseText = await sseRes.text();
    assert.match(sseText, /event: progress/);
    assert.match(sseText, /step 1/);
    assert.match(sseText, /event: result/);
    assert.match(sseText, /Hi, Ada!/);

    const actionRes = await fetch(`http://127.0.0.1:${started.port}/v2/action/invoke`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${token}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ id: "ping" }),
    });
    assert.deepEqual(await actionRes.json(), {
      kind: "notify",
      level: "success",
      message: "pong",
    });

    await host.updateStatus({ id: "sync", text: "ok", tone: "success" });
    assert.equal(bridge.recorded.statuses.length, 1);
  } finally {
    await started.close();
    await bridge.close();
  }
});
