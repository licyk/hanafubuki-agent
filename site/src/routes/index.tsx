import { createFileRoute } from "@tanstack/react-router";
import Link from "fumadocs-core/link";
import {
  ArrowDown,
  ArrowRight,
  ArrowUp,
  ArrowUpRight,
  Download,
  Scan,
  SquareTerminal,
  Network,
  History,
  Blocks,
} from "lucide-react";

import PlatformInstall from "@/components/platform-install";
import { SiteHeader } from "@/components/site-header";
import {
  AgentsScene,
  IntegrateScene,
  SessionsScene,
  TerminalScene,
} from "@/components/tour/scenes";
import { Space } from "@/components/tour/space";
import { useJourney } from "@/components/tour/use-journey";
import { useDocumentMetadata } from "@/lib/document-metadata";
import { DEFAULT_LOCALE } from "@/lib/i18n";
import { getSiteCopy, useSiteCopy } from "@/lib/site-copy";

export const Route = createFileRoute("/")({
  head: () => {
    const copy = getSiteCopy(DEFAULT_LOCALE).home;
    return {
      meta: [{ title: copy.title }, { name: "description", content: copy.description }],
    };
  },
  component: Home,
});

const markers = [Scan, SquareTerminal, Network, History, Blocks, Download];
function Home() {
  const copy = useSiteCopy().home;
  const { tour, current, position } = useJourney();
  const { terminal, agents, sessions, integrate } = copy;
  useDocumentMetadata(copy);

  const features = [
    {
      id: "terminal",
      scene: <TerminalScene />,
      links: [
        [terminal.guide, "terminal-interface"],
        [terminal.permissions, "permissions"],
      ],
    },
    {
      id: "agents",
      scene: <AgentsScene />,
      links: [[agents.guide, "roles#subagents"]],
    },
    {
      id: "sessions",
      scene: <SessionsScene />,
      links: [
        [sessions.guide, "sessions#resume"],
        [sessions.remote, "app-server"],
      ],
    },
    {
      id: "integrate",
      scene: <IntegrateScene />,
      links: [
        [integrate.tools, "mcp"],
        [integrate.scripts, "exec"],
        [integrate.embed, "embedding"],
      ],
    },
  ] as const;
  const chapters = ["overview", ...features.map(({ id }) => id), "install"] as const;

  return (
    <div className="paged home">
      <SiteHeader chapter={chapters[current]} />
      <main className="tour" ref={tour}>
        <Space position={position} />
        <nav className="chapter-nav" aria-label={copy.sections}>
          {chapters.map((id, i) => {
            const Icon = markers[i];
            return (
              <a
                key={id}
                href={`#${id}`}
                aria-label={copy.chapters[id]}
                aria-current={i === current ? "step" : undefined}
              >
                <Icon size={19} strokeWidth={1.5} aria-hidden="true" />
                <small aria-hidden="true">0{i + 1}</small>
                <span>{copy.chapters[id]}</span>
              </a>
            );
          })}
        </nav>

        <section className="chapter" id="overview" aria-labelledby="home-title">
          <div className="chapter-copy">
            <div className="eyebrow">
              Open source <i /> Built with Rust
            </div>
            <h1 id="home-title">
              Hanafubuki <em>Agent</em>
            </h1>
            <p>{copy.description}</p>
            <div className="home-actions">
              <Link className="home-primary-link page-interactive" href="/docs/quick-start">
                {copy.quickStart}
                <ArrowRight className="page-interactive-part" aria-hidden="true" />
              </Link>
              <a className="home-secondary-link page-interactive" href="#install">
                <Download aria-hidden="true" />
                {copy.installation}
              </a>
            </div>
          </div>

          <a className="explore page-interactive" href="#terminal">
            <ArrowDown className="explore-arrow" aria-hidden="true" />
            {copy.scroll}
          </a>
        </section>

        {features.map(({ id, scene, links }, index) => {
          const text = copy[id];
          return (
            <section className="chapter" key={id} id={id} aria-labelledby={`${id}-title`}>
              <div className="chapter-copy">
                <div className="eyebrow">
                  0{index + 2} / {copy.chapters[id]}
                </div>
                <h2 id={`${id}-title`}>
                  {text.title[0]} <em>{text.title[1]}</em>
                </h2>
                <p>{text.body}</p>
                <div className="feature-links">
                  {links.map(([label, path]) => (
                    <Link className="page-interactive" key={path} href={`/docs/${path}`}>
                      {label}
                      <ArrowUpRight className="page-interactive-part" aria-hidden="true" />
                    </Link>
                  ))}
                </div>
              </div>
              <div className="instrument" aria-hidden="true">
                {scene}
              </div>
            </section>
          );
        })}

        <section className="chapter" id="install" aria-labelledby="install-title">
          <div className="chapter-copy">
            <div className="eyebrow">06 / {copy.chapters.install}</div>
            <h2 id="install-title">{copy.install.title}</h2>
            <PlatformInstall />
            <div className="home-actions">
              <Link className="home-primary-link page-interactive" href="/docs/quick-start">
                {copy.quickStart}
                <ArrowRight className="page-interactive-part" aria-hidden="true" />
              </Link>
              <Link className="home-secondary-link page-interactive" href="/download">
                {copy.install.options}
              </Link>
            </div>
          </div>

          <footer className="home-footer">
            <p suppressHydrationWarning>© {new Date().getFullYear()} licyk · GPL-3.0-only</p>
            <a href="#overview" className="page-interactive">
              {copy.back}
              <ArrowUp size={16} aria-hidden="true" />
            </a>
          </footer>
        </section>
      </main>
    </div>
  );
}
