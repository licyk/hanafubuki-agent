/**
 * The frames, and the payloads this SDK names.
 *
 * The protocol is JSON-RPC 2.0 with one object a line, declared once in
 * `hanafubuki-agent-app-server-protocol`. This file restates only what a
 * caller of the SDK touches; a method or a field it does not name is still
 * reachable through `Agent.call`, so an older SDK keeps working against a
 * newer Agent.
 */

/** One frame, as a line. */
export type Frame = Record<string, unknown>;

/** A request's id: a number here, since this client hands them out. */
export type RequestId = number;

/** What a session says about itself. */
export interface SessionSnapshot {
  sessionId: number;
  model: string;
  mode: "default" | "plan";
  /** What the Agent is doing right now, when it is doing anything. */
  turn?: TurnSnapshot | null;
  [key: string]: unknown;
}

export interface TurnSnapshot {
  id: string;
  phase: string;
  [key: string]: unknown;
}

/** One event of a session, as `session.event` carries it. */
export interface AgentEvent {
  sessionId: number;
  sequence: number;
  turnId?: string | null;
  kind: AgentEventKind;
  [key: string]: unknown;
}

/**
 * What happened. `type` is the Rust enum's discriminant, so a reader switches
 * on it and skips what it does not know — a new one may appear in any
 * release.
 */
export interface AgentEventKind {
  type: string;
  [key: string]: unknown;
}

/** A turn that finished, with what it cost. */
export interface TurnUsage {
  cumulativeInputTokens?: number;
  cumulativeOutputTokens?: number;
  contextConsumedTokens?: number;
  [key: string]: unknown;
}

/** An item of the turn's transcript, as `history/transcript` returns them. */
export interface TranscriptItem {
  itemId: number;
  content: unknown;
}

/** The answer to `session/resume`: the snapshot, and what was missed. */
export interface ResumeResult {
  snapshot: SessionSnapshot;
  events: AgentEvent[];
  nextSequence: number;
}

export interface ActionId {
  owner: string;
  localId: string;
}
export interface ActionCatalog {
  revision: number;
  actions: Array<{ id: ActionId; title: string; input: "none" | "text"; placements: string[]; statusField?: string; statusPages?: ExtensionReport["pages"] }>;
}
export interface ExtensionReport {
  title: string;
  pages: Array<{ title: string; rows: Array<{ label?: string; text: string }> }>;
}
