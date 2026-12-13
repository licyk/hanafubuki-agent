/**
 * The SDK against a real Agent.
 *
 * A stub would test the SDK against itself. These start the binary's own
 * `app-server` on a socket and drive it, so what is exercised is the protocol
 * the SDK claims to speak.
 */

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { rejects } from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { existsSync, mkdtempSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { Agent } from "#index";

/** The binary this repository builds, or where `HANAFUBUKI_AGENT` points. */
function binary(): string {
  return process.env.HANAFUBUKI_AGENT ?? "hanafubuki-agent";
}

/** An absent local install may skip the suite. A configured binary must work. */
function available(): boolean {
  try {
    execFileSync(binary(), ["--version"], { stdio: "ignore" });
    return true;
  } catch (error) {
    if (process.env.HANAFUBUKI_AGENT !== undefined) throw error;
    return false;
  }
}

/**
 * Whether a model can actually answer.
 *
 * A session needs a Provider configured, so the runner gets one pointed at
 * nothing — that is what lets the protocol tests run. A *turn* needs a model
 * that replies, which a runner has no way to reach, so that one test is
 * skipped there. `HANAFUBUKI_SDK_MODEL` names a model that does answer when a
 * machine has one.
 */
function modelsAvailable(): boolean {
  const answered = process.env.HANAFUBUKI_SDK_MODEL;
  return typeof answered === "string" && answered.length > 0;
}

// A Windows temp path may use an 8.3 alias for the server's long path.
function directoryId(path: string) {
  const { dev, ino } = statSync(path, { bigint: true });
  return { dev, ino };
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

  test("lists user actions and rejects an unknown action", async () => {
    const catalog = await agent.listExtensions();
    expect(Array.isArray(catalog.actions)).toBe(true);
    // Bun's toThrow matcher can block the pipe that delivers the rejection on Windows.
    await rejects(
      agent.invokeExtension(catalog.revision, { owner: "missing", localId: "missing" }),
      /unknown action/,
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
    const initial = await agent.startSession();
    const initialRoots = await agent.call("fs/roots", { sessionId: initial.id }) as { roots: string[] };
    expect(directoryId(initialRoots.roots[0]!)).toEqual(directoryId(directory));
    const workspace = mkdtempSync(join(directory, "workspace-"));
    expect(directoryId(workspace)).not.toEqual(directoryId(directory));
    const session = await agent.startSession({ model: "initial-model", workspaceRoots: [workspace] });
    expect(await session.snapshot()).toMatchObject({ model: "initial-model" });
    const roots = await agent.call("fs/roots", { sessionId: session.id }) as { roots: string[] };
    expect(directoryId(roots.roots[0]!)).toEqual(directoryId(workspace));
    expect(session.id).toBeGreaterThan(0);
    const listed = await agent.listSessions();
    expect(listed.some((entry) => entry.sessionId === session.id)).toBe(true);
    const started = await agent.listSessions({ withTurns: true });
    expect(started.some((entry) => entry.sessionId === session.id)).toBe(false);
    const again = await agent.resumeSession(session.id);
    expect(again.id).toBe(session.id);
  });

  test.skipIf(!modelsAvailable())("a turn streams events and ends with a final response", async () => {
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
    const started = await agent.listSessions({ withTurns: true });
    expect(started.some((entry) => entry.sessionId === session.id)).toBe(true);
  }, 120_000);
});

/**
 * The path a host on this machine takes: a daemon's control socket.
 *
 * The child-process target and this one share `Agent`, but not the code that
 * carries the lines — a `net.Socket` splits them differently from a pipe, and
 * only a test on this path exercises that.
 */
describe.skipIf(!available())("a session at a socket", () => {
  let directory: string;
  let server: ReturnType<typeof spawn>;
  let agent: Agent;

  beforeAll(async () => {
    directory = mkdtempSync(join(tmpdir(), "hanafubuki-sdk-socket-"));
    const path = join(directory, "s", "agent.sock");
    server = spawn(
      binary(),
      [
        "--data-dir",
        join(directory, "data"),
        "app-server",
        "--transport",
        "socket",
        "--socket-path",
        path,
      ],
      { stdio: "ignore" },
    );
    const deadline = Date.now() + 30_000;
    while (!existsSync(path)) {
      if (Date.now() > deadline) {
        throw new Error("the socket was never bound");
      }
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    agent = await Agent.connect({ socket: path }, { cwd: directory });
  });

  afterAll(() => {
    agent?.close();
    server?.kill();
    rmSync(directory, { recursive: true, force: true });
  });

  test("a session is made over a socket", async () => {
    expect(agent.info().name).toBe("hanafubuki-agent");
    const session = await agent.startSession();
    expect(session.id).toBeGreaterThan(0);
    const listed = await agent.listSessions();
    expect(listed.length).toBeGreaterThan(0);
  });
});
