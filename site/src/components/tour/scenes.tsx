import { BookOpen, Check, CodeXml, FileCode2, Plug, Puzzle, Terminal, Webhook } from "lucide-react";

import { useSiteCopy } from "@/lib/site-copy";

export function TerminalScene() {
  const copy = useSiteCopy().home.terminal;
  return (
    <div className="terminal-demo">
      <div className="terminal-title">
        <i />
        <i />
        <i />
        <span>~/project</span>
      </div>
      <div className="terminal-body">
        <p>
          <b>$</b> hanafubuki-agent
        </p>
        <p className="terminal-input">
          <b>›</b> {copy.prompt}
        </p>
        <div className="terminal-diff">
          <p>
            <FileCode2 /> src/list.ts
          </p>
          <p>− return items[0].id</p>
          <p>+ return items[0]?.id ?? null</p>
        </div>
        <p className="terminal-result">
          <Check /> {copy.result}
        </p>
        <p>
          <b>›</b> <span className="terminal-cursor" />
        </p>
      </div>
    </div>
  );
}

export function AgentsScene() {
  const copy = useSiteCopy().home.agents;
  return (
    <div className="workers">
      <strong>{copy.lead}</strong>
      {[copy.read, copy.review].map((task, i) => (
        <div key={task}>
          <span>0{i + 1}</span> {task}
          <Check />
        </div>
      ))}
    </div>
  );
}

export function SessionsScene() {
  const copy = useSiteCopy().home.sessions;
  return (
    <div className="session-log">
      <div className="session-title">
        <Terminal /> session 42
      </div>
      <ol>
        {[copy.start, copy.leave, copy.done, copy.return].map((label, i) => (
          <li key={label}>
            <span>{["10:02", "10:03", "10:14", "10:25"][i]}</span>
            {label}
          </li>
        ))}
      </ol>
      <code>
        <b>$</b> hanafubuki-agent resume --last
      </code>
    </div>
  );
}

const connections = [
  ["MCP", Plug],
  ["Skills", BookOpen],
  ["Plugins", Puzzle],
  ["Rust", CodeXml],
  ["exec", Terminal],
  ["Hooks", Webhook],
] as const;

export function IntegrateScene() {
  return (
    <div className="ports">
      {connections.map(([label, Icon]) => (
        <div key={label}>
          <Icon />
          {label}
        </div>
      ))}
    </div>
  );
}
