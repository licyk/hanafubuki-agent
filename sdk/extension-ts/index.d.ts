import type http from "node:http";

export const PROTOCOL_VERSION: "hanafubuki-agent-ext/2";

export type StatusTone = "neutral" | "accent" | "success" | "warning" | "error";
export type NotifyLevel = "info" | "success" | "warning" | "error";
export type DynamicToolEffect = "readOnly" | "mutating";
export type DynamicToolExecution = "concurrentRead" | "exclusive";
export type DynamicToolRisk = "low" | "medium" | "high";

export interface StatusWidgetUpdate {
  id: string;
  label?: string;
  text?: string;
  tone?: StatusTone;
  tooltip?: string;
  remove?: boolean;
}

export interface HostClientConfig {
  hostUrl: string;
  token: string;
  port?: number;
  pluginId?: string;
  dataDir?: string;
  rootDir?: string;
}

export class HostBridgeError extends Error {
  status?: number;
  constructor(message: string, status?: number);
}

export class HostClient {
  readonly hostUrl: string;
  readonly token: string;
  readonly port: number;
  readonly pluginId: string;
  readonly dataDir: string;
  readonly rootDir: string;

  constructor(config: HostClientConfig);
  static fromEnv(env?: NodeJS.ProcessEnv): HostClient;

  request<T = unknown>(method: string, path: string, body?: unknown): Promise<T>;
  health(): Promise<{ ok: boolean; protocol: string }>;
  setContributions(snapshot: Record<string, unknown>): Promise<{ ok: boolean }>;
  updateStatus(widget: StatusWidgetUpdate): Promise<{ ok: boolean }>;
  notify(message: string, level?: NotifyLevel): Promise<{ ok: boolean }>;
  rpc<T = unknown>(method: string, params?: Record<string, unknown>): Promise<T>;
  settingsGet<T = Record<string, unknown>>(): Promise<T>;
  hostInfo(): Promise<Record<string, unknown>>;
  subscribeEvents(
    onEvent: (event: Record<string, unknown>) => void,
    onError?: (error: unknown) => void,
  ): () => void;
}

export interface ViewBlock {
  type: "markdown" | "fields" | "code" | "table" | "callout";
  [key: string]: unknown;
}

export interface ViewPage {
  title: string;
  blocks: ViewBlock[];
}

export interface SelectOption {
  label: string;
  value: string;
  description?: string;
}

export interface FormField {
  id: string;
  label: string;
  kind?: "text" | "secret" | "boolean" | "select";
  defaultValue?: string;
  required?: boolean;
  options?: SelectOption[];
}

export type ActionOutcome =
  | { kind: "view"; title: string; pages: ViewPage[] }
  | {
      kind: "select";
      title: string;
      subtitle?: string;
      searchable?: boolean;
      items: SelectOption[];
      continuationToken: string;
    }
  | { kind: "confirm"; title: string; message: string; continuationToken: string }
  | {
      kind: "form";
      title: string;
      fields: FormField[];
      submitLabel?: string;
      continuationToken: string;
    }
  | { kind: "notify"; level: NotifyLevel; message: string };

export const outcomes: {
  view(title: string, pages: ViewPage[]): ActionOutcome;
  select(
    title: string,
    items: SelectOption[],
    continuationToken: string,
    options?: { subtitle?: string; searchable?: boolean },
  ): ActionOutcome;
  confirm(title: string, message: string, continuationToken: string): ActionOutcome;
  form(
    title: string,
    fields: FormField[],
    continuationToken: string,
    submitLabel?: string,
  ): ActionOutcome;
  notify(message: string, level?: NotifyLevel): ActionOutcome;
};

export interface ToolDisplayHint {
  summary?: string;
  badges?: Array<{ label: string; tone?: StatusTone }>;
  blocks?: ViewBlock[];
}

export interface ToolInvocationContext {
  host: HostClient;
  call: { sessionId?: number; turnId?: number; callId?: string };
  progress(message: string, percent?: number): void;
}

export interface ToolDefinition {
  name: string;
  description: string;
  inputSchema?: Record<string, unknown>;
  timeoutSecs?: number;
  effect?: DynamicToolEffect;
  executionClass?: DynamicToolExecution;
  riskClass?: DynamicToolRisk;
  displayFields?: string[];
  group?: string;
  handler(
    args: Record<string, unknown>,
    ctx: ToolInvocationContext,
  ): Promise<unknown> | unknown;
}

export interface ActionDefinition {
  id: string;
  title: string;
  input?: "none" | "text";
  placements?: Array<"slash" | "sidebar" | "status">;
  handler(
    request: Record<string, unknown>,
    ctx: { host: HostClient },
  ): Promise<ActionOutcome> | ActionOutcome;
}

export interface ContextSectionDefinition {
  kind: string;
  slot?: string;
  handler(
    request: Record<string, unknown>,
    ctx: { host: HostClient },
  ): Promise<string | null | undefined> | string | null | undefined;
}

export interface ExtensionDefinition {
  host?: HostClient;
  requireAuth?: boolean;
  tools?: ToolDefinition[];
  actions?: ActionDefinition[];
  contextSections?: ContextSectionDefinition[];
  prompt?: {
    slot?: "instructions" | "worldState" | "capabilities" | "memory";
    handler(
      request: Record<string, unknown>,
      ctx: { host: HostClient },
    ): Promise<string | null | undefined> | string | null | undefined;
  };
  hooks?: {
    beforeToolUse?: (
      request: Record<string, unknown>,
      ctx: { host: HostClient },
    ) => Promise<null | { deny: string }> | null | { deny: string };
    afterToolUse?: (
      request: Record<string, unknown>,
      ctx: { host: HostClient },
    ) => Promise<null | { context: string[] }> | null | { context: string[] };
    continuation?: (
      request: Record<string, unknown>,
      ctx: { host: HostClient },
    ) =>
      | Promise<null | "pass" | "stop" | { continue: string[] }>
      | null
      | "pass"
      | "stop"
      | { continue: string[] };
  };
  onStart?: (ctx: {
    host: HostClient;
    port: number;
    syncContributions: () => Promise<void>;
  }) => Promise<void> | void;
  onStop?: (ctx: { host: HostClient }) => Promise<void> | void;
}

export interface AgentExtensionRuntime {
  host: HostClient;
  buildSnapshot(): Record<string, unknown>;
  syncContributions(): Promise<void>;
  registerTool(tool: ToolDefinition): void;
  unregisterTool(name: string): void;
  registerAction(action: ActionDefinition): void;
  unregisterAction(id: string): void;
  createServer(): http.Server;
  start(options?: { port?: number; register?: boolean }): Promise<{
    port: number;
    server: http.Server;
    close: () => Promise<void>;
  }>;
}

export function defineAgentExtension(definition: ExtensionDefinition): AgentExtensionRuntime;
export function startAgentExtension(definition: ExtensionDefinition): Promise<{
  port: number;
  server: http.Server;
  close: () => Promise<void>;
}>;
