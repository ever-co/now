#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Every local module a server entrypoint imports must be COPYied into its image.
 *
 * A missing COPY looks green everywhere until boot: the build passes, every test outside the
 * container passes, the image ships, and the pod then CrashLoopBackOffs at boot on "Cannot find
 * module" while the previous ReplicaSet keeps serving.
 *
 * Nothing else catches it. A missing runtime import is invisible to the bundler (serve.mjs is not
 * bundled), invisible to vitest (which resolves from the repo, not from /app), and invisible to the
 * Docker build itself (COPY of a file that exists always succeeds — the failure is the file that was
 * never listed). The only cheap check is to read the imports and read the COPY line and compare
 * them, which is what this does.
 *
 * Run from the repo root. Exits non-zero and names the missing file.
 */
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Each server entrypoint, and the Dockerfile whose runtime stage must carry its imports. */
const IMAGES = [
  { app: "apps/web", entry: "serve.mjs", dockerfile: "deploy/docker/web/Dockerfile" },
  { app: "apps/admin", entry: "serve.mjs", dockerfile: "deploy/docker/admin/Dockerfile" },
];

let failed = 0;

for (const { app, entry, dockerfile } of IMAGES) {
  const entryPath = join(ROOT, app, entry);
  const dockerPath = join(ROOT, dockerfile);
  if (!existsSync(entryPath) || !existsSync(dockerPath)) {
    console.error(
      `skipped ${app}: missing ${existsSync(entryPath) ? dockerfile : `${app}/${entry}`}`,
    );
    continue;
  }

  const source = readFileSync(entryPath, "utf8");
  const docker = readFileSync(dockerPath, "utf8");

  // Local relative imports only. A bare specifier comes from node_modules, which is copied wholesale;
  // anything under dist/ is the build output, copied as a directory.
  const imports = new Set();
  for (const m of source.matchAll(
    /(?:^import\s[^;]*?from\s*|^\s*await\s+import\s*\(\s*)["'](\.\/[^"']+)["']/gm,
  )) {
    const spec = m[1].replace(/^\.\//, "");
    if (spec.startsWith("dist/") || spec.startsWith("public/")) continue;
    imports.add(spec);
  }

  const missing = [...imports].filter(
    (f) => !docker.includes(`/${app.split("/")[1]}/${f}`) && !docker.includes(` ${f} `),
  );

  if (missing.length > 0) {
    failed += missing.length;
    console.error(
      `\n${dockerfile} does not COPY ${missing.length} module(s) that ${app}/${entry} imports:`,
    );
    for (const f of missing) console.error(`  ${f}`);
    console.error(
      `\n  The image builds cleanly and then fails at boot with "Cannot find module /app/${missing[0]}".`,
    );
    console.error(`  Add it to the COPY --from=builder line in the runtime stage.`);
  } else {
    console.log(`${app}/${entry}: ${imports.size} local import(s), all copied by ${dockerfile}`);
  }
}

if (failed > 0) process.exit(1);
