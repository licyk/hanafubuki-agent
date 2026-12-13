// The front and back wings hinge along the same diagonal fold. The smaller
// birds in the delegation scene and the static layout share this drawing.
export function CraneDrawing() {
  return (
    <svg aria-hidden="true" width="0" height="0" className="crane-definitions">
      <defs>
        <linearGradient id="paper-neck" x1="0" y1="0" x2=".78" y2="1">
          <stop stopColor="#ff7554" />
          <stop offset=".55" stopColor="#fa4934" />
          <stop offset="1" stopColor="#d32822" />
        </linearGradient>
        <linearGradient id="paper-fold" x1=".1" x2="1" y1=".7" y2=".4">
          <stop stopColor="#d62519" />
          <stop offset=".7" stopColor="#a81517" />
          <stop offset="1" stopColor="#700f18" />
        </linearGradient>
        <linearGradient id="paper-back" x1=".15" y1=".9" x2=".85" y2=".2">
          <stop stopColor="#a81316" />
          <stop offset=".32" stopColor="#e43021" />
          <stop offset="1" stopColor="#ff6041" />
        </linearGradient>
        <linearGradient id="paper-front" x1=".6" y1="0" x2=".2" y2=".92">
          <stop stopColor="#ff8261" />
          <stop offset=".24" stopColor="#ff6141" />
          <stop offset=".72" stopColor="#ef3922" />
          <stop offset="1" stopColor="#d6251b" />
        </linearGradient>
        <linearGradient id="paper-tip" x1="1" y1=".5" x2="0" y2=".7">
          <stop stopColor="#ff5c3b" />
          <stop offset="1" stopColor="#bd181c" />
        </linearGradient>
        <pattern
          id="paper-waves"
          patternUnits="userSpaceOnUse"
          width="40"
          height="20"
          patternTransform="rotate(-13)"
        >
          <path
            d="M0 20a20 20 0 0 1 40 0M5 20a15 15 0 0 1 30 0M10 20a10 10 0 0 1 20 0M15 20a5 5 0 0 1 10 0M20 0a20 20 0 0 0 40 0M25 0a15 15 0 0 0 30 0M30 0a10 10 0 0 0 20 0M35 0a5 5 0 0 0 10 0M-20 0a20 20 0 0 0 40 0M-15 0a15 15 0 0 0 30 0M-10 0a10 10 0 0 0 20 0M-5 0a5 5 0 0 0 10 0"
            stroke="#fff2b2"
            strokeWidth=".9"
            fill="none"
          />
        </pattern>
        <g id="folded-crane">
          <g className="far-wing">
            <path fill="url(#paper-back)" d="M275 347 503 8 491 328 370 385Z" />
            <path fill="url(#paper-waves)" opacity=".19" d="M275 347 503 8 364 349Z" />
            <path fill="#a81817" opacity=".52" d="M503 8 491 328 356 353Z" />
            <path fill="#ffb597" opacity=".7" d="M501 11 356 353 353 353Z" />
            <path fill="#fc7652" d="M275 347 503 8 281 344Z" />
          </g>
          <path fill="url(#paper-tip)" d="M384 350 789 154 482 380 343 407Z" />
          <path fill="url(#paper-fold)" d="M413 350 789 154 473 387Z" />
          <path fill="url(#paper-neck)" d="M456 350 789 154 473 393 407 423Z" />
          <path fill="#ffad82" d="M461 347 789 154 473 344Z" />
          <path fill="url(#paper-fold)" d="M139 160 334 318 367 389 275 347Z" />
          <path fill="url(#paper-neck)" d="M101 159 139 160 321 361 275 347Z" />
          <path fill="#ff9c78" d="M137 160 139 160 321 361Z" />
          <path fill="#a21319" d="M101 159 12 246 125 185Z" />
          <path fill="url(#paper-neck)" d="M12 246 101 159 139 160Z" />
          <path fill="#ffad88" d="M12 246 101 159 139 160 102 162Z" />
          <path fill="#8e1517" d="M275 347 391 265 507 306 407 424 323 415Z" />
          <path fill="#f54e2f" d="M275 347 391 265 376 348Z" />
          <path fill="url(#paper-fold)" d="M275 347 376 347 323 415Z" />
          <path fill="#ff9068" d="M275 347 391 265 374 309Z" />
          <path fill="#c11b16" d="M391 265 507 306 399 358Z" />
          <path fill="#ec301d" d="M391 265 399 358 374 309Z" />
          <path fill="#ffaf8e" d="M391 265 507 306 395 269 375 308Z" />
          <path fill="url(#paper-tip)" d="M323 415 507 306 407 424Z" />
          <g className="near-wing">
            <path fill="url(#paper-front)" d="M275 347 507 306 647 548Z" />
            <path fill="url(#paper-tip)" d="M275 347 431 357 647 548Z" />
            <path fill="url(#paper-waves)" opacity=".18" d="M275 347 431 357 647 548Z" />
            <path fill="#ff976d" d="M275 347 507 306 431 357Z" />
            <path fill="#ffb38b" d="M275 347 507 306 432 360 429 356 501 309Z" />
            <path fill="#ff986f" d="M430 355 647 548 431 359Z" />
            <path fill="#de271f" opacity=".58" d="M275 347 424 410 647 548Z" />
          </g>
        </g>
      </defs>
    </svg>
  );
}

export function PaperCrane() {
  return (
    <svg className="paper-crane" viewBox="0 0 800 560" aria-hidden="true">
      <use href="#folded-crane" />
    </svg>
  );
}

export function Perch({ angle }: { angle: number }) {
  return (
    <div className="perch" data-angle={angle} style={{ rotate: `${angle}deg` }}>
      <PaperCrane />
    </div>
  );
}
