import Link from "fumadocs-core/link";
import { useI18n } from "fumadocs-ui/contexts/i18n";
import { useSearchContext } from "fumadocs-ui/contexts/search";
import { ArrowUpRight, Languages, Menu, Search, X } from "lucide-react";

import ThemeToggle from "@/components/theme-toggle";
import { REPOSITORY_URL, SiteBrand } from "@/lib/layout.shared";
import { type SiteCopy, useSiteCopy, useSiteLocale } from "@/lib/site-copy";

export function SiteHeader({ chapter }: { chapter?: keyof SiteCopy["home"]["chapters"] }) {
  const { nav } = useSiteCopy();
  const locale = useSiteLocale();
  const { onChange } = useI18n();
  const { setOpenSearch } = useSearchContext();
  const start = chapter ? "#overview" : "/";

  return (
    <header className="site-header">
      <div className="site-bar">
        <Link className="site-home-link" href={start}>
          <SiteBrand />
        </Link>
        <nav
          id="site-links"
          aria-label={nav.label}
          popover="auto"
          onClick={(event) => event.currentTarget.hidePopover?.()}
        >
          <Link
            className="page-interactive"
            href={start}
            aria-current={chapter === "overview" ? "location" : undefined}
          >
            {nav.home}
          </Link>
          <Link
            className="page-interactive"
            href={chapter ? "#terminal" : "/#terminal"}
            aria-current={
              chapter && chapter !== "overview" && chapter !== "install" ? "location" : undefined
            }
          >
            {nav.features}
          </Link>
          <Link className="page-interactive" href="/download">
            {nav.download}
          </Link>
          <Link className="page-interactive" href="/docs">
            {nav.docs}
          </Link>
          <Link className="page-interactive" href={REPOSITORY_URL}>
            GitHub <ArrowUpRight aria-hidden="true" size={14} />
          </Link>
          <button
            className="site-menu"
            popoverTarget="site-links"
            popoverTargetAction="hide"
            type="button"
            aria-label={nav.close}
          >
            <X aria-hidden="true" />
          </button>
        </nav>
        <div className="site-tools">
          <button
            type="button"
            className="page-interactive"
            title={nav.search}
            aria-label={nav.search}
            onClick={() => setOpenSearch(true)}
          >
            <Search aria-hidden="true" />
          </button>
          <button
            type="button"
            className="page-interactive"
            title={nav.language}
            aria-label={nav.language}
            onClick={() => onChange?.(locale === "zh-CN" ? "en" : "zh-CN")}
          >
            <Languages aria-hidden="true" />
          </button>
          <ThemeToggle />
          <button
            className="site-menu"
            popoverTarget="site-links"
            type="button"
            aria-label={nav.label}
          >
            <Menu aria-hidden="true" />
          </button>
        </div>
      </div>
    </header>
  );
}
