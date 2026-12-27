export interface Chapter {
  top: number;
}
// Start fading a chapter only once the next one enters the viewport.
export function chapterPosition(pages: Chapter[], top: number, viewport: number): number {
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
export function reflowTop(before: Chapter[], after: Chapter[], scroll: number) {
  const position = chapterPosition(before, scroll, Infinity);
  const index = Math.floor(position);
  const start = after[index].top;
  const next = after[index + 1];
  return next
    ? start + (next.top - start) * (position - index)
    : start + (scroll - before[index].top);
}

// A chapter can be taller than the window. Visit its bottom before stepping
// into the next one, and land on that same view on the way back.
export function pageTarget(
  pages: Chapter[],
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

// Peak streak length occurs halfway between chapters, in both directions.
export function warpAt(position: number) {
  return Math.sin(position * Math.PI) ** 2;
}
