/**
 * The SDK against a real Agent.
 *
 * A stub would test the SDK against itself. These start the binary's own
 * `app-server` on a socket and drive it, so what is exercised is the protocol
 * the SDK claims to speak.
 */

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { Agent } from "../src/index.js";

/** The binary this repository builds, or where `HANAFUBUKI_AGENT` points. */
function binary(): string {
  return process.env.HANAFUBUKI_AGENT ?? "hanafubuki-agent";
}

/** Whether the binary can be run at all: without it, these tests skip. */
function available(): boolean {
  try {
    execFileSync(binary(), ["--version"], { stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

describe.skipIf(!available())("a session and a turn", () => {
  let directory: string;
  let agent: Agent;

  beforeAll(async () => {
    directory = mkdtempSync(join(tmpdir(), "hanafubuki-sdk-"));
    // A process this SDK owns: the test needs no daemon left running.
    agent = await Agent.connect(
      {
        command: binary(),
        args: [
          "--data-dir",
          join(directory, "data"),
          "app-server",
          "--transport",
          "stdio",
        ],
      },
      { cwd: directory },
    );
  });

  afterAll(() => {
    agent?.close();
    rmSync(directory, { recursive: true, force: true });
  });

  test("the Agent says what it is", () => {
    expect(agent.info().name).toBe("hanafubuki-agent");
    expect(agent.info().version.length).toBeGreaterThan(0);
  });

  test("a session is made, listed, and resumed by its id", async () => {
    const session = await agent.startSession();
    expect(session.id).toBeGreaterThan(0);
    const listed = await agent.listSessions();
    expect(listed.some((entry) => entry.sessionId === session.id)).toBe(true);
    const again = await agent.resumeSession(session.id);
    expect(again.id).toBe(session.id);
  });

  test("a turn streams events and ends with a final response", async () => {
    const session = await agent.startSession();
    const events: string[] = [];
    const streamed = session.runStreamed("Answer with the single word: pong");
    for await (const event of streamed) {
      events.push(event.kind.type);
    }
    // Whatever the model said, the stream ends with the turn's own terminal
    // event — that is the contract `run` is built on.
    expect(events.at(-1)).toBe("turn_completed");
    expect(events[0]).toBe("turn_started");
  }, 120_000);
});
