#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Writes THIRD-PARTY-NOTICES.txt for a container image: every third-party component the image
 * ships, its licence, the NOTICE file it carries, and the licence texts — deduplicated.
 *
 * ## Why
 *
 * Spec 035 FR-012 (D121, OP-035-5): the images on ghcr.io become public with the repository, and
 * an image redistributes its dependencies. Apache-2.0 §4(d) requires passing on the NOTICE text of
 * a dependency that ships one; MIT, BSD and ISC require their copyright and permission notice "in
 * all copies or substantial portions" — and a compiled binary or a bundled `node_modules` is a
 * copy. `LICENSE` and `NOTICE` cover our code; this file covers everyone else's.
 *
 * ## Where it runs
 *
 * At image build time, inside the Dockerfiles under `deploy/docker/`, where the exact shipped tree
 * exists and nothing else does:
 *
 *     # Rust images: the crates the three binaries link, from `cargo metadata`
 *     node tools/gen-third-party-notices.mjs --cargo-metadata meta.json \
 *       --roots ever-now-api,ever-now-worker,ever-now-admin --assets rust --root /app --out NOTICES.txt
 *
 *     # Node images: the production node_modules `pnpm deploy --prod` produced
 *     node tools/gen-third-party-notices.mjs --node-modules /out/node_modules --assets web \
 *       --root /repo --out /out/THIRD-PARTY-NOTICES.txt
 *
 * Generated rather than committed, because a committed notices file is stale the day a lockfile
 * moves and nothing would say so; generated from the tree the image is built from, it cannot
 * describe a different one.
 *
 * ## Deterministic
 *
 * Components sorted by name and version, licence texts grouped by identical content and sorted by
 * their first component, no timestamps, LF only: two builds of one commit write the same bytes.
 * Plain Node, no dependencies, nothing newer than Node 18 — the Rust image's notices stage runs on
 * Debian bookworm's `nodejs`.
 *
 * Run with `--self-test` to prove it: it builds a planted `cargo metadata` document and a planted
 * `node_modules` tree and checks the dev-only crate is left out, a NOTICE file is carried, two
 * identical licence texts become one, and a second run writes identical bytes.
 */
import { createHash } from "node:crypto";
import {
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

/** A component's licence and notice files: the top level of its package directory. */
const LICENCE_FILE = /^(licen[cs]e|copying|unlicen[cs]e)([-._].*)?$/i;
const NOTICE_FILE = /^notice([-._].*)?$/i;

/**
 * Third-party works bundled in the tree rather than pulled in as packages, per image family. The
 * paths are relative to `--root` — the build context as the Dockerfile copied it.
 */
export const ASSETS = {
  rust: [
    {
      name: "DejaVu Sans, DejaVu Sans Bold (fonts embedded in ever-now-api for OG cards)",
      licence: "Bitstream-Vera AND LicenseRef-DejaVu-public-domain",
      file: "crates/plugins/share/assets/LICENSE-DejaVu.txt",
    },
  ],
  web: [
    {
      name: "Geist Sans, Geist Mono (fonts served from /fonts)",
      licence: "OFL-1.1",
      file: "apps/web/public/fonts/LICENSE-Geist.txt",
    },
    {
      name: "Lucide icon path data (apps/web/src/ui/line-icon.tsx)",
      licence: "ISC AND MIT",
      file: "apps/web/src/ui/LICENSE-Lucide.txt",
    },
  ],
  admin: [],
};

function readText(path) {
  return readFileSync(path, "utf8").replace(/\r\n/g, "\n").replace(/\s+$/, "");
}

/** The licence and NOTICE files at the top of a package directory, sorted. */
function packageFiles(dir) {
  let names;
  try {
    names = readdirSync(dir).sort();
  } catch {
    return { licences: [], notices: [] };
  }
  const pick = (pattern) =>
    names
      .filter((name) => pattern.test(name))
      .filter((name) => {
        try {
          return lstatSync(join(dir, name)).isFile();
        } catch {
          return false;
        }
      })
      .map((name) => ({ name, text: readText(join(dir, name)) }));
  return { licences: pick(LICENCE_FILE), notices: pick(NOTICE_FILE) };
}

/**
 * The third-party crates the given root packages link: reachable through NORMAL dependency edges
 * (build- and dev-dependencies do not ship in a binary), workspace members excluded.
 *
 * @param {any} metadata `cargo metadata --format-version 1` output
 * @param {string[]} roots package names
 */
export function rustComponents(metadata, roots) {
  const byId = new Map(metadata.packages.map((pkg) => [pkg.id, pkg]));
  const members = new Set(metadata.workspace_members);
  const nodes = new Map((metadata.resolve?.nodes ?? []).map((node) => [node.id, node]));
  const start = metadata.packages.filter((pkg) => roots.includes(pkg.name) && members.has(pkg.id));
  if (start.length !== roots.length) {
    const found = start.map((pkg) => pkg.name);
    throw new Error(
      `root package(s) not in the workspace: ${roots.filter((r) => !found.includes(r)).join(", ")}`,
    );
  }
  const seen = new Set();
  const queue = start.map((pkg) => pkg.id);
  while (queue.length > 0) {
    const id = queue.pop();
    if (seen.has(id)) continue;
    seen.add(id);
    for (const dep of nodes.get(id)?.deps ?? []) {
      const normal = (dep.dep_kinds ?? [{ kind: null }]).some((k) => k.kind === null);
      if (normal) queue.push(dep.pkg);
    }
  }
  return [...seen]
    .filter((id) => !members.has(id))
    .map((id) => byId.get(id))
    .filter(Boolean)
    .map((pkg) => ({
      ecosystem: "crate",
      name: pkg.name,
      version: pkg.version,
      licence: pkg.license ?? (pkg.license_file ? `see ${pkg.license_file}` : null),
      source: pkg.repository ?? `https://crates.io/crates/${pkg.name}`,
      ...packageFiles(dirname(pkg.manifest_path)),
    }));
}

/**
 * Every package installed under a `node_modules` tree — pnpm's `.pnpm` store or a flat layout —
 * read from real directories only (pnpm's links point at the same packages, and following them
 * would loop).
 *
 * @param {string} root a node_modules directory
 */
export function nodeComponents(root) {
  const found = new Map();
  const visit = (nodeModules) => {
    let entries;
    try {
      entries = readdirSync(nodeModules).sort();
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry === ".bin" || entry === ".modules.yaml") continue;
      const full = join(nodeModules, entry);
      let stat;
      try {
        stat = lstatSync(full);
      } catch {
        continue;
      }
      if (!stat.isDirectory()) continue;
      if (entry === ".pnpm") {
        for (const id of readdirSync(full).sort()) visit(join(full, id, "node_modules"));
        continue;
      }
      const dirs = entry.startsWith("@")
        ? readdirSync(full)
            .sort()
            .map((child) => join(full, child))
        : [full];
      for (const dir of dirs) {
        try {
          if (!lstatSync(dir).isDirectory()) continue;
        } catch {
          continue;
        }
        let pkg;
        try {
          pkg = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
        } catch {
          continue;
        }
        if (pkg.name && pkg.version && !found.has(`${pkg.name}@${pkg.version}`)) {
          const licence =
            typeof pkg.license === "string"
              ? pkg.license
              : (pkg.license?.type ??
                (Array.isArray(pkg.licenses)
                  ? pkg.licenses.map((l) => l.type ?? l).join(" OR ")
                  : null));
          const repo = typeof pkg.repository === "string" ? pkg.repository : pkg.repository?.url;
          found.set(`${pkg.name}@${pkg.version}`, {
            ecosystem: "npm",
            name: pkg.name,
            version: pkg.version,
            licence: licence ?? null,
            source: repo ?? `https://www.npmjs.com/package/${pkg.name}`,
            ...packageFiles(dir),
          });
        }
        visit(join(dir, "node_modules"));
      }
    }
  };
  visit(root);
  return [...found.values()];
}

/**
 * Code-point order — never `localeCompare`, whose collation depends on the build machine's ICU and
 * locale, which is exactly what a deterministic file cannot depend on. Returns 0 only for equals.
 */
const compare = (a, b) => (a < b ? -1 : a > b ? 1 : 0);

/** Components by name, then version, then ecosystem (a crate and a package may share both). */
const byNameVersion = (a, b) =>
  compare(a.name, b.name) || compare(a.version, b.version) || compare(a.ecosystem, b.ecosystem);

/**
 * The notices document.
 *
 * @param {{ title: string, sources: string[], components: any[], assets: { name: string, licence: string, text: string }[] }} input
 */
export function render({ title, sources, components, assets }) {
  const sorted = [...components].sort(byNameVersion);
  const rule = "=".repeat(78);
  const out = [];
  out.push(`THIRD-PARTY SOFTWARE NOTICES — ${title}`);
  out.push("");
  out.push(`Generated by tools/gen-third-party-notices.mjs from ${sources.join(" and ")}.`);
  out.push("Do not edit: it is regenerated on every image build.");
  out.push("");
  out.push("Ever Now itself is licensed under the Apache License, Version 2.0 — see LICENSE and");
  out.push("NOTICE beside this file. The components below are third-party works under their own");
  out.push("licences, redistributed unmodified; each licence's text and every NOTICE file they");
  out.push("carry follow the list.");
  const crates = sorted.filter((c) => c.ecosystem === "crate");
  const npm = sorted.filter((c) => c.ecosystem === "npm");
  const list = (heading, items) => {
    if (items.length === 0) return;
    out.push("", rule, heading, rule);
    for (const c of items) {
      out.push(
        `${c.name} ${c.version}  —  ${c.licence ?? "(no licence declared)"}  —  ${c.source}`,
      );
    }
  };
  list(`Rust crates linked into the binaries (${crates.length})`, crates);
  list(`JavaScript packages in node_modules (${npm.length})`, npm);
  if (assets.length > 0) {
    out.push("", rule, `Bundled works (${assets.length})`, rule);
    for (const a of assets) out.push(`${a.name}  —  ${a.licence}`);
  }

  const withNotice = sorted.filter((c) => c.notices.length > 0);
  if (withNotice.length > 0) {
    out.push("", rule, "NOTICE files of the components above (Apache-2.0 section 4(d))", rule);
    for (const c of withNotice) {
      for (const notice of c.notices) {
        out.push("", `--- ${c.name} ${c.version} (${notice.name}) ---`, notice.text);
      }
    }
  }

  // Licence texts, one copy per distinct text, naming every component it covers.
  const groups = new Map();
  const add = (label, text) => {
    const key = createHash("sha256").update(text).digest("hex");
    if (!groups.has(key)) groups.set(key, { key, text, labels: [] });
    groups.get(key).labels.push(label);
  };
  for (const c of sorted)
    for (const licence of c.licences) add(`${c.name} ${c.version}`, licence.text);
  for (const a of assets) add(a.name, a.text);
  const missing = sorted.filter((c) => c.licences.length === 0);
  out.push("", rule, `Licence texts (${groups.size} distinct)`, rule);
  // By first component, then by the text's hash: one component can ship two different licence
  // texts (LICENSE-MIT and LICENSE-APACHE), and those two groups share a first label.
  const ordered = [...groups.values()].sort(
    (a, b) => compare(a.labels[0], b.labels[0]) || compare(a.key, b.key),
  );
  for (const group of ordered) {
    out.push("", `--- applies to: ${group.labels.join(", ")} ---`, group.text);
  }
  if (missing.length > 0) {
    out.push("", rule, `Components that ship no licence file (${missing.length})`, rule);
    out.push("Their licence is the SPDX expression listed above; its standard text applies.");
    for (const c of missing)
      out.push(`${c.name} ${c.version}  —  ${c.licence ?? "(no licence declared)"}`);
  }
  return `${out.join("\n")}\n`;
}

function argument(name) {
  const index = process.argv.indexOf(name);
  return index === -1 ? undefined : process.argv[index + 1];
}

/** Builds the document from the command line's inputs. */
function generate() {
  const cargoMetadata = argument("--cargo-metadata");
  const roots = (argument("--roots") ?? "").split(",").filter(Boolean);
  const nodeModules = argument("--node-modules");
  const assetSet = argument("--assets");
  const root = argument("--root") ?? process.cwd();
  const components = [];
  const sources = [];
  if (cargoMetadata) {
    if (roots.length === 0) throw new Error("--cargo-metadata needs --roots <crate,…>");
    components.push(...rustComponents(JSON.parse(readFileSync(cargoMetadata, "utf8")), roots));
    sources.push(`cargo metadata (roots: ${roots.join(", ")})`);
  }
  if (nodeModules) {
    components.push(...nodeComponents(nodeModules));
    sources.push("the production node_modules");
  }
  if (sources.length === 0)
    throw new Error("nothing to read: pass --cargo-metadata or --node-modules");
  if (components.length === 0)
    throw new Error("zero components found — that is not an empty image, it is a wrong path");
  if (assetSet && !(assetSet in ASSETS)) throw new Error(`unknown --assets ${assetSet}`);
  const assets = (assetSet ? ASSETS[assetSet] : []).map((a) => ({
    ...a,
    text: readText(join(root, a.file)),
  }));
  const title = argument("--title") ?? (roots.length > 0 ? roots.join(", ") : "Ever Now");
  return render({ title, sources, components, assets });
}

function selfTest() {
  const dir = mkdtempSync(join(tmpdir(), "ever-now-notices-"));
  try {
    // A planted cargo workspace: app -> a (normal), app -> b (dev only), a -> c (normal).
    const crate = (name, files) => {
      const d = join(dir, "registry", `${name}-1.0.0`);
      mkdirSync(d, { recursive: true });
      writeFileSync(join(d, "Cargo.toml"), "");
      for (const [file, text] of Object.entries(files)) writeFileSync(join(d, file), text);
      return join(d, "Cargo.toml");
    };
    const MIT = "MIT License\n\nPermission is hereby granted…\n";
    const metadata = {
      workspace_members: ["app 0.1.0"],
      packages: [
        {
          id: "app 0.1.0",
          name: "app",
          version: "0.1.0",
          license: "Apache-2.0",
          manifest_path: crate("app", {}),
        },
        {
          id: "a 1.0.0",
          name: "a",
          version: "1.0.0",
          license: "Apache-2.0",
          manifest_path: crate("a", {
            "LICENSE-APACHE": "Apache text\n",
            // A second, different text for the same crate: two groups that share a first label.
            "LICENSE-ZLIB": "Zlib text\n",
            NOTICE: "a NOTICE line\n",
          }),
        },
        {
          id: "b 1.0.0",
          name: "b",
          version: "1.0.0",
          license: "GPL-3.0",
          manifest_path: crate("b", { LICENSE: "GPL text\n" }),
        },
        {
          id: "c 1.0.0",
          name: "c",
          version: "1.0.0",
          license: "MIT",
          manifest_path: crate("c", { LICENSE: MIT }),
        },
      ],
      resolve: {
        nodes: [
          {
            id: "app 0.1.0",
            deps: [
              { pkg: "a 1.0.0", dep_kinds: [{ kind: null }] },
              { pkg: "b 1.0.0", dep_kinds: [{ kind: "dev" }] },
            ],
          },
          { id: "a 1.0.0", deps: [{ pkg: "c 1.0.0", dep_kinds: [{ kind: null }] }] },
          { id: "b 1.0.0", deps: [] },
          { id: "c 1.0.0", deps: [] },
        ],
      },
    };
    // A planted pnpm node_modules: one package with the same MIT text as crate c, linked at top.
    const nm = join(dir, "node_modules");
    const pkgDir = join(nm, ".pnpm", "x@2.0.0", "node_modules", "x");
    mkdirSync(pkgDir, { recursive: true });
    writeFileSync(
      join(pkgDir, "package.json"),
      JSON.stringify({ name: "x", version: "2.0.0", license: "MIT" }),
    );
    writeFileSync(join(pkgDir, "LICENSE"), MIT);

    const components = [...rustComponents(metadata, ["app"]), ...nodeComponents(nm)];
    const input = { title: "self-test", sources: ["planted"], components, assets: [] };
    const first = render(input);
    const second = render({ ...input, components: [...components].reverse() });
    const results = [
      ["the dev-only crate is left out", !first.includes("b 1.0.0")],
      ["a transitive normal crate is in", first.includes("c 1.0.0")],
      ["the workspace member itself is not listed", !/^app 0\.1\.0/m.test(first)],
      ["a NOTICE file is carried verbatim", first.includes("a NOTICE line")],
      ["the npm package is in", first.includes("x 2.0.0")],
      [
        "two identical licence texts become one copy",
        first.split("Permission is hereby granted").length === 2,
      ],
      ["the merged copy names both components", first.includes("applies to: c 1.0.0, x 2.0.0")],
      ["the output does not depend on input order", first === second],
      [
        "one component's two different texts both appear, in a fixed order",
        first.includes("Apache text") &&
          first.includes("Zlib text") &&
          first.indexOf("Apache text") < first.indexOf("Zlib text") ===
            createHash("sha256").update("Apache text").digest("hex") <
              createHash("sha256").update("Zlib text").digest("hex"),
      ],
    ];
    const failures = results.filter(([, ok]) => !ok);
    for (const [name] of failures) console.error(`  self-test FAILED: ${name}`);
    if (failures.length > 0) {
      console.error(
        `third-party-notices self-test: ${failures.length} of ${results.length} cases failed`,
      );
      process.exit(1);
    }
    return results.length;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

function main() {
  if (process.argv.includes("--self-test")) {
    console.log(`third-party-notices self-test ok: ${selfTest()} cases`);
    return;
  }
  const text = generate();
  const out = argument("--out");
  if (out) {
    writeFileSync(out, text);
    console.log(`wrote ${out} (${Buffer.byteLength(text)} bytes)`);
  } else process.stdout.write(text);
}

/**
 * Run as a script, not imported. Both sides go through realpath, so an invocation through a symlink
 * or a differently spelt path still runs main() instead of exiting 0 having checked nothing.
 */
function invokedDirectly() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}
if (invokedDirectly()) main();
