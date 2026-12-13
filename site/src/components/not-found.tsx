import { DefaultNotFound } from "fumadocs-ui/layouts/home/not-found";

import { SiteHeader } from "@/components/site-header";

export function NotFound() {
  return (
    <div className="paged flex flex-1 flex-col">
      <SiteHeader />
      <main className="flex flex-1">
        <DefaultNotFound />
      </main>
    </div>
  );
}
