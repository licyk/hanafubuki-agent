/**
 * Where a line goes and where lines come from.
 *
 * The same frames travel over a socket and over a child process's pipes, so
 * the protocol above this file does not know which one it has. `Agent` picks
 * one and hands it here with a target:
 *
 * - `{ socket: "/path/to/app-server.sock" }` — a daemon on this machine.
 * - `{ command: "hanafubuki-agent", args: ["app-server", "--transport", "stdio"] }`
 *   — a process this SDK owns, which ends with the connection.
 *
 * A WebSocket target is not implemented yet: reaching a peer across a machine
 * is `/docs/remote-control-protocol`'s business today, and an SDK that
 * guessed at a URL's credential handling would be worse than one that says so.
 */

import { spawn, type ChildProcessWithoutNullStreams } from "node:child_process";
import { connect, type Socket } from "node:net";

/** A connection that carries newline-delimited frames. */
export interface Connection {
  /** Writes one frame, already serialised as a line. */
  write(line: string): void;
  /** Each line the far side wrote, in order. */
  lines(handler: (line: string) => void): void;
  /** Ends the connection; a child process is killed with it. */
  close(): void;
  /** Whether it is still open. */
  readonly open: boolean;
}

/** A process this SDK starts, and kills with the connection. */
export interface CommandTarget {
  command: string;
  args?: string[];
  env?: Record<string, string>;
}

/** A target: a daemon's socket, or a process this SDK starts. */
export type ConnectionTarget = { socket: string } | CommandTarget;

/** Opens `target`, refusing rather than hanging when it is not there. */
export async function connectTo(
  target: ConnectionTarget,
): Promise<Connection> {
  if ("socket" in target) {
    return await socketConnection(target.socket);
  }
  return processConnection(target);
}

async function socketConnection(path: string): Promise<Connection> {
  const socket: Socket = connect(path);
  await new Promise<void>((resolve, reject) => {
    socket.once("connect", () => resolve());
    socket.once("error", reject);
  });
  let open = true;
  let buffered = "";
  let handler: ((line: string) => void) | undefined;
  socket.setEncoding("utf8");
  socket.on("data", (chunk: string) => {
    buffered += chunk;
    let index = buffered.indexOf("\n");
    while (index >= 0) {
      const line = buffered.slice(0, index);
      buffered = buffered.slice(index + 1);
      if (line.trim().length > 0) {
        handler?.(line);
      }
      index = buffered.indexOf("\n");
    }
  });
  socket.on("close", () => {
    open = false;
  });
  return {
    write(line) {
      if (open) {
        socket.write(line);
      }
    },
    lines(receive) {
      handler = receive;
    },
    close() {
      open = false;
      socket.destroy();
    },
    get open() {
      return open;
    },
  };
}

function processConnection(target: CommandTarget): Connection {
  const child: ChildProcessWithoutNullStreams = spawn(
    target.command,
    target.args ?? [],
    { env: { ...process.env, ...(target.env ?? {}) }, stdio: "pipe" },
  );
  let open = true;
  let buffered = "";
  let handler: ((line: string) => void) | undefined;
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (chunk: string) => {
    buffered += chunk;
    let index = buffered.indexOf("\n");
    while (index >= 0) {
      const line = buffered.slice(0, index);
      buffered = buffered.slice(index + 1);
      if (line.trim().length > 0) {
        handler?.(line);
      }
      index = buffered.indexOf("\n");
    }
  });
  child.on("exit", () => {
    open = false;
  });
  return {
    write(line) {
      if (open) {
        child.stdin.write(line);
      }
    },
    lines(receive) {
      handler = receive;
    },
    close() {
      open = false;
      child.kill();
    },
    get open() {
      return open;
    },
  };
}
