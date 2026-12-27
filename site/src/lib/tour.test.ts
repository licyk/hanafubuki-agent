import { describe, expect, it } from "vitest";

import { chapterPosition, warpAt, pageTarget, reflowTop } from "@/lib/tour";

const chapters = [{ top: 0 }, { top: 800 }, { top: 2000 }];

describe("chapter travel", () => {
  it("leaves room to read an oversized chapter before the next transition", () => {
    expect(chapterPosition(chapters, 400, 800)).toBe(0.5);
    for (const top of [800, 1000, 1200]) {
      expect(chapterPosition(chapters, top, 800)).toBe(1);
    }
    expect(chapterPosition(chapters, 1600, 800)).toBe(1.5);
    expect(chapterPosition(chapters, 2000, 800)).toBe(2);
  });

  it("stays within the endpoints during overscroll and with a taller viewport", () => {
    expect(chapterPosition(chapters, -40, 900)).toBe(0);
    expect(chapterPosition(chapters, 400, 900)).toBe(0.5);
    expect(chapterPosition(chapters, 2450, 900)).toBe(2);
  });

  it("preserves anchors and progress through a chapter across a layout change", () => {
    const rotated = chapters.map((point, i) => ({ ...point, top: i * 450 }));
    expect(reflowTop(chapters, rotated, 800)).toBe(450);
    expect(reflowTop(chapters, rotated, 1400)).toBe(675);
    expect(reflowTop(rotated, chapters, 675)).toBe(1400);
    expect(reflowTop(chapters, rotated, 2020)).toBe(920);
  });

  it("pages through tall content in both directions without skipping its end", () => {
    const stops = [0, 800, 1200, 2000];
    for (let i = 1; i < stops.length; i++) {
      expect(pageTarget(chapters, stops[i - 1], 800, "PageDown")).toBe(stops[i]);
      expect(pageTarget(chapters, stops[i], 800, "PageUp")).toBe(stops[i - 1]);
    }
    expect(pageTarget(chapters, 0, 800, "PageUp")).toBeUndefined();
    expect(pageTarget(chapters, 2000, 800, "PageDown")).toBeUndefined();
  });

  it("accelerates between chapters and settles at every anchor", () => {
    for (let anchor = 0; anchor < 6; anchor++) {
      expect(warpAt(anchor)).toBeCloseTo(0);
      expect(warpAt(anchor + 0.5)).toBeCloseTo(1);
      expect(warpAt(anchor + 0.25)).toBeCloseTo(warpAt(anchor - 0.25));
    }
  });
});
