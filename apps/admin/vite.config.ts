// SPDX-License-Identifier: Apache-2.0
import { solidStart } from "@solidjs/start/config";
import { defineConfig } from "vite";

// @ts-expect-error — plain ESM, shared verbatim with `serve.mjs` so dev and production refuse
// the same requests. A guard that only exists in production is a guard nobody develops against.
import { allowStateChange, ORIGIN_REFUSAL } from "./origin-guard.mjs";

/**
 * SolidStart 2 is plain Vite with a plugin — there is no `app.config.ts` and no Nitro. Same shape
 * as `apps/web/vite.config.ts`; the differences below are the ones D26 asks for.
 */
/** Where the Rust API lives — same default as `serve.mjs` and `src/server/*`. */
const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

export default defineConfig({
  plugins: [
    solidStart(),
    {
      name: "ever-now-admin-origin-guard",
      configureServer(server) {
        server.middlewares.use((req, res, next) => {
          // Parsed, not split: SolidStart resolves `/x/../_server` to `/_server`, so the guard must too.
          const path = new URL(req.url ?? "/", "http://localhost").pathname;
          const allowed = allowStateChange(req, path);
          if (allowed.ok) return next();
          res.statusCode = 403;
          res.setHeader("content-type", "text/plain; charset=utf-8");
          res.end(ORIGIN_REFUSAL);
        });
      },
    },
  ],
  server: {
    // Dev parity with `serve.mjs`. A staff surface must not be frameable merely because it is
    // running under Vite, and `noindex` is not a production-only concern either: a dev tunnel is
    // a public URL as far as a crawler is concerned.
    headers: {
      "X-Frame-Options": "DENY",
      "Content-Security-Policy": "frame-ancestors 'none'",
      "X-Robots-Tag": "noindex, nofollow",
    },
    // The staff routes live on the API. Without this, dev answers `/v1/staff/*` with the SSR 404
    // page — 200 + text/html — which is the silent-wrong-response bug `apps/web` already
    // documents at length.
    proxy: {
      "/v1": { target: API, changeOrigin: true },
    },
  },
});
