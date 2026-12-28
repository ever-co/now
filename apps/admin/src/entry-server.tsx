// SPDX-License-Identifier: Apache-2.0
// @refresh reload
import { createHandler, StartServer } from "@solidjs/start/server";

/**
 * The document shell.
 *
 * Two differences from `apps/web`'s, both because the audience is different:
 *
 * - **The hydration runtime always ships.** The public site strips it on runtime-free routes to buy
 *   first paint for a cold mobile visitor; nobody arrives here cold and no crawler has a budget to
 *   spend. Every mutation is still a real `<form>` action, so the desk works if the bundle fails.
 * - **`noindex, nofollow` in the markup as well as in the header.** `serve.mjs` sets
 *   `X-Robots-Tag`, `public/robots.txt` says the same, and this is the third: a page that reached
 *   an index by any route at all is a page whose URLs are public knowledge.
 */
export default createHandler(() => (
  <StartServer
    document={({ assets, children, scripts }) => (
      <html lang="en">
        <head>
          <meta charset="utf-8" />
          <meta name="viewport" content="width=device-width, initial-scale=1" />
          <meta name="robots" content="noindex, nofollow" />
          <link rel="icon" href="/favicon.svg" type="image/svg+xml" />
          {/*
            Light by default, dark following the OS. Inline and before first paint for the same
            reason as the public site: a themed page that flashes white before turning dark has
            failed, and an external file cannot beat the paint.
          */}
          <script>{`
            try {
              var stored = localStorage.getItem("ever-now-admin-theme");
              var dark = stored ? stored === "dark"
                : window.matchMedia("(prefers-color-scheme: dark)").matches;
              if (dark) document.documentElement.classList.add("dark");
            } catch (_) {}
          `}</script>
          {assets}
        </head>
        <body>
          <div id="app">{children}</div>
          {scripts}
        </body>
      </html>
    )}
  />
));
