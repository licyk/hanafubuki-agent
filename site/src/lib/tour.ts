export interface PerchPoint {
  top: number;
  x: number;
  y: number;
  width: number;
  angle: number;
}

// Start fading a chapter only once the next one enters the viewport.
export function chapterPosition(pages: PerchPoint[], top: number, viewport: number): number {
  for (let i = 1; i < pages.length; i++) {
    const next = pages[i].top;
    if (next <= top) continue;
    const distance = Math.min(viewport, next - pages[i - 1].top);
    return i - Math.min(1, (next - top) / distance);
  }
  return pages.length - 1;
}

// Rotation and switching languages can both change the heights of earlier
// chapters. Preserve the reader's place even between two chapter links.
export function reflowTop(before: PerchPoint[], after: PerchPoint[], scroll: number) {
  const position = chapterPosition(before, scroll, Infinity);
  const index = Math.floor(position);
  const start = after[index].top;
  const next = after[index + 1];
  return next ? mix(start, next.top, position - index) : start + (scroll - before[index].top);
}

// A chapter can be taller than the window. Visit its bottom before stepping
// into the next one, and land on that same view on the way back.
export function pageTarget(
  pages: PerchPoint[],
  scroll: number,
  height: number,
  key: "PageUp" | "PageDown",
) {
  const top = Math.round(scroll);
  const starts = pages.map((page) => Math.round(page.top));
  if (key === "PageUp") {
    const previous = starts.reverse().find((start) => start < top);
    return previous === undefined ? undefined : Math.max(previous, top - height);
  }
  const next = starts.find((start) => start > top);
  if (next === undefined) return;
  const bottom = next - height;
  return top < bottom ? Math.min(bottom, top + height) : next;
}

function smooth(t: number) {
  t = Math.max(0, Math.min(1, t));
  return t * t * (3 - 2 * t);
}

function mix(a: number, b: number, t: number) {
  return a + (b - a) * t;
}

// Follow the same curve in both directions, from one illustration to the next.
export function flightAt(
  pages: PerchPoint[],
  position: number,
  scroll: number,
  width: number,
  height: number,
  stacked: boolean,
) {
  const index = Math.floor(position);
  const start = pages[index];
  const end = pages[index + 1];
  if (!end) return { ...start, turn: 0 };

  // In a single column the drawing is above the text. Take off as soon
  // as it scrolls, even when the text fills more than a screen.
  const t = stacked ? Math.max(0, (scroll - start.top) / (end.top - start.top)) : position - index;
  const arc = Math.sin(Math.PI * t) ** 2;
  const blend = smooth(t);

  // Skirt the right edge of the text on a phone. With two columns,
  // cross at the page boundary while the text moves out of the way.
  const turn = stacked ? smooth(t / 0.18) * smooth((0.58 - t) / 0.19) : 0;
  const y = stacked
    ? scroll + mix(mix(start.y - start.top, end.y - end.top, blend), height * 0.54, arc ** 2)
    : mix(mix(start.y, end.y, blend), end.top, arc);
  const crossing = Math.min(width * 0.55, height * 0.4);
  const span = mix(mix(start.width, end.width, blend), crossing, arc);
  return {
    x: mix(mix(start.x, end.x, blend), width * 0.875, turn),
    y,
    width: mix(span, width * 0.13, turn),
    angle: mix(start.angle, end.angle, blend) + arc * Math.sign(end.x - start.x) * 16 - turn * 36,
    turn,
  };
}
