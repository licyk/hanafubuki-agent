import http from "node:http";

const PORT = Number(process.env.HANAFUBUKI_AGENT_EXT_PORT);
const HOST_URL = process.env.HANAFUBUKI_AGENT_HOST_URL;
const TOKEN = process.env.HANAFUBUKI_AGENT_HOST_TOKEN;

async function hostRequest(method, path, body) {
  const res = await fetch(`${HOST_URL}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${TOKEN}`,
      "Content-Type": "application/json",
    },
    body: JSON.stringify(body),
  });
  return res.json();
}

async function registerContributions() {
  await hostRequest("PUT", "/v1/contributions", {
    tools: [
      {
        name: "greet",
        description: "Greets someone using the configured prefix.",
        inputSchema: {
          type: "object",
          properties: { name: { type: "string" } },
          required: ["name"],
        },
        effect: "readOnly",
        executionClass: "concurrentRead",
        riskClass: "low",
      },
    ],
    actions: [
      {
        id: "overview",
        title: "hello-ts overview",
        input: "none",
        placements: ["slash", "sidebar"],
      },
    ],
  });
}

const server = http.createServer(async (req, res) => {
  const sendJson = (code, obj) => {
    const body = JSON.stringify(obj);
    res.writeHead(code, { "Content-Type": "application/json" });
    res.end(body);
  };

  if (req.method === "GET" && req.url === "/health") {
    return sendJson(200, { ok: true, protocol: "hanafubuki-agent-ext/2" });
  }

  let raw = "";
  for await (const chunk of req) raw += chunk;
  const data = raw ? JSON.parse(raw) : {};

  if (req.method === "POST" && req.url === "/v2/tool/invoke") {
    const { result: settings } = await hostRequest("POST", "/v1/rpc", {
      method: "settings.get",
      params: {},
    });
    const prefix = settings?.greeting || "Hello";
    const target = data.arguments?.name || "world";
    return sendJson(200, {
      text: `${prefix}, ${target}!`,
      structured: { greeting: `${prefix}, ${target}!` },
      display: {
        summary: `${prefix}, ${target}!`,
        blocks: [{ type: "markdown", text: `**${prefix}**, ${target}!` }],
      },
    });
  }

  if (req.method === "POST" && req.url === "/v2/action/invoke") {
    const { result: info } = await hostRequest("POST", "/v1/rpc", {
      method: "host.info",
      params: {},
    });
    return sendJson(200, {
      kind: "view",
      title: "hello-ts",
      pages: [
        {
          title: "Environment",
          blocks: [
            {
              type: "fields",
              rows: [
                { label: "Owner", text: String(info?.owner ?? "hello-ts") },
                { label: "Platform", text: String(info?.platform ?? process.platform) },
              ],
            },
          ],
        },
      ],
    });
  }

  if (req.method === "POST" && req.url === "/v2/shutdown") {
    sendJson(200, { ok: true });
    server.close();
    return;
  }

  sendJson(404, { error: "not found" });
});

server.listen(PORT, "127.0.0.1", async () => {
  await registerContributions();
  console.log("[hello-ts] ready on 127.0.0.1:" + PORT);
});
