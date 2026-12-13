import type { CSSProperties } from "react";

import { CraneDrawing, PaperCrane } from "./crane";

// Scattered across three depths, with spaces left open for the typography.
const petals = [
  [2, 32, 14, 65],
  [7, 73, 20, 25],
  [13, 15, 12, 25],
  [25, 88, 12, 60],
  [36, 12, 17, 6],
  [40, 73, 22, 115],
  [46, 42, 9, 12],
  [50, 58, 24, 34],
  [52, 87, 14, 65],
  [57, 23, 23, 103],
  [61, 68, 13, 74],
  [62, 9, 10, 162],
  [66, 42, 13, 128],
  [70, 80, 29, 6],
  [76, 21, 12, 60],
  [80, 62, 18, 105],
  [85, 32, 24, 150],
  [89, 77, 11, 140],
  [91, 14, 18, 125],
  [96, 57, 32, 60],
  [98, 25, 10, 83],
  [4, 92, 29, 172],
];

export function Sky() {
  return (
    <div className="tour-sky" aria-hidden="true">
      <CraneDrawing />
      <div className="light-wash" />
      <img
        className="ridges"
        src={`${import.meta.env.BASE_URL}ridges.webp`}
        alt=""
        fetchPriority="high"
      />
      <div className="flight">
        <PaperCrane />
      </div>
      <div className="petals">
        {petals.map(([x, y, size, spin], i) => (
          <i
            key={x}
            style={
              {
                left: `${x}%`,
                top: `${y}%`,
                width: `${size}px`,
                "--start": `${spin}deg`,
                "--drift": `${(i % 5) * 22 + 35}px`,
                "--delay": `${-i * 1.7}s`,
              } as CSSProperties
            }
          />
        ))}
      </div>
    </div>
  );
}

export function Wind() {
  return (
    <svg className="wind" viewBox="0 0 680 580" aria-hidden="true">
      <g fill="none" stroke="currentColor">
        <ellipse cx="340" cy="290" rx="310" ry="132" transform="rotate(-24 340 290)" />
        <ellipse
          cx="340"
          cy="290"
          rx="340"
          ry="156"
          transform="rotate(-24 340 290)"
          strokeDasharray="2 6"
        />
        <path d="M45 507C153 486 564 154 602 47" strokeDasharray="60 12 2 12 238 22 40 110 20" />
      </g>
      <g fill="currentColor">
        <circle cx="57" cy="412" r="4" />
        <circle cx="525" cy="121" r="4" />
        <path d="m570 362 3 10 10 3-10 3-3 10-3-10-10-3 10-3Zm-457-168 2 7 7 2-7 2-2 7-2-7-7-2 7-2Z" />
      </g>
    </svg>
  );
}
