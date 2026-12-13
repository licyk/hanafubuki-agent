import { useEffect, useRef, useState } from "react";

import { chapterPosition, flightAt, pageTarget, reflowTop, type PerchPoint } from "@/lib/tour";

export function useFlight() {
  const tour = useRef<HTMLElement>(null);
  const [current, setCurrent] = useState(0);

  useEffect(() => {
    const root = tour.current!;
    const pages = Array.from(root.querySelectorAll<HTMLElement>(".chapter"));
    const sky = root.querySelector<HTMLElement>(".tour-sky")!;
    const crane = root.querySelector<HTMLElement>(".flight")!;
    const motion = window.matchMedia("(prefers-reduced-motion: reduce)");
    const stacked = window.matchMedia("(max-width: 640px), (orientation: portrait)");
    let perches: PerchPoint[] = [];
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
      const position = chapterPosition(perches, top, window.innerHeight);
      setCurrent(Math.round(position));
      if (motion.matches) return;

      const { x, y, width, angle, turn } = flightAt(
        perches,
        position,
        top,
        window.innerWidth,
        window.innerHeight,
        stacked.matches,
      );
      crane.style.transform = `translate3d(${x}px, ${y - top}px, 0) rotate(${angle}deg) scale(${width / 800})`;
      sky.style.setProperty("--journey", String(position));
      pages.forEach((page, i) => {
        const offset = Math.max(-1, Math.min(1, i - position));
        page.style.setProperty("--offset", String(offset));
        page.style.setProperty("--view", String(1 - Math.abs(offset)));
        page.style.setProperty("--turn", String(i === Math.floor(position) ? turn : 0));
      });
    }

    function measure() {
      const top = window.scrollY;
      const next = pages.map((page) => {
        const perch = page.querySelector<HTMLElement>(".perch")!;
        const rect = perch.getBoundingClientRect();
        return {
          top: page.getBoundingClientRect().top + top,
          x: rect.left + rect.width / 2,
          y: rect.top + rect.height / 2 + top,
          width: perch.offsetWidth,
          angle: Number(perch.dataset.angle),
        };
      });
      if (perches.some((page, i) => page.top !== next[i].top)) {
        pageDestination = undefined;
        window.scrollTo({ top: reflowTop(perches, next, lastTop), behavior: "instant" });
      }
      perches = next;
      cancelAnimationFrame(frame);
      draw();
      root.toggleAttribute("data-flying", !motion.matches);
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
      const top = pageTarget(perches, from, window.innerHeight, event.key);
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
      .querySelectorAll(".chapter, .chapter-copy, .chapter-art")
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

  return { tour, current };
}
