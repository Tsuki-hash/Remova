import { useId } from "react";

/** Decorative exploded view of the app grid on the home surface. */
export function AppStack({ variant = "apps" }: { variant?: "apps" | "drive" | "startup" | "report" | "window" | "cache" | "terminal" | "model" }) {
  const id = useId();
  return (
    <svg className="home-stack" viewBox="0 0 380 170" fill="none" aria-hidden="true">
      <defs>
        <linearGradient id={id + "-stack-tray"} x2="1" y2="1">
          <stop stopColor="#c6ebff" /><stop offset="1" stopColor="#518af3" />
        </linearGradient>
        <linearGradient id={id + "-stack-top"} x2="1" y2=".8">
          <stop stopColor="#fff" /><stop offset="1" stopColor="#bfdeff" />
        </linearGradient>
        <linearGradient id={id + "-stack-app"} x2=".7" y2="1">
          <stop stopColor="#70befd" /><stop offset="1" stopColor="#1d63eb" />
        </linearGradient>
        <linearGradient id={id + "-stack-lift"} x2="1" y2=".9">
          <stop stopColor="#75ffe0" /><stop offset="1" stopColor="#0bb2ae" />
        </linearGradient>
        <path id={id + "-stack-plane"} d="M-79-6 -12-39Q0-45 12-39L79-6Q91 0 79 6L12 39Q0 45-12 39L-79 6Q-91 0-79-6Z" />
        <path id={id + "-stack-tile"} d="M-28-4 -8-14Q0-18 8-14L28-4Q36 0 28 4L8 14Q0 18-8 14L-28 4Q-36 0-28-4Z" />
        <g id={id + "-stack-block"}>
          <use href={"#" + id + "-stack-tile"} y="7" fill="#184bba" />
          <use href={"#" + id + "-stack-tile"} y="4" fill="#2362cf" />
          <use href={"#" + id + "-stack-tile"} fill={`url(#${id}-stack-app)`} stroke="#9bd1ff" />
        </g>
      </defs>
      <g transform="translate(224 89)">
        <g stroke="currentColor" strokeWidth="1.2" opacity=".38">
          <path d="M-215 27h67l46-24m-57-63 83 42M-186 69l90-45m145 6 66 33h53M55-30l78-40M74-9h47l42-21" />
          <use href={"#" + id + "-stack-plane"} transform="translate(0 29) scale(1.3)" strokeDasharray="4 4" />
          <circle cx="-147" cy="27" r="3"/><circle cx="120" cy="-9" r="3"/>
        </g>
        <use href={"#" + id + "-stack-plane"} transform="translate(0 30) scale(1.06)" fill="#074ddd" opacity=".16" />
        <use href={"#" + id + "-stack-plane"} y="25" fill="#336ae0" />
        <use href={"#" + id + "-stack-plane"} y="20" fill={`url(#${id}-stack-tray)`} stroke="#e6f6ff" />
        <use href={"#" + id + "-stack-plane"} y="10" fill={`url(#${id}-stack-tray)`} stroke="#e6f6ff" />
        <use href={"#" + id + "-stack-plane"} y="4" fill="#75a9f9" />
        <use href={"#" + id + "-stack-plane"} fill={`url(#${id}-stack-top)`} stroke="white" />
        {variant === "window" || variant === "cache" || variant === "terminal" || variant === "model" ? <>
          {variant === "cache" ? <g>
            <path d="M-48 8v-57q0-6 6-6h24l10 9h45q6 0 6 6V8Z" fill="#235ed2" />
            <rect x="-45" y="-42" width="84" height="47" rx="5" fill="white" />
            <path d="m-49 6 8-38h91L43 9H-44Z" fill={`url(#${id}-stack-app)`} />
          </g> : <g transform="rotate(6)">
            <rect x="-58" y="-58" width="112" height="73" rx="9" fill={`url(#${id}-stack-top)`} stroke="#83beff" />
            <path d="M-46-48h1m6 0h1m6 0h1" stroke="#4192ff" strokeWidth="4" strokeLinecap="round" />
            <rect x="-52" y="-39" width="100" height="48" rx="5" fill={`url(#${id}-stack-app)`} />
            {variant === "terminal" ? <path d="m-23-26 12 11-12 11m18 0h21" stroke="white" strokeWidth="4" strokeLinecap="round" strokeLinejoin="round" />
              : variant === "model" ? <path d="m-5-34 5 14 15 5-15 5L-5 5l-5-15-15-5 15-5zM21-34v12m-6-6h12" stroke="white" strokeWidth="3" strokeLinejoin="round" />
              : <>
                <circle cx="-2" cy="-15" r="13" stroke="white" strokeWidth="3" />
                <path d="M-2-33v11m0 14V3m-18-18h11m14 0h11" stroke="white" strokeWidth="3" />
              </>}
          </g>}
          <circle cx="44" cy="-7" r="19" fill={`url(#${id}-stack-lift)`} stroke="white" />
          <path d="m36-7 6 6 10-11" stroke="white" strokeWidth="3" />
        </> : variant === "drive" ? <>
          <use href={"#" + id + "-stack-plane"} y="-7" fill="#1b60e6" />
          <use href={"#" + id + "-stack-plane"} y="-14" fill={`url(#${id}-stack-app)`} stroke="#b9e0ff" />
          <use href={"#" + id + "-stack-tile"} y="-38" fill="#06898c" />
          <use href={"#" + id + "-stack-tile"} y="-44" fill={`url(#${id}-stack-lift)`} />
          <path d="m-9-43 7 4 13-7" stroke="white" strokeWidth="3" />
        </> : variant === "startup" || variant === "report" ? <>
          {variant === "startup" ? <>
            <circle cy="-26" r="40" fill={`url(#${id}-stack-app)`} stroke="#fff" strokeWidth="2" />
            <path d="M0-48v19m-13-10a20 20 0 1 0 26 0" stroke="white" strokeWidth="4" strokeLinecap="round" />
          </> : <g transform="rotate(7)">
            <rect x="-35" y="-70" width="68" height="84" rx="10" fill={`url(#${id}-stack-top)`} stroke="#639cff" strokeWidth="2" />
            <path d="M-20-52H0m-20 14h40m-40 14h32m-32 14H3" stroke="#4184ef" strokeWidth="5" strokeLinecap="round" />
          </g>}
          <circle cx="37" cy="-5" r="19" fill={`url(#${id}-stack-lift)`} stroke="white" />
          <path d="m29-5 6 6 10-11" stroke="white" strokeWidth="3" />
        </> : <>
        <use href={"#" + id + "-stack-block"} x="-36" y="-6" />
        <use href={"#" + id + "-stack-block"} y="-24" />
        <use href={"#" + id + "-stack-block"} y="12" />
        <use href={"#" + id + "-stack-tile"} x="36" fill="#74a7f9" opacity=".55" />
        <path d="M5 1v-34m62 34v-34M36 16v-34" stroke="#159cba" strokeDasharray="3 4" />
        <use href={"#" + id + "-stack-tile"} x="36" y="-29" fill="#09869b" />
        <use href={"#" + id + "-stack-tile"} x="36" y="-33" fill="#17adbd" />
        <use href={"#" + id + "-stack-tile"} x="36" y="-36" fill={`url(#${id}-stack-lift)`} stroke="#b8fff8" />
        <path d="M24-36h24m-12-6 12 6-12 6" stroke="#fff" strokeWidth="3" strokeLinecap="round" strokeLinejoin="round" />
        </>}
        <g fill="currentColor">
          <path d="M-94-52l3 9 9 3-9 3-3 9-3-9-9-3 9-3zm189 63 2 6 6 2-6 2-2 6-2-6-6-2 6-2z" />
          <circle cx="-120" cy="-16" r="3" /><circle cx="94" cy="-49" r="3" />
        </g>
      </g>
    </svg>
  );
}
