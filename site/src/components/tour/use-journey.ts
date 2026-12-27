import { useEffect, useRef, useState } from "react";

import { chapterPosition, pageTarget, reflowTop, type Chapter } from "@/lib/tour";

export function useJourney() {
  const position = useRef(0);
  const tour = useRef<HTMLElement>(null);
  const [current, setCurrent] = useState(0);

  useEffect(() => {
    const root = tour.current!;
    const pages = Array.from(root.querySelectorAll<HTMLElement>(".chapter"));
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    let chapters: Chapter[] = [];
    let lastTop = window.scrollY;
    let pageDestination: number | undefined;
    let frame = 0;

    function draw() {
      frame = 0;
      const top = window.scrollY;
      lastTop = top;
      // WebKit can emit scrollend for a smooth scroll interrupted by the
      // next key. Keep counting keys until the new destination is reached.
      if (Math.round(top) === pageDestination) pageDestination = undefined;
      position.current = chapterPosition(chapters, top, window.innerHeight);
      setCurrent(Math.round(position.current));
      pages.forEach((page, i) => {
        const distance = i - position.current;
        page.toggleAttribute("data-away", !motion.matches && Math.abs(distance) > 0.5);
        page.style.setProperty(
          "--depth",
          String(motion.matches ? 0 : Math.max(-1, Math.min(1, distance))),
        );
      });
    }

    function measure() {
      const next = pages.map((page) => ({
        top: page.getBoundingClientRect().top + window.scrollY,
      }));
      if (chapters.some((page, i) => page.top !== next[i].top)) {
        pageDestination = undefined;
        window.scrollTo({ top: reflowTop(chapters, next, lastTop), behavior: "instant" });
      }
      chapters = next;
      cancelAnimationFrame(frame);
      draw();
      root.toggleAttribute("data-motion", !motion.matches);
    }

    function onScroll() {
      if (!frame) frame = requestAnimationFrame(draw);
    }

    function cancelPaging() {
      pageDestination = undefined;
    }

    function onPage(event: KeyboardEvent) {
      if (event.key !== "PageDown" && event.key !== "PageUp") return cancelPaging();
      if (
        event.defaultPrevented ||
        event.ctrlKey ||
        event.altKey ||
        event.metaKey ||
        event.shiftKey
      )
        return;
      // Leave the search dialog and mobile menu in charge of their keys.
      if (event.target !== document.body && !root.contains(event.target as Node)) return;
      const from = pageDestination ?? window.scrollY;
      const top = pageTarget(chapters, from, window.innerHeight, event.key);
      if (top === undefined) {
        if (pageDestination !== undefined) event.preventDefault();
        return;
      }
      event.preventDefault();
      pageDestination = top;
      window.scrollTo({ top });
    }

    measure();
    const observer = new ResizeObserver(measure);
    root
      .querySelectorAll(".chapter, .chapter-copy, .instrument")
      .forEach((item) => observer.observe(item));
    window.addEventListener("resize", measure);
    window.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("wheel", cancelPaging, { passive: true });
    window.addEventListener("pointerdown", cancelPaging);
    window.addEventListener("keydown", onPage);
    motion.addEventListener("change", measure);
    return () => {
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("resize", measure);
      window.removeEventListener("scroll", onScroll);
      window.removeEventListener("wheel", cancelPaging);
      window.removeEventListener("pointerdown", cancelPaging);
      window.removeEventListener("keydown", onPage);
      motion.removeEventListener("change", measure);
    };
  }, []);

  return { tour, current, position };
}
