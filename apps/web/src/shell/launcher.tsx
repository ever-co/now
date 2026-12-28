// SPDX-License-Identifier: Apache-2.0
import { FIGURE } from "~/shell/ever-logo-paths";

/**
 * The Ever app launcher: the turning figure that opens the list of every Ever product, the one
 * every Ever site and app shares (`@ever-co/ui/app-switcher`).
 *
 * What is drawn here is only its button, as server HTML, so the logo is in the first byte of every
 * page and never appears late. `/switcher.js` (built from `src/live/switcher.js`) takes the button
 * over once the page has loaded, and draws the list. The markup must be the package's own, or the
 * script would draw the figure a second time: `launcher.ssr.test.tsx` compares the two.
 *
 * Without a script the figure is what it always was, the logo; the footer links Ever's home.
 */
export type LauncherPlace = "site" | "sidebar" | "header";

/** Ever Now's own pair of colours, on light and on dark (`EVER_APPS`' figure for `now`). */
const COLOURS = "--em-lf:#8F005D;--em-lt:#4D0030;--em-df:#FFC0DD;--em-dt:#FF7EC1";

export const LAUNCHER_LABEL = "Switch to another Ever platform or app";

export function Launcher(props: { readonly place: LauncherPlace }) {
  // The prefix `mountSwitcher` is given too, so the ids inside match (src/live/switcher.js).
  const id = () => `ever-sw-${props.place}-mark`;
  const { gradient } = FIGURE;
  return (
    <span class="launcher" data-launcher={props.place}>
      <button
        type="button"
        class="ever-sw-trigger"
        aria-label={LAUNCHER_LABEL}
        aria-haspopup="dialog"
        aria-expanded="false"
        data-state="closed"
      >
        <svg
          class="ever-mark"
          data-spin="true"
          data-app="now"
          width={FIGURE.size}
          height={FIGURE.size}
          viewBox={`0 0 ${FIGURE.width} ${FIGURE.height}`}
          fill="none"
          style={COLOURS}
          aria-hidden="true"
        >
          <defs>
            <path id={`${id()}-p`} fill-rule="evenodd" clip-rule="evenodd" d={FIGURE.d} />
            <linearGradient
              id={id()}
              x1={gradient.x1}
              y1={gradient.y1}
              x2={gradient.x2}
              y2={gradient.y2}
              gradientUnits="userSpaceOnUse"
            >
              <stop style="stop-color:var(--ever-mark-from,#8F005D)" />
              <stop offset="1" style="stop-color:var(--ever-mark-to,#4D0030)" />
            </linearGradient>
          </defs>
          <use href={`#${id()}-p`} fill="#fff" />
          <use href={`#${id()}-p`} fill={`url(#${id()})`} />
        </svg>
      </button>
    </span>
  );
}
