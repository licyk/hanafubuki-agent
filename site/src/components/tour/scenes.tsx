import { BookOpen, Check, CodeXml, FileCode2, Plug, Puzzle, Terminal, Webhook } from "lucide-react";

import { useSiteCopy } from "@/lib/site-copy";

import { PaperCrane, Perch } from "./crane";
import { Wind } from "./sky";

export function Opening() {
  return (
    <>
      <div className="sun" />
      <Wind />
      <Perch angle={-7} />
    </>
  );
}

export function TerminalScene() {
  const copy = useSiteCopy().home.terminal;
  return (
    <>
      <Perch angle={8} />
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
    </>
  );
}

export function AgentsScene() {
  const copy = useSiteCopy().home.agents;
  return (
    <>
      <svg className="branches" viewBox="0 0 500 400">
        <path pathLength="1" d="M250 144C250 212 100 144 100 237M250 144C250 212 400 144 400 237" />
        <circle cx="250" cy="144" r="4" />
        <circle cx="100" cy="237" r="4" />
        <circle cx="400" cy="237" r="4" />
      </svg>
      <Perch angle={-4} />
      <span className="lead-agent">{copy.lead}</span>
      <div className="child-agent">
        <PaperCrane />
        <span>{copy.read}</span>
      </div>
      <div className="child-agent">
        <PaperCrane />
        <span>{copy.review}</span>
      </div>
    </>
  );
}

export function SessionsScene() {
  const copy = useSiteCopy().home.sessions;
  return (
    <>
      <Perch angle={-12} />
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
    </>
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
    <>
      <Perch angle={5} />
      <div className="orbit">
        {connections.map(([label, Icon], i) => (
          <div className="connection" key={label} style={{ rotate: `${i * 60}deg` }}>
            <span style={{ rotate: `${-i * 60}deg` }}>
              <Icon />
              {label}
            </span>
          </div>
        ))}
      </div>
    </>
  );
}

export function Landing() {
  return (
    <>
      <Perch angle={12} />
      <div className="ripples">
        <i />
        <i />
        <i />
      </div>
    </>
  );
}
