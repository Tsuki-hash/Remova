/** Decorative exploded view of the app grid on the home surface. */
export function AppStack() {
  return (
    <svg className="home-stack" viewBox="0 0 380 170" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id="stack-tray" x2="1" y2="1">
          <stop stopColor="#c6ebff" /><stop offset="1" stopColor="#518af3" />
        </linearGradient>
        <linearGradient id="stack-top" x2="1" y2=".8">
          <stop stopColor="#fff" /><stop offset="1" stopColor="#bfdeff" />
        </linearGradient>
        <linearGradient id="stack-app" x2=".7" y2="1">
          <stop stopColor="#70befd" /><stop offset="1" stopColor="#1d63eb" />
        </linearGradient>
        <linearGradient id="stack-lift" x2="1" y2=".9">
          <stop stopColor="#75ffe0" /><stop offset="1" stopColor="#0bb2ae" />
        </linearGradient>
        <path id="stack-plane" d="M-79-6 -12-39Q0-45 12-39L79-6Q91 0 79 6L12 39Q0 45-12 39L-79 6Q-91 0-79-6Z" />
        <path id="stack-tile" d="M-28-4 -8-14Q0-18 8-14L28-4Q36 0 28 4L8 14Q0 18-8 14L-28 4Q-36 0-28-4Z" />
        <g id="stack-block">
          <use href="#stack-tile" y="7" fill="#184bba" />
          <use href="#stack-tile" y="4" fill="#2362cf" />
          <use href="#stack-tile" fill="url(#stack-app)" stroke="#9bd1ff" />
        </g>
      </defs>
      <g transform="translate(224 89)">
        <g stroke="currentColor" strokeWidth="1.2" opacity=".38">
          <path d="M-215 27h67l46-24m-57-63 83 42M-186 69l90-45m145 6 66 33h53M55-30l78-40M74-9h47l42-21" />
          <use href="#stack-plane" transform="translate(0 29) scale(1.3)" strokeDasharray="4 4" />
          <circle cx="-147" cy="27" r="3"/><circle cx="120" cy="-9" r="3"/>
        </g>
        <use href="#stack-plane" transform="translate(0 30) scale(1.06)" fill="#074ddd" opacity=".16" />
        <use href="#stack-plane" y="25" fill="#336ae0" />
        <use href="#stack-plane" y="20" fill="url(#stack-tray)" stroke="#e6f6ff" />
        <use href="#stack-plane" y="10" fill="url(#stack-tray)" stroke="#e6f6ff" />
        <use href="#stack-plane" y="4" fill="#75a9f9" />
        <use href="#stack-plane" fill="url(#stack-top)" stroke="white" />
        <use href="#stack-block" x="-36" y="-6" />
        <use href="#stack-block" y="-24" />
        <use href="#stack-block" y="12" />
        <use href="#stack-tile" x="36" fill="#74a7f9" opacity=".55" />
        <path d="M5 1v-34m62 34v-34M36 16v-34" stroke="#159cba" strokeDasharray="3 4" />
        <use href="#stack-tile" x="36" y="-29" fill="#09869b" />
        <use href="#stack-tile" x="36" y="-33" fill="#17adbd" />
        <use href="#stack-tile" x="36" y="-36" fill="url(#stack-lift)" stroke="#b8fff8" />
        <path d="M24-36h24m-12-6 12 6-12 6" stroke="#fff" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" />
        <g fill="currentColor">
          <path d="M-94-52l3 9 9 3-9 3-3 9-3-9-9-3 9-3zm189 63 2 6 6 2-6 2-2 6-2-6-6-2 6-2z" />
          <circle cx="-120" cy="-16" r="3" /><circle cx="94" cy="-49" r="3" />
        </g>
      </g>
    </svg>
  );
}
