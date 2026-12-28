// SPDX-License-Identifier: Apache-2.0
import { solidStart } from "@solidjs/start/config";
import { defineConfig, type Plugin } from "vite";

import { serverFnRefusal } from "./server-fn-guard.mjs";

/**
 * SolidStart v2 has no `app.config.ts` and no Nitro: it is plain Vite with a plugin, and the
 * framework configuration lives here. (v1's `defineConfig` from `@solidjs/start/config` no longer
 * exists — this was verified against the installed 2.0.4, not assumed from v1 documentation.)
 */

/**
 * Drops SolidStart's dev-toolbar stylesheets from the production bundle.
 *
 * The toolbar is imported by the framework's ErrorBoundary behind an `import.meta.env.DEV` check,
 * but its CSS imports are module side effects and survive the dead branch: ~17 KB of
 * `[data-start-*]` rules landed in the production stylesheet (48 KB total against a 31 KB
 * app.css), which put it over the 32 KB ceiling `serve.mjs` inlines under — so every page paid a
 * render-blocking round trip for a toolbar nobody in production can open. Returning an empty
 * stylesheet for those ids, at build time only, removes the bytes without touching the
 * framework. `devOverlay: false` below is the belt to this brace: it keeps the toolbar's script
 * out of the client bundle too.
 */
const DEV_TOOLBAR_CSS =
  /[\\/]@solidjs[\\/]start[\\/]dist[\\/]shared[\\/](?:dev-toolbar|ui)[\\/].*\.css(?:\?.*)?$/;
const dropDevToolbarCss = (): Plugin => ({
  name: "ever_now:drop-dev-toolbar-css",
  apply: "build",
  enforce: "pre",
  transform(_code, id) {
    return DEV_TOOLBAR_CSS.test(id) ? { code: "", map: null } : null;
  },
});

/**
 * Dev parity with `serve.mjs`: a server function runs only for a POST this site's own page made
 * (`server-fn-guard.mjs`), so `vite dev` refuses the cross-site GET exactly as production does.
 * The site's origin under `vite dev` is whatever host the developer opened it on.
 */
const refuseForeignServerFnCalls = (): Plugin => ({
  name: "ever_now:refuse-foreign-server-fn-calls",
  apply: "serve",
  configureServer(server) {
    server.middlewares.use((req, res, next) => {
      const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);
      const one = (value: string | string[] | undefined) =>
        (Array.isArray(value) ? value[0] : value) ?? null;
      const refused = serverFnRefusal(
        {
          method: req.method ?? "GET",
          pathname: url.pathname,
          secFetchSite: one(req.headers["sec-fetch-site"]),
          origin: one(req.headers.origin),
          serverId: one(req.headers["x-server-id"]),
        },
        [url.origin],
      );
      if (!refused) return next();
      res.statusCode = 403;
      res.setHeader("content-type", "text/plain; charset=utf-8");
      res.end(`${refused}\n`);
    });
  },
});

/** Where the Rust API lives — same default as `serve.mjs` and `src/server/*`. */
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

export default defineConfig(({ command }) => ({
  // The server alone links this sheet. Give the client build an independent entry so it
  // emits the asset even when the browser bundle drops the server-only URL reference.
  environments: {
    client: { build: { rolldownOptions: { input: ["src/shell/app-shell.css"] } } },
  },
  // No dev overlay in a BUILD (see `dropDevToolbarCss` above for the stylesheet half) — and only
  // in a build. The flag was unconditional, which also switched the overlay off in `vite dev`,
  // where it is the thing that shows a developer a runtime error on the page instead of in a
  // console they may not be looking at. The bytes are a production concern; taking the tool away
  // from development was collateral, not the point. `command` is "build" for `vite build` and
  // "serve" for `vite dev`, so the gate is exactly the seam the byte problem lives on.
  plugins: [
    dropDevToolbarCss(),
    refuseForeignServerFnCalls(),
    solidStart({ devOverlay: command !== "build" }),
  ],
  server: {
    // Match the production server: a local money/identity surface must not be frameable merely
    // because it is running under Vite rather than `serve.mjs`.
    headers: {
      "X-Frame-Options": "DENY",
      "Content-Security-Policy": "frame-ancestors 'none'",
    },
    // Dev parity with `serve.mjs`: the live stream and the money POSTs go to the Rust API. Without
    // this, dev answers `/rt/sse` and `/v1/*` with the SSR 404 page — 200 + text/html — which is
    // the silent-wrong-response bug the production server already documents.
    proxy: {
      "/rt": { target: API, changeOrigin: true },
      "/v1": { target: API, changeOrigin: true },
      "/badge": { target: API, changeOrigin: true },
    },
  },
  build: {
    // The budget is enforced by size-limit in CI; this makes an accidental regression visible in
    // the build output first, where it is cheapest to notice.
    chunkSizeWarningLimit: 60,
  },
}));
