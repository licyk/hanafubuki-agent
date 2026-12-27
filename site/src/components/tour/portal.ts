// Radius is measured from the event horizon. Each stream has its own
// orbital velocity and expands until the next generation replaces it.
export function createDisk() {
  const colors = ["#ff299b", "#fb46bd", "#9955ff", "#539cff", "#ffe2fa"];
  const streams = colors.map((color, band) => ({
    color,
    particles: Array.from({ length: band === 4 ? 2800 : 6900 }, () => {
      const equatorial = Math.random() < 0.6;
      return {
        equatorial,
        phase: Math.random(),
        angle: Math.random() * 2 * Math.PI,
        speed: 0.026 + Math.random() * 0.054,
        tilt: (Math.random() + Math.random() - 1) * 0.16,
        size: 0.004 + Math.random() ** 3 * 0.013,
        spread: equatorial ? 2.45 : 1.04,
      };
    }),
  }));
  return (ctx: CanvasRenderingContext2D, radius: number, time: number, opacity: number) => {
    ctx.save();
    ctx.globalCompositeOperation = "lighter";
    ctx.rotate(-0.43 + 0.03 * Math.sin(time * 0.4));
    ctx.scale(radius, radius);
    for (const { color, particles } of streams) {
      ctx.fillStyle = color;
      for (const p of particles) {
        const phase = (p.phase + time * p.speed) % 1;
        const outward = p.equatorial ? phase ** 2 : phase ** 3;
        const a = p.angle + phase * (p.equatorial ? 5 : 3);
        const r = 1 + p.spread * outward;
        const x = Math.cos(a) * r;
        const y = Math.sin(a) * r * (p.equatorial ? 0.23 : 1) + p.tilt * (0.22 + outward);
        if (p.equatorial && y < 0 && x * x + y * y < 1) continue;
        const side = 0.5 + 0.5 * Math.sin(a + 1.15);
        const warm = color === "#ff299b" || color === "#fb46bd";
        const tint = color === "#ffe2fa" ? 0.8 : warm ? 1 - side * 0.86 : 0.15 + side * 0.85;
        ctx.globalAlpha = opacity * tint * (1 - outward) * Math.min(1, phase * 18);
        ctx.fillRect(x, y, p.size * (p.equatorial ? 1.55 : 1), p.size);
      }
    }
    ctx.restore();
  };
}

export function createStars(count: number) {
  const stars = Array.from({ length: count }, () => ({
    x: Math.random() * 2 - 1,
    y: Math.random() * 2 - 1,
    z: Math.random(),
  }));
  return (ctx: CanvasRenderingContext2D, w: number, h: number, depth: number, warp: number) => {
    ctx.save();
    ctx.translate(w / 2, h / 2);
    for (const star of stars) {
      const z = 1 - ((star.z + depth) % 1);
      const x = (w * star.x * 0.55) / z,
        y = (h * star.y * 0.55) / z;
      if (Math.abs(x) > w * 0.55 || Math.abs(y) > h * 0.55) continue;
      ctx.globalAlpha = Math.min(1, z * 5) * (0.16 + 0.27 * star.z + warp * 0.56);
      ctx.fillStyle = star.z < 0.25 ? "#ff82c9" : star.z < 0.55 ? "#a09aff" : "#f5eeff";
      const size = 0.48 + 0.48 / z;
      if (warp > 0.01) {
        ctx.strokeStyle = ctx.fillStyle;
        ctx.lineWidth = size * 0.7;
        ctx.beginPath();
        ctx.moveTo(x, y);
        ctx.lineTo(x * (1 - warp * 0.35), y * (1 - warp * 0.35));
        ctx.stroke();
      } else ctx.fillRect(x, y, size, size);
    }
    ctx.restore();
  };
}
