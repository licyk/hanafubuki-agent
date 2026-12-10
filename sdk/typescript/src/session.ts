/**
 * One conversation: a prompt in, a turn's events out.
 *
 * A turn is started with `session/prompt` and finishes with an event:
 * `turn_completed`, `turn_cancelled` or `turn_failed`. `run` buffers the
 * whole thing and answers with the last message; `runStreamed` hands each
 * event over as it arrives, which is what an interface shows.
 */

import type { Agent } from "#agent";
import type { AgentEvent, TurnUsage } from "#protocol";

/** What a buffered turn came to. */
export interface Turn {
  /** The answer's text, as the model wrote it. */
  finalResponse: string;
  /** Every event the turn reported, in order. */
  events: AgentEvent[];
  /** What it cost, when the Agent reported it. */
  usage?: TurnUsage;
}

export class Session {
  readonly id: number;
  private readonly agent: Agent;
  /** The sequence this session has been read to, so a reconnect resumes here. */
  private through = 0;

  constructor(agent: Agent, id: number) {
    this.agent = agent;
    this.id = id;
  }

  /** Start implementation and return the target session and turn receipt. */
  async implementPlan(
    generation: number,
    revision: number,
    messageId: number,
    target: "current" | "fresh" = "current",
  ): Promise<{ sessionId: number; turnId: string; generation: number }> {
    return (await this.agent.call("session/implement-plan", {
      sessionId: this.id,
      generation,
      revision,
      messageId,
      target,
    })) as { sessionId: number; turnId: string; generation: number };
  }

  async run(text: string): Promise<Turn> {
    const events: AgentEvent[] = [];
    let finalResponse = "";
    let usage: TurnUsage | undefined;
    for await (const event of this.runStreamed(text)) {
      events.push(event);
      if (event.kind.type === "assistant_text_delta") {
        finalResponse += String(event.kind.delta ?? "");
      }
      if (event.kind.type === "history_committed" && event.kind.usage) {
        usage = event.kind.usage as TurnUsage;
      }
    }
    return { finalResponse, events, usage };
  }

  /**
   * Sends `text` and yields each event until the turn ends.
   *
   * The generator returns once `turn_completed`, `turn_cancelled` or
   * `turn_failed` arrives — the same three that end `exec --json`'s stream —
   * so a caller's `for await` finishes exactly when the work does.
   */
  async *runStreamed(text: string): AsyncGenerator<AgentEvent> {
    const queue: AgentEvent[] = [];
    let done = false;
    let failure: Error | undefined;
    let wake: (() => void) | undefined;
    const notify = () => {
      const resume = wake;
      wake = undefined;
      resume?.();
    };
    const unsubscribe = this.agent.onEvent((frame) => {
      if (frame.method !== "session.event") {
        return;
      }
      const params = frame.params as { event?: AgentEvent } | undefined;
      const event = params?.event;
      if (!event || event.sessionId !== this.id) {
        return;
      }
      if (typeof event.sequence === "number" && event.sequence <= this.through) {
        // Already handed on: a resume answer replays what was missed, and an
        // event the caller has seen must not appear twice.
        return;
      }
      if (typeof event.sequence === "number") {
        this.through = event.sequence;
      }
      queue.push(event);
      if (isTerminal(event)) {
        done = true;
      }
      notify();
    });
    try {
      await this.agent.call("session/prompt", {
        sessionId: this.id,
        contentBlocks: [{ type: "text", text }],
      });
      while (true) {
        const next = queue.shift();
        if (next) {
          yield next;
          if (isTerminal(next) && next.kind.type !== "turn_completed") {
            failure = new Error(describeEnd(next));
          }
          if (isTerminal(next)) {
            break;
          }
          continue;
        }
        if (done) {
          break;
        }
        await new Promise<void>((resolve) => {
          wake = resolve;
        });
      }
    } finally {
      unsubscribe();
    }
    if (failure) {
      throw failure;
    }
  }

  /** Stops the turn that is running. */
  async cancel(): Promise<void> {
    await this.agent.call("session/cancel", { sessionId: this.id });
  }

  /** The session as the Agent has it now, its turn's phase included. */
  async snapshot(): Promise<unknown> {
    return await this.agent.call("session/snapshot", { sessionId: this.id });
  }
}

function isTerminal(event: AgentEvent): boolean {
  return (
    event.kind.type === "turn_completed" ||
    event.kind.type === "turn_cancelled" ||
    event.kind.type === "turn_failed"
  );
}

function describeEnd(event: AgentEvent): string {
  const message = event.kind.message;
  return typeof message === "string" ? message : `the turn ended: ${event.kind.type}`;
}
