/**
 * Drive the hanafubuki-agent from another application.
 *
 * ```ts
 * const agent = await Agent.connect({ socket: "/run/.../app-server.sock" });
 * const session = await agent.startSession();
 * const turn = await session.run("Diagnose the failing test");
 * console.log(turn.finalResponse);
 * ```
 *
 * The terms are the protocol's: a **session** is a conversation, and a **turn**
 * is one prompt and everything it caused. (The Codex SDK calls a session a
 * thread; that name is an alias here so a migration is a rename, not a
 * rewrite.)
 */

export { Agent, type AgentOptions, type ServerInfo } from "#agent";
export { Session, type Turn } from "#session";
export type { CommandTarget, ConnectionTarget } from "#connection";
export type {
  AgentEvent,
  AgentEventKind,
  ActionCatalog, ActionId, ExtensionReport,
  Frame,
  ResumeResult,
  SessionSnapshot,
  TranscriptItem,
  TurnSnapshot,
  TurnUsage,
} from "#protocol";
