#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
// Scaffolder for the pnpm workspace's package stubs (build order C04).
// Idempotent: skips any package that already has a package.json.
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// dir | package name | tier | purpose
const PACKAGES = [
  // ── T0: no internal deps ───────────────────────────────────────────────────
  [
    "packages/kit/types",
    "@ever-now/types",
    0,
    "Shared TypeScript types, generated from the OpenAPI document plus hand-written domain types.",
  ],
  [
    "packages/kit/utils",
    "@ever-now/utils",
    0,
    "Dependency-free helpers: money formatting, time, ids, invariants.",
  ],
  [
    "packages/kit/tokens",
    "@ever-now/tokens",
    0,
    "Design tokens — the single source of colour, spacing, type scale and radii for light and dark.",
  ],

  // ── T1: primitives ─────────────────────────────────────────────────────────
  [
    "packages/kit/theme",
    "@ever-now/theme",
    1,
    "Theme runtime: light default, dark via prefers-color-scheme and an explicit toggle, no flash.",
  ],
  [
    "packages/kit/ui",
    "@ever-now/ui",
    1,
    "The design system: shadcn-solid components over Kobalte and Tailwind. No product logic.",
  ],
  ["packages/kit/i18n", "@ever-now/i18n", 1, "Message catalogues and the translation runtime."],
  ["packages/kit/forms", "@ever-now/forms", 1, "Form primitives and validation wiring."],

  // ── T2: runtime ────────────────────────────────────────────────────────────
  [
    "packages/runtime/api-client",
    "@ever-now/api-client",
    2,
    "Typed HTTP client generated from the OpenAPI document.",
  ],
  [
    "packages/runtime/realtime",
    "@ever-now/realtime",
    2,
    "SSE client: subscribe, resume by Last-Event-ID, apply deltas, degrade honestly.",
  ],
  ["packages/runtime/session", "@ever-now/session", 2, "Session state and the magic-link flow."],
  [
    "packages/runtime/telemetry",
    "@ever-now/telemetry",
    2,
    "First-party analytics collection; the own-DB mirror is the source of truth.",
  ],
  [
    "packages/runtime/islands",
    "@ever-now/islands",
    2,
    "Island hydration: lazy, after paint, with reserved layout so nothing shifts.",
  ],

  // ── T3: the plugin seam ────────────────────────────────────────────────────
  [
    "packages/contract/plugin-contract",
    "@ever-now/plugin-contract",
    3,
    "The frontend plugin contract: definePlugin, routes, slots, islands, topics, flags.",
  ],
  [
    "packages/sdk/plugin-sdk",
    "@ever-now/plugin-sdk",
    3,
    "Helpers a plugin author uses — the ergonomic layer over the contract.",
  ],
  [
    "packages/runtime/plugin-host",
    "@ever-now/plugin-host",
    3,
    "Composes enabled plugins into routes, slots and islands at build time.",
  ],

  // ── T4: shell + plugins ────────────────────────────────────────────────────
  [
    "packages/shell/shell",
    "@ever-now/shell",
    4,
    "The three-zone app shell: sidebar, resizable chat, canvas — static and user-invariant.",
  ],
  [
    "packages/plugins/hello",
    "@ever-now/plugin-hello",
    4,
    "The reference frontend plugin. Kept forever: the executable example of the contract.",
  ],

  // ── T5: testing ────────────────────────────────────────────────────────────
  [
    "packages/kit/test-kit",
    "@ever-now/test-kit",
    5,
    "Test helpers: the SSE mock hub, fixtures, accessibility assertions.",
  ],
];

const APPS = [
  ["apps/web", "@ever-now/web", "The public site and application. One domain: now.ever.co."],
  [
    "apps/admin",
    "@ever-now/admin",
    "The staff application: moderation review queue, operations. Same domain, behind staff auth.",
  ],
];

const pkgJson = (name, purpose, extra = {}) =>
  JSON.stringify(
    {
      name,
      version: "0.1.0",
      private: true,
      license: "Apache-2.0",
      description: purpose,
      type: "module",
      exports: { ".": { types: "./src/index.ts", default: "./src/index.ts" } },
      scripts: { lint: "biome check .", typecheck: "tsc --noEmit" },
      ...extra,
    },
    null,
    2,
  ) + "\n";

let made = 0;
for (const [dir, name, tier, purpose] of PACKAGES) {
  const abs = join(root, dir);
  mkdirSync(join(abs, "src"), { recursive: true });
  if (!existsSync(join(abs, "package.json"))) {
    writeFileSync(join(abs, "package.json"), pkgJson(name, purpose, { everNowTier: tier }));
    writeFileSync(
      join(abs, "src", "index.ts"),
      `// SPDX-License-Identifier: Apache-2.0\n// ${purpose}\n// Scaffolded by tools/gen-ts-packages.mjs (build order C04). Empty by design.\nexport {};\n`,
    );
    writeFileSync(
      join(abs, "tsconfig.json"),
      JSON.stringify({ extends: "../../../tsconfig.base.json", include: ["src"] }, null, 2) + "\n",
    );
    made++;
  }
}
for (const [dir, name, purpose] of APPS) {
  const abs = join(root, dir);
  mkdirSync(join(abs, "src"), { recursive: true });
  if (!existsSync(join(abs, "package.json"))) {
    writeFileSync(join(abs, "package.json"), pkgJson(name, purpose));
    writeFileSync(
      join(abs, "src", "index.ts"),
      `// SPDX-License-Identifier: Apache-2.0\n// ${purpose}\nexport {};\n`,
    );
    writeFileSync(
      join(abs, "tsconfig.json"),
      JSON.stringify({ extends: "../../tsconfig.base.json", include: ["src"] }, null, 2) + "\n",
    );
    made++;
  }
}
console.log(`created ${made} package stubs`);
