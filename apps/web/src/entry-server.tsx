// SPDX-License-Identifier: Apache-2.0
// @refresh reload
import { createHandler, StartServer } from "@solidjs/start/server";
import { getRequestEvent } from "solid-js/web";

import { cspNonce } from "./csp";
import { isRuntimeFree } from "./routes-runtime";
import { hasToc } from "./shell/nav";
import { prePaintScript } from "./shell/theme";

/**
 * The path being rendered, or `""` when there is no request event.
 *
 * The fallback matters and is chosen to be the safe direction: an empty path matches no
 * runtime-free pattern, so an unknown context **hydrates**. Guessing wrong toward "no runtime"
 * would silently break interactivity; guessing wrong toward "runtime" costs bytes.
 */
function currentPath(): string {
  const event = getRequestEvent();
  if (!event) return "";
  try {
    return new URL(event.request.url).pathname;
  } catch {
    return "";
  }
}

/**
 * The shell's pre-paint script, built once per process. It is the same string on every page,
 * and it is a string rather than JSX so `src/shell/theme.test.ts` can hold its size and its
 * syntax without rendering anything.
 */
const PRE_PAINT = prePaintScript();

export default createHandler(() => (
  <StartServer
    document={({ assets, children, scripts }) => (
      <html lang="en" data-theme="dark">
        <head>
          <meta charset="utf-8" />
          <meta name="viewport" content="width=device-width, initial-scale=1" />
          {/*
            Declared, not defaulted: without a link tag every browser probes /favicon.ico, the
            404 lands in every page's console, and Lighthouse best-practices docks every route
            for it. SVG only — it scales, it themes, and nothing else requests the .ico path
            once this tag exists.
          */}
          <link rel="icon" href="/favicon.svg" type="image/svg+xml" />
          {/*
            The body face, fetched before the stylesheet asks for it. Geist Sans is on every
            page (Feature 025); the mono face is not preloaded — it sets numerals and the crumb,
            and `font-display: swap` with a metric-matched fallback means its late arrival moves
            nothing. Preloading one file and not the other is the cheaper of the two honest
            choices on a phone.
          */}
          <link
            rel="preload"
            href="/fonts/GeistSans-latin.woff2"
            as="font"
            type="font/woff2"
            crossorigin="anonymous"
          />
          {/*
            Dark is the ground state (Feature 025), written on `<html>` above. What runs here,
            before first paint and deliberately inline, is the PIN: a visitor's stored theme, and
            the app frame a person arranged for themselves on a desktop. A themed page that flashes the other theme first
            has failed, a frame that widens after load is a layout shift on every page, and an
            external file cannot beat the paint. See `src/shell/theme.ts` for the contract and
            its budget.

            Which is why it carries a nonce: the payment pages set a `script-src`, and being
            inline is exactly what that directive refuses. `undefined` — no attribute — on every
            response that carries no policy, which is most of them (see ~/csp).
          */}
          <script nonce={cspNonce() || undefined}>{PRE_PAINT}</script>
          {assets}
        </head>
        <body>
          <div id="app">{children}</div>
          {/*
            The hydration runtime, emitted per route.

            A runtime-free route omits it entirely — those 30 KB exist to make markup re-derivable
            on the client, which a page with nothing to operate does not need. The page is still
            LIVE: the patcher it loads is a separate ~1 KB file, and D64's requirement is about
            numbers moving, not about which framework is present.

            Unlisted routes keep it. See `routes-runtime.ts` for why the default points that way.
          */}
          {isRuntimeFree(currentPath()) ? null : scripts}
          {/*
            The frame's own controls (the theme, the menu drawer, fetching the app launcher), as a
            plain file with a 1 KB budget (`tools/build-live.mjs`), on every page, `defer` so it
            never competes with first paint. It is NOT the framework runtime and
            `check-runtime-free` does not count it: the frame works without a framework by design,
            on runtime-free and hydrating pages alike.
          */}
          <script src="/shell.js" defer />
          {/*
            The table of contents' position mark (ruling 3), on the pages that HAVE a table of
            contents and nowhere else: `hasToc` asks the function that draws the list, so a page
            cannot end up with the script and no list or the list and no script.

            Conditional because the alternative is charging every board for a file whose first
            statement is a query that finds nothing. `defer`, like the frame's: the list is
            complete server HTML and every row already works. This adds a mark to it, which is not
            worth a millisecond of first paint.
          */}
          {hasToc(currentPath()) ? <script src="/toc.js" defer /> : null}
        </body>
      </html>
    )}
  />
));
