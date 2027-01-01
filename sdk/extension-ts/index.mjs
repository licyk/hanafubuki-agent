import http from "node:http";
import crypto from "node:crypto";

export const PROTOCOL_VERSION = "hanafubuki-agent-ext/2";

export class HostBridgeError extends Error {
  /**
   * @param {string} message
   * @param {number} [status]
   */
  constructor(message, status) {
    super(message);
    this.name = "HostBridgeError";
    this.status = status;
  }
}

export class HostClient {
  /**
   * @param {{ hostUrl: string, token: string, port?: number, pluginId?: string, dataDir?: string, rootDir?: string }} config
   */
  constructor(config) {
    this.hostUrl = (config.hostUrl || "").replace(/\/+$/, "");
    this.token = config.token || "";
    this.port = config.port ?? 0;
    this.pluginId = config.pluginId || "";
    this.dataDir = config.dataDir || "";
    this.rootDir = config.rootDir || "";
  }

  static fromEnv(env = process.env) {
    return new HostClient({
      hostUrl: env.HANAFUBUKI_AGENT_HOST_URL || "",
      token: env.HANAFUBUKI_AGENT_HOST_TOKEN || "",
      port: Number(env.HANAFUBUKI_AGENT_EXT_PORT || "0"),
      pluginId: env.HANAFUBUKI_AGENT_EXT_ID || "",
      dataDir: env.PLUGIN_DATA || "",
      rootDir: env.PLUGIN_ROOT || "",
    });
  }

  /**
   * @param {string} method
   * @param {string} path
   * @param {unknown} [body]
   */
  async request(method, path, body) {
    if (!this.hostUrl) {
      throw new HostBridgeError("HANAFUBUKI_AGENT_HOST_URL is not configured");
    }
    const headers = {
      Authorization: `Bearer ${this.token}`,
    };
    let payload;
    if (body !== undefined) {
      headers["Content-Type"] = "application/json";
      payload = JSON.stringify(body);
    }
    const response = await fetch(`${this.hostUrl}${path}`, {
      method,
      headers,
      body: payload,
    });
    const text = await response.text();
    let parsed = null;
    if (text) {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = { raw: text };
      }
    }
    if (!response.ok) {
      const msg =
        parsed && typeof parsed === "object" && typeof parsed.error === "string"
          ? parsed.error
          : `Host Bridge HTTP ${response.status}: ${text.trim()}`;
      throw new HostBridgeError(msg, response.status);
    }
    return parsed;
  }

  async health() {
    return this.request("GET", "/v1/health");
  }

  /** @param {Record<string, unknown>} snapshot */
  async setContributions(snapshot) {
    return this.request("PUT", "/v1/contributions", snapshot);
  }

  /**
   * @param {{ id: string, label?: string, text?: string, tone?: "neutral"|"accent"|"success"|"warning"|"error", tooltip?: string, remove?: boolean }} widget
   */
  async updateStatus(widget) {
    return this.request("POST", "/v1/status/update", widget);
  }

  /**
   * @param {string} message
   * @param {"info"|"success"|"warning"|"error"} [level]
   */
  async notify(message, level = "info") {
    return this.request("POST", "/v1/ui/notify", { level, message });
  }

  /**
   * @param {string} method
   * @param {Record<string, unknown>} [params]
   */
  async rpc(method, params = {}) {
    const res = await this.request("POST", "/v1/rpc", { method, params });
    if (res && res.ok === false) {
      throw new HostBridgeError(String(res.error || `RPC ${method} failed`));
    }
    return res ? res.result : null;
  }

  async settingsGet() {
    return this.rpc("settings.get", {});
  }

  async hostInfo() {
    return this.rpc("host.info", {});
  }

  /**
   * Opens a WebSocket stream to `/v1/events` when global `WebSocket` is available
   * (Node.js 22+ / Bun). Returns an unsubscribe callback.
   * @param {(event: Record<string, unknown>) => void} onEvent
   * @param {(error: unknown) => void} [onError]
   */
  subscribeEvents(onEvent, onError) {
    if (typeof globalThis.WebSocket !== "function") {
      throw new HostBridgeError(
        "Global WebSocket is unavailable in this Node.js version (requires Node 22+ or Bun)",
      );
    }
    const wsUrl = this.hostUrl.replace(/^http/i, "ws") +
      `/v1/events?token=${encodeURIComponent(this.token)}`;
    const socket = new globalThis.WebSocket(wsUrl);
    socket.addEventListener("message", (ev) => {
      try {
        const parsed = JSON.parse(String(ev.data));
        onEvent(parsed);
      } catch (err) {
        if (onError) onError(err);
      }
    });
    if (onError) {
      socket.addEventListener("error", onError);
    }
    return () => {
      try {
        socket.close();
      } catch {
        // ignore close errors
      }
    };
  }
}

export const outcomes = {
  view(title, pages) {
    return { kind: "view", title, pages };
  },
  select(title, items, continuationToken, options = {}) {
    return {
      kind: "select",
      title,
      items,
      continuationToken,
      ...(options.subtitle ? { subtitle: options.subtitle } : {}),
      ...(options.searchable !== undefined ? { searchable: options.searchable } : {}),
    };
  },
  confirm(title, message, continuationToken) {
    return { kind: "confirm", title, message, continuationToken };
  },
  form(title, fields, continuationToken, submitLabel) {
    return {
      kind: "form",
      title,
      fields,
      continuationToken,
      ...(submitLabel ? { submitLabel } : {}),
    };
  },
  notify(message, level = "info") {
    return { kind: "notify", level, message };
  },
};

function constantTimeTokenMatch(presented, expected) {
  if (!expected) return true;
  if (!presented) return false;
  const a = Buffer.from(presented, "utf8");
  const b = Buffer.from(expected, "utf8");
  if (a.length !== b.length) return false;
  return crypto.timingSafeEqual(a, b);
}

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    req.on("data", (chunk) => chunks.push(chunk));
    req.on("end", () => {
      const raw = Buffer.concat(chunks).toString("utf8");
      if (!raw.trim()) {
        resolve({});
        return;
      }
      try {
        resolve(JSON.parse(raw));
      } catch (err) {
        reject(err);
      }
    });
    req.on("error", reject);
  });
}

function sendJson(res, status, body) {
  const payload = JSON.stringify(body);
  res.writeHead(status, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(payload),
  });
  res.end(payload);
}

function normalizeToolResult(value) {
  if (value === undefined || value === null) {
    return { text: "" };
  }
  if (typeof value === "string") {
    return { text: value };
  }
  if (
    typeof value === "object" &&
    !Array.isArray(value) &&
    ("text" in value ||
      "structured" in value ||
      "images" in value ||
      "display" in value ||
      "contextFragment" in value)
  ) {
    return value;
  }
  return { structured: value };
}

/**
 * Defines a v2 Agent extension backed by a loopback HTTP/SSE server.
 * @param {import("./index.d.ts").ExtensionDefinition} definition
 */
export function defineAgentExtension(definition) {
  const host = definition.host || HostClient.fromEnv();
  const requireAuth = definition.requireAuth ?? Boolean(host.token);

  const tools = new Map();
  for (const tool of definition.tools || []) {
    tools.set(tool.name, tool);
  }
  const actions = new Map();
  for (const action of definition.actions || []) {
    actions.set(action.id, action);
  }
  const contextSections = new Map();
  for (const section of definition.contextSections || []) {
    contextSections.set(section.kind, section);
  }

  function buildSnapshot() {
    const snapshot = {
      tools: Array.from(tools.values()).map((t) => ({
        name: t.name,
        description: t.description,
        inputSchema: t.inputSchema || { type: "object", properties: {} },
        ...(t.timeoutSecs !== undefined ? { timeoutSecs: t.timeoutSecs } : {}),
        ...(t.effect ? { effect: t.effect } : {}),
        ...(t.executionClass ? { executionClass: t.executionClass } : {}),
        ...(t.riskClass ? { riskClass: t.riskClass } : {}),
        ...(t.displayFields ? { displayFields: t.displayFields } : {}),
        ...(t.group ? { group: t.group } : {}),
      })),
      contextSections: Array.from(contextSections.values()).map((s) => ({
        kind: s.kind,
        ...(s.slot ? { slot: s.slot } : {}),
      })),
      actions: Array.from(actions.values()).map((a) => ({
        id: a.id,
        title: a.title,
        ...(a.input ? { input: a.input } : {}),
        ...(a.placements ? { placements: a.placements } : {}),
      })),
    };
    if (definition.prompt) {
      snapshot.prompt = { slot: definition.prompt.slot || "capabilities" };
    }
    if (definition.hooks) {
      snapshot.hooks = {
        beforeToolUse: Boolean(definition.hooks.beforeToolUse),
        afterToolUse: Boolean(definition.hooks.afterToolUse),
        continuation: Boolean(definition.hooks.continuation),
      };
    }
    return snapshot;
  }

  /** @type {http.Server | null} */
  let server = null;

  async function syncContributions() {
    if (!host.hostUrl) return;
    await host.setContributions(buildSnapshot());
  }

  const runtime = {
    host,
    buildSnapshot,
    syncContributions,
    registerTool(tool) {
      tools.set(tool.name, tool);
    },
    unregisterTool(name) {
      tools.delete(name);
    },
    registerAction(action) {
      actions.set(action.id, action);
    },
    unregisterAction(id) {
      actions.delete(id);
    },
    createServer() {
      const httpServer = http.createServer(async (req, res) => {
        if (requireAuth) {
          const auth = req.headers.authorization || "";
          const bearer = auth.startsWith("Bearer ") ? auth.slice(7) : "";
          if (!constantTimeTokenMatch(bearer, host.token)) {
            sendJson(res, 401, { error: "unauthorized" });
            return;
          }
        }

        const url = (req.url || "/").split("?")[0];
        if (req.method === "GET" && url === "/health") {
          sendJson(res, 200, { ok: true, protocol: PROTOCOL_VERSION });
          return;
        }

        if (req.method !== "POST") {
          sendJson(res, 404, { error: "not found" });
          return;
        }

        let payload;
        try {
          payload = await readJsonBody(req);
        } catch (err) {
          sendJson(res, 400, { error: `invalid JSON: ${err.message}` });
          return;
        }

        try {
          if (url === "/v2/tool/invoke") {
            const tool = tools.get(payload.name);
            if (!tool) {
              sendJson(res, 404, { error: `unknown tool: ${payload.name}` });
              return;
            }
            const acceptsSse = String(req.headers.accept || "").includes("text/event-stream");
            let streaming = false;
            const ctx = {
              host,
              call: payload.call || {},
              progress(message, percent) {
                if (!acceptsSse) return;
                if (!streaming) {
                  streaming = true;
                  res.writeHead(200, {
                    "Content-Type": "text/event-stream; charset=utf-8",
                    "Cache-Control": "no-cache",
                    Connection: "keep-alive",
                  });
                }
                const frame = {
                  text: String(message),
                  ...(percent !== undefined ? { percent } : {}),
                };
                res.write(`event: progress\ndata: ${JSON.stringify(frame)}\n\n`);
              },
            };
            try {
              const rawResult = await tool.handler(payload.arguments || {}, ctx);
              const normalized = normalizeToolResult(rawResult);
              if (streaming) {
                res.write(`event: result\ndata: ${JSON.stringify(normalized)}\n\n`);
                res.end();
              } else {
                sendJson(res, 200, normalized);
              }
            } catch (err) {
              const message = err instanceof Error ? err.message : String(err);
              if (streaming) {
                res.write(`event: error\ndata: ${JSON.stringify({ error: message })}\n\n`);
                res.end();
              } else {
                sendJson(res, 500, { error: message });
              }
            }
            return;
          }

          if (url === "/v2/action/invoke") {
            const action = actions.get(payload.id);
            if (!action) {
              sendJson(res, 404, { error: `unknown action: ${payload.id}` });
              return;
            }
            const outcome = await action.handler(payload, { host });
            sendJson(res, 200, outcome);
            return;
          }

          if (url === "/v2/context") {
            const section = contextSections.get(payload.kind);
            if (!section) {
              sendJson(res, 200, { text: null });
              return;
            }
            const text = await section.handler(payload, { host });
            sendJson(res, 200, { text: text ?? null });
            return;
          }

          if (url === "/v2/prompt") {
            if (!definition.prompt) {
              sendJson(res, 200, { text: null });
              return;
            }
            const text = await definition.prompt.handler(payload, { host });
            sendJson(res, 200, { text: text ?? null });
            return;
          }

          if (url === "/v2/hook/before-tool") {
            const fn = definition.hooks?.beforeToolUse;
            const out = fn ? await fn(payload, { host }) : null;
            sendJson(res, 200, out ?? null);
            return;
          }

          if (url === "/v2/hook/after-tool") {
            const fn = definition.hooks?.afterToolUse;
            const out = fn ? await fn(payload, { host }) : null;
            sendJson(res, 200, out ?? null);
            return;
          }

          if (url === "/v2/hook/continuation") {
            const fn = definition.hooks?.continuation;
            const out = fn ? await fn(payload, { host }) : null;
            sendJson(res, 200, out ?? null);
            return;
          }

          if (url === "/v2/shutdown") {
            sendJson(res, 200, { ok: true });
            if (definition.onStop) {
              Promise.resolve(definition.onStop({ host })).finally(() => httpServer.close());
            } else {
              httpServer.close();
            }
            return;
          }

          sendJson(res, 404, { error: "not found" });
        } catch (err) {
          const message = err instanceof Error ? err.message : String(err);
          if (!res.headersSent) {
            sendJson(res, 500, { error: message });
          } else {
            res.end();
          }
        }
      });
      return httpServer;
    },

    async start(options = {}) {
      const port = options.port ?? host.port;
      server = runtime.createServer();
      await new Promise((resolve, reject) => {
        server.once("error", reject);
        server.listen(port, "127.0.0.1", resolve);
      });
      const address = server.address();
      const boundPort = typeof address === "object" && address ? address.port : port;
      if (options.register !== false && host.hostUrl) {
        await syncContributions();
      }
      if (definition.onStart) {
        await definition.onStart({ host, port: boundPort, syncContributions });
      }
      return {
        port: boundPort,
        server,
        close: () =>
          new Promise((resolve) => {
            if (!server) {
              resolve();
              return;
            }
            const active = server;
            server = null;
            active.close(() => resolve());
          }),
      };
    },
  };

  return runtime;
}

/**
 * Convenience entrypoint that defines and starts the extension immediately.
 * @param {import("./index.d.ts").ExtensionDefinition} definition
 */
export async function startAgentExtension(definition) {
  const ext = defineAgentExtension(definition);
  return ext.start();
}
