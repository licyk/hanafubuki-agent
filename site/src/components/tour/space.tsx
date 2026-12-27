import { useEffect, useRef, useState, type RefObject } from "react";
import { Pause, Play } from "lucide-react";
import { useSiteCopy } from "@/lib/site-copy";
import { warpAt } from "@/lib/tour";
import { createDisk, createStars } from "./portal";

export function Space({ position }: { position: RefObject<number> }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [paused, setPaused] = useState(false);
  const toggle = useRef<() => void>(() => {});
  const copy = useSiteCopy().home;
  useEffect(() => {
    const canvas = ref.current!;
    const ctx = canvas.getContext("2d")!;
    let paused = false;
    const disk = createDisk();
    const motion = matchMedia("(prefers-reduced-motion: reduce)");
    const stars = createStars(2600);
    let frame = 0,
      time = 0,
      last = 0,
      px = 0,
      py = 0;
    function draw(now: number) {
      const w = canvas.clientWidth,
        h = canvas.clientHeight;
      const mobile = w <= 640 || w <= h;
      const progress = position.current;
      const moving = !paused && !motion.matches;
      if (moving) time += Math.min(0.05, (now - last) / 1000);
      last = now;
      const warp = motion.matches ? 0 : warpAt(progress);
      ctx.clearRect(0, 0, w, h);
      stars(ctx, w, h, motion.matches ? 0 : progress * 0.85 + time * 0.013, warp);
      const visibility = motion.matches ? Number(progress < 0.5) : Math.max(0, 1 - progress * 2);
      if (visibility) {
        const radius = mobile ? Math.min(w * 0.208, h * 0.1) : Math.min(w * 0.117, h * 0.208);
        ctx.save();
        if (!mobile) {
          ctx.beginPath();
          ctx.rect(w * 0.48, 0, w, h);
          ctx.clip();
        }
        ctx.translate(
          w * (mobile ? 0.5 : 0.758) + (moving ? px * 16 : 0),
          h * (mobile ? 0.255 : 0.49) + (moving ? py * 12 : 0),
        );
        disk(ctx, radius * (1 + warp), time, visibility);
        ctx.restore();
      }
      if (moving) frame = requestAnimationFrame(draw);
    }
    function refresh() {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(draw);
    }
    const observer = new ResizeObserver(() => {
      const ratio = window.devicePixelRatio;
      canvas.width = canvas.clientWidth * ratio;
      canvas.height = canvas.clientHeight * ratio;
      ctx.scale(ratio, ratio);
      refresh();
    });
    function point(e: PointerEvent) {
      px = e.clientX / window.innerWidth - 0.5;
      py = e.clientY / window.innerHeight - 0.5;
    }
    observer.observe(canvas);
    motion.addEventListener("change", refresh);
    window.addEventListener("pointermove", point);
    toggle.current = () => {
      paused = !paused;
      setPaused(paused);
      refresh();
    };
    function onScroll() {
      if (paused || motion.matches) refresh();
    }
    window.addEventListener("scroll", onScroll);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
      motion.removeEventListener("change", refresh);
      window.removeEventListener("pointermove", point);
      window.removeEventListener("scroll", onScroll);
    };
  }, [position]);
  return (
    <>
      <canvas className="cosmos" ref={ref} aria-hidden="true" />
      <button
        type="button"
        className="motion-switch page-interactive"
        onClick={() => toggle.current()}
        aria-pressed={paused}
        aria-label={paused ? copy.play : copy.pause}
        title={paused ? copy.play : copy.pause}
      >
        {paused ? <Play size={15} /> : <Pause size={15} />}
      </button>
    </>
  );
}
