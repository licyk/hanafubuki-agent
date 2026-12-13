import { describe, expect, it } from "vitest";

import { chapterPosition, flightAt, pageTarget, reflowTop } from "@/lib/tour";

const perches = [
  { top: 0, x: 780, y: 400, width: 480, angle: -7 },
  { top: 800, x: 430, y: 995, width: 160, angle: 8 },
  { top: 2000, x: 780, y: 2210, width: 190, angle: -4 },
];

describe("chapter travel", () => {
  it("leaves room to read an oversized chapter before the next flight", () => {
    expect(chapterPosition(perches, 400, 800)).toBe(0.5);
    for (const top of [800, 1000, 1200]) {
      expect(chapterPosition(perches, top, 800)).toBe(1);
    }
    expect(chapterPosition(perches, 1600, 800)).toBe(1.5);
    expect(chapterPosition(perches, 2000, 800)).toBe(2);
  });

  it("stays within the endpoints during overscroll and with a taller viewport", () => {
    expect(chapterPosition(perches, -40, 900)).toBe(0);
    expect(chapterPosition(perches, 400, 900)).toBe(0.5);
    expect(chapterPosition(perches, 2450, 900)).toBe(2);
  });

  it("preserves anchors and progress through a chapter across a layout change", () => {
    const rotated = perches.map((point, i) => ({ ...point, top: i * 450 }));
    expect(reflowTop(perches, rotated, 800)).toBe(450);
    expect(reflowTop(perches, rotated, 1400)).toBe(675);
    expect(reflowTop(rotated, perches, 675)).toBe(1400);
    expect(reflowTop(perches, rotated, 2020)).toBe(920);
  });

  it("pages through tall content in both directions without skipping its end", () => {
    const stops = [0, 800, 1200, 2000];
    for (let i = 1; i < stops.length; i++) {
      expect(pageTarget(perches, stops[i - 1], 800, "PageDown")).toBe(stops[i]);
      expect(pageTarget(perches, stops[i], 800, "PageUp")).toBe(stops[i - 1]);
    }
    expect(pageTarget(perches, 0, 800, "PageUp")).toBeUndefined();
    expect(pageTarget(perches, 2000, 800, "PageDown")).toBeUndefined();
  });

  it.each([false, true])("meets each illustration from both sides (stacked: %s)", (stacked) => {
    for (const { top, x, y, angle, width } of perches) {
      for (const offset of [-0.001, 0, 0.001]) {
        const position = chapterPosition(perches, top + offset, 800);
        const point = flightAt(perches, position, top + offset, 1100, 800, stacked);
        expect(point.x).toBeCloseTo(x);
        expect(point.y).toBeCloseTo(y);
        expect(point.width).toBeCloseTo(width);
        expect(point.angle).toBeCloseTo(angle);
      }
    }
  });

  it("keeps the crane in view while the phone user reads a long chapter", () => {
    for (const scroll of [950, 1100, 1250, 1500]) {
      const position = chapterPosition(perches, scroll, 800);
      const point = flightAt(perches, position, scroll, 390, 800, true);
      expect(point.y - scroll).toBeGreaterThan(0);
      expect(point.y - scroll).toBeLessThan(800);
    }
  });
});
