import { useRouterState } from "@tanstack/react-router";
import { useLayoutEffect, useRef } from "react";
import { createStars } from "./tour/portal";

export function WarpOverlay() {
  const path = useRouterState({ select: (state) => state.location.pathname });
  const previous = useRef(path);
  const ref = useRef<HTMLCanvasElement>(null);
  useLayoutEffect(() => {
    const from = previous.current;
    previous.current = path;
    if (from === path || (isDocument(from) && isDocument(path))) return;
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const canvas = ref.current!;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const stars = createStars(3200);
    canvas.width = window.innerWidth;
    canvas.height = window.innerHeight;
    canvas.hidden = false;
    const start = performance.now();
    let frame = 0;
    function render(now: number) {
      const t = Math.max(0, (now - start) / 650);
      if (t >= 1) {
        canvas.hidden = true;
        return;
      }
      canvas.style.opacity = String(Math.min(1, (1 - t) * 1.8));
      ctx!.clearRect(0, 0, canvas.width, canvas.height);
      stars(ctx!, canvas.width, canvas.height, t * (2 - t), 1 - t * t);
      frame = requestAnimationFrame(render);
    }
    render(start);
    return () => {
      cancelAnimationFrame(frame);
      canvas.hidden = true;
    };
  }, [path]);
  return <canvas hidden ref={ref} aria-hidden="true" className="warp-overlay" />;
}

function isDocument(path: string) {
  return /\/docs(?:\/|$)/.test(path);
}
