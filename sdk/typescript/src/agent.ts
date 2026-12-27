/**
 * The Agent: one connection, and the sessions it serves.
 *
 * The surface is deliberately small. The protocol has scores of methods; a
 * caller writing an application needs a session, a turn, and the events a
 * turn reports. Everything else is reachable through `call` for the odd case,
 * without this file having to grow a method per protocol method.
 */

import { connectTo, type Connection, type ConnectionTarget } from "#connection";
import { Session } from "#session";
import type { Frame, ActionCatalog, ActionId, ExtensionReport } from "#protocol";

export interface AgentOptions {
  /** The working directory the Agent's sessions run in. */
  cwd?: string;
  /** How long one call waits for its answer, in milliseconds. */
  requestTimeoutMs?: number;
}

/** What the far side says it is. */
export interface ServerInfo {
  name: string;
  version: string;
}

const PROTOCOL_VERSION = 2;

export class Agent {
  private readonly connection: Connection;
  private readonly pending = new Map<
    number,
    { resolve: (value: unknown) => void; reject: (error: Error) => void }
  >();
  private readonly listeners = new Set<(event: Frame) => void>();
  private extensions = false;
  private nextId = 1;
  private server: ServerInfo | undefined;
  private readonly timeoutMs: number;
  private readonly cwd: string | undefined;

  private constructor(connection: Connection, options: AgentOptions) {
    this.connection = connection;
    this.timeoutMs = options.requestTimeoutMs ?? 30_000;
    this.cwd = options.cwd;
    this.connection.lines((line) => this.receive(line));
  }

  /** Connects to `target` and initializes it. */
  static async connect(
    target: ConnectionTarget,
    options: AgentOptions = {},
  ): Promise<Agent> {
    const connection = await connectTo(target);
    const agent = new Agent(connection, options);
    try {
      await agent.initialize();
      return agent;
    } catch (error) {
      agent.close();
      throw error;
    }
  }

  /** What the far side said it is. */
  info(): ServerInfo {
    if (!this.server) {
      throw new Error("the Agent is not initialized");
    }
    return this.server;
  }

  private async initialize(): Promise<void> {
    const result = (await this.request("initialize", {
      protocolVersion: PROTOCOL_VERSION,
      capabilities: { approvalRequests: false, userQuestions: false, extensions: true },
      clientInfo: { name: "@hanafubuki/agent-sdk", version: "0.27.10" },
    })) as { serverInfo?: ServerInfo; protocolVersion?: number; extensions?: boolean };
    if (result.protocolVersion !== PROTOCOL_VERSION) {
      throw new Error(`unsupported server protocol ${result.protocolVersion}, expected ${PROTOCOL_VERSION}`);
    }
    if (!result.serverInfo) {
      throw new Error("the Agent answered initialize without naming itself");
    }
    this.server = result.serverInfo;
    this.extensions = result.extensions === true;
  }

  async listExtensions(): Promise<ActionCatalog> {
    if (!this.extensions) return { revision: 0, actions: [] };
    return (await this.request("extensions/list", {})) as ActionCatalog;
  }

  async invokeExtension(revision: number, action: ActionId, options: { text?: string; sessionId?: number } = {}): Promise<ExtensionReport> {
    return (await this.request("extensions/invoke", {
      owner: action.owner, localId: action.localId, revision, sessionId: options.sessionId,
      argument: options.text === undefined ? "none" : { text: options.text },
    })) as ExtensionReport;
  }

  /** Makes a session and returns it. */
  async startSession(options: {
    mode?: "default" | "plan";
    role?: string;
    model?: string;
    workspaceRoots?: string[];
    instructionsFile?: string;
  } = {}): Promise<Session> {
    const result = (await this.request("session/create", {
      mode: options.mode,
      role: options.role,
      model: options.model,
      workspaceRoots: options.workspaceRoots ?? (this.cwd === undefined ? undefined : [this.cwd]),
      instructionsFile: options.instructionsFile,
    })) as { sessionId: number };
    return new Session(this, result.sessionId);
  }

  /**
   * Takes back over a session this connection did not create — one a previous
   * run left, or one another client drove. What was missed comes with it.
   */
  async resumeSession(
    sessionId: number,
    options: { fromSequence?: number } = {},
  ): Promise<Session> {
    await this.call("session/resume", {
      sessionId,
      fromSequence: options.fromSequence,
    });
    return new Session(this, sessionId);
  }

  /** The sessions this Agent has, newest first. */
  async listSessions(options: { pageSize?: number; withTurns?: boolean } = {}): Promise<
    Array<{ sessionId: number; title?: string | null; updatedAt: number }>
  > {
    const result = (await this.call("session/list", {
      pageSize: options.pageSize ?? 50,
      withTurns: options.withTurns ?? false,
    })) as { sessions?: Array<{ sessionId: number; title?: string | null; updatedAt: number }> };
    return result.sessions ?? [];
  }

  /** Sends one frame and waits for its answer. */
  call(method: string, params?: unknown): Promise<unknown> {
    return this.request(method, params);
  }

  /** Subscribes to every frame the far side pushes, `session.event` included. */
  onEvent(handler: (event: Frame) => void): () => void {
    this.listeners.add(handler);
    return () => this.listeners.delete(handler);
  }

  /** Ends the connection, and the process behind it when the SDK started one. */
  close(): void {
    this.connection.close();
    for (const [, waiter] of this.pending) {
      waiter.reject(new Error("the connection was closed"));
    }
    this.pending.clear();
  }

  private request(method: string, params?: unknown): Promise<unknown> {
    const id = this.nextId++;
    const frame: Frame = { jsonrpc: "2.0", id, method };
    if (params !== undefined) {
      frame.params = params;
    }
    return new Promise<unknown>((resolve, reject) => {
      if (!this.connection.open) {
        reject(new Error("the connection is closed"));
        return;
      }
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`\`${method}\` did not answer within ${this.timeoutMs}ms`));
      }, this.timeoutMs);
      this.pending.set(id, {
        resolve: (value) => {
          clearTimeout(timer);
          resolve(value);
        },
        reject: (error) => {
          clearTimeout(timer);
          reject(error);
        },
      });
      this.connection.write(`${JSON.stringify(frame)}\n`);
    });
  }

  private receive(line: string): void {
    let frame: Frame;
    try {
      frame = JSON.parse(line) as Frame;
    } catch {
      // A line that is not a frame is not the SDK's to interpret: the
      // protocol says every line is one, and a reader that guessed would
      // turn a transport fault into a phantom answer.
      return;
    }
    const id = frame.id;
    if (typeof id === "number" && !("method" in frame)) {
      const waiter = this.pending.get(id);
      if (!waiter) {
        return;
      }
      this.pending.delete(id);
      const error = frame.error as { message?: string; code?: number } | undefined;
      if (error) {
        waiter.reject(new Error(error.message ?? "the request failed"));
      } else {
        waiter.resolve(frame.result);
      }
      return;
    }
    // A frame with a method is a notification; one with an id as well is a
    // request, which this SDK does not serve — approvals are off in
    // `initialize`, so the Agent never asks.
    if ("method" in frame) {
      for (const listener of this.listeners) {
        listener(frame);
      }
    }
  }
}
