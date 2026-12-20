import { memo, useEffect, useRef } from "react";

// The three arches echo design/logo.svg. Only the light represents SSH.
// Separate lanes point towards the viewer (receive) and towards the exit (send).
export default memo(function TunnelScene({ phase, receiving, sending }: {
  phase: string; receiving: boolean; sending: boolean;
}) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const node = box.current!;
    const observer = new IntersectionObserver(([entry]) => node.toggleAttribute("data-away", !entry.isIntersecting));
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  return <div ref={box} className="tunnelScene" data-phase={phase} aria-hidden="true">
    <svg viewBox="0 0 640 300" preserveAspectRatio="xMaxYMax meet" focusable="false">
      <defs>
        <linearGradient id="horizon">
          <stop stopColor="var(--sky)"/><stop offset="1" stopColor="var(--sky)" stopOpacity="0"/>
        </linearGradient>
        <linearGradient id="stone" x2=".8" y2="1">
          <stop stopColor="var(--arch-rim)"/><stop offset="1" stopColor="var(--arch-shade)"/>
        </linearGradient>
        <linearGradient id="road" x2="0" y2="1">
          <stop stopColor="#18283f"/><stop offset="1" stopColor="var(--road)"/>
        </linearGradient>
        <linearGradient id="beam" x2="0" y2="1">
          <stop stopColor="#fff4cc"/><stop offset=".46" stopColor="#ffd18c" stopOpacity=".42"/>
          <stop offset="1" stopColor="#ffd18c" stopOpacity="0"/>
        </linearGradient>
        <radialGradient id="portal">
          <stop stopColor="#ffdc99" stopOpacity=".96"/><stop offset=".45" stopColor="#f4b672" stopOpacity=".44"/>
          <stop offset="1" stopColor="#efb170" stopOpacity="0"/>
        </radialGradient>
        <path id="pine" d="M0 0 -3 13 -1 12 -6 21 -3 20 -9 31 -4 30 -11 43H11L4 30 9 31 3 20 6 21 1 12 3 13Z"/>
        <g id="grove">
          <use href="#pine" transform="translate(0 10) scale(.8)"/>
          <use href="#pine" x="11"/><use href="#pine" transform="translate(20 18) scale(.6)"/>
          <use href="#pine" transform="translate(28 9) scale(.85)"/>
          <use href="#pine" transform="translate(40 14) scale(.7)"/>
        </g>
      </defs>
      <circle cx="238" cy="93" r="31" fill="var(--sky-disc)"/>
      <path d="M12 164 93 131 112 131 158 103 189 121 213 114 262 134 335 90 367 89 439 43 463 51 480 42 566 98 612 75 640 87V300H12Z" fill="var(--ridge-far)"/>
      <path d="m285 123 50-33 32-1 72-46-18 25-32 19-9 12-51 9-16 13zm170-64 25-17 86 56-46-17-25-3-19-20-10 6z" fill="var(--sky-disc)" opacity=".6"/>
      <path d="M0 178 121 154 187 170 296 125 349 130 418 97 457 120 534 91 580 101 640 69V300H0Z" fill="var(--ridge-mid)"/>
      <path d="M0 205 79 183 164 191 235 167 316 147 420 146 487 119 539 127 640 95V300H0Z" fill="var(--ridge-near)"/>
      <path d="M0 228 171 211 231 196 292 160 343 151 439 144 524 158 606 129 640 130V300H0Z" fill="var(--forest)"/>
      <g fill="var(--forest)">
        <use href="#grove" transform="translate(162 180) scale(.8)"/>
        <use href="#grove" transform="translate(184 167) scale(.92)"/>
        <use href="#grove" transform="translate(220 155)"/>
        <use href="#grove" transform="translate(261 150) scale(.75)"/>
        <use href="#grove" transform="translate(490 125) scale(.86)"/>
        <use href="#grove" transform="translate(525 102) scale(1.3)"/>
        <use href="#grove" transform="translate(570 104) scale(.9)"/>
        <use href="#grove" transform="translate(600 74) scale(1.45)"/>
      </g>
      <path d="M0 242 103 236 145 227 177 218 206 205 232 184 246 189 276 166 303 162 356 139 487 135 543 178 572 149 601 161 640 139V300H0Z" fill="var(--foreground)"/>
      <g fill="var(--foreground)">
        <use href="#grove" transform="translate(232 136) scale(1.34)"/>
        <use href="#grove" transform="translate(544 140) scale(1.1)"/>
        <use href="#grove" transform="translate(592 96) scale(1.85)"/>
      </g>
      <path d="M281 233v-57a122 122 0 0 1 244 0v57Z" fill="url(#stone)"/>
      <path d="M300 233v-55a103 103 0 0 1 206 0v55Z" fill="#192b42"/>
      <path d="M315 233v-49a88 88 0 0 1 176 0v49Z" fill="var(--arch-mid)"/>
      <path d="M328 233v-45a75 75 0 0 1 150 0v45Z" fill="#132339"/>
      <path d="M347 233v-31a56 56 0 0 1 112 0v31Z" fill="#4a637e"/>
      <path d="M356 233v-29a47 47 0 0 1 94 0v29Z" fill="#0f1d30"/>
      <path d="M386 219v-13a17 17 0 0 1 34 0v13Z" fill="#526781"/>
      <path d="m0 300 281-67 105-14h34l105 14 115 33v34Z" fill="url(#road)"/>
      <path d="m0 300 281-67 105-14m34 0 105 14 115 33" fill="none" stroke="var(--arch-mid)" strokeWidth="2"/>
      <path d="m395 219-218 81m234-81 218 81" stroke="#90a5bb" opacity=".48" strokeWidth="1.5"/>
      <g className="exitLamp">
        <circle cx="403" cy="215" r="78" fill="url(#portal)"/>
        <path d="m170 300 216-81h34l216 81Z" fill="url(#beam)"/>
        <path d="M386 219v-13a17 17 0 0 1 34 0v13Z" fill="#fff5d8"/>
      </g>
      {receiving && <g className="lane receive"><path d="m395 219-32 12" stroke="#c5e8ff"/></g>}
      {sending && <g className="lane send"><path d="m411 219 32 12" stroke="#ffda9d"/></g>}
      <rect width="190" height="300" fill="url(#horizon)"/>
    </svg>
  </div>;
});
