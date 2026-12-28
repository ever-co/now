// SPDX-License-Identifier: Apache-2.0
import { fileURLToPath } from "node:url";

import solid from "vite-plugin-solid";
import { configDefaults, defineConfig } from "vitest/config";

/**
 * Two projects, because the suite asks two different questions of two different runtimes.
 *
 * `unit` is every test there was: pure helpers under happy-dom (over jsdom: same API surface for
 * what we test, materially faster).
 *
 * `ssr` renders route components on the SERVER, the way a visitor's first byte is produced, and
 * asserts on the HTML string. That needs the Solid JSX transform in its server shape and the
 * `node` resolution of `solid-js`, which is the whole reason it is a second project rather than
 * a second file: adding the plugin to the unit project would swap the solid-js build under every
 * existing test, and the tests that exist have never asked for one. The split keeps the first
 * question's runtime exactly what it was.
 */
export default defineConfig({
  test: {
    projects: [
      {
        test: {
          name: "unit",
          environment: "happy-dom",
          include: ["src/**/*.test.ts", "src/**/*.test.tsx"],
          exclude: [...configDefaults.exclude, "src/**/*.ssr.test.tsx"],
        },
      },
      {
        plugins: [solid({ ssr: true })],
        resolve: { alias: { "~": fileURLToPath(new URL("./src", import.meta.url)) } },
        test: {
          name: "ssr",
          environment: "node",
          include: ["src/**/*.ssr.test.tsx"],
          // `@solidjs/start` ships its entry as `dist/index.jsx`. Vitest externalises
          // node_modules for a server environment by default, which hands that file to
          // Node's ESM loader — and Node has no loader for `.jsx`, so the suite dies at
          // IMPORT with `TypeError: Unknown file extension ".jsx"` before a single assertion
          // runs. Inlining routes it through vite's transform instead, which is what the
          // package expects and what a real SSR render already does.
          //
          // 🛑 This was silently platform-dependent, which is the worst shape for it. On
          // Windows the pnpm store is reached through junctions, the realpath does not match
          // the externalisation heuristic, and the module was already being inlined — so the
          // suites passed locally and failed on every ubuntu CI run. Two suites (
          // `meta-coverage` and `one-item-copy`, the two whose route imports reach
          // `@solidjs/start`) were therefore not running in CI at all, while
          // `docs-auth-posture` — which imports only docs routes — kept passing and made the
          // project look healthy. A suite that cannot load is not a suite that passed.
          server: { deps: { inline: [/@solidjs[/]start/] } },
        },
      },
    ],
  },
});
