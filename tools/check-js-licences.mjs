#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Is every JavaScript dependency in the pnpm lockfile under a licence the constitution allows?
 *
 * ## Why this exists
 *
 * Constitution principle II says that "`cargo deny` **and the JS licence gate** enforce this in
 * CI", and this is that gate: `cargo deny` covers the Rust tree and nothing for npm. An artefact
 * promising what the build lacks is a constitution X defect (spec 035 FR-006). Ever Now is
 * Apache-2.0 (D121) and its images are public with the repository, so a copyleft package in the
 * shipped tree is a licence problem we would be distributing, not just holding.
 *
 * ## The policy is deny.toml's, not a second one
 *
 * `ALLOW` is the same list as `[licenses] allow` in `deny.toml` — MIT, Apache-2.0 (and its LLVM
 * exception), BSD-2/3, ISC, Zlib, Unicode-3.0, Unlicense — and `selfTest` fails if the two drift,
 * by reading `deny.toml` itself. Anything else needs an EXCEPTION naming ONE package, the licence
 * string it declares, and the reason, exactly as `deny.toml`'s `[[licenses.exceptions]]` do: adding
 * a licence to the allow-list would admit every future package under it, silently, which is how a
 * policy erodes without anyone deciding to erode it.
 *
 * An exception binds the licence string as well as the name. A package that changes its licence
 * in a new version is not covered by the exception written for the old one.
 *
 * ## D69, and the production closure
 *
 * D69 permits MPL-2.0 for build and test tooling only, never the shipped product path. So an
 * exception can be marked `devOnly`, and the gate then PROVES the package is outside the production
 * closure — the packages reachable from any workspace package's `dependencies` (not
 * `devDependencies`) through the lockfile's `snapshots` graph — instead of trusting the label.
 * A dev-only exception on a package that has drifted into production fails.
 *
 * ## What it reads, and what it cannot see
 *
 * The lockfile decides WHICH packages (name@version) are in scope; their licence comes from the
 * installed `package.json` under `node_modules/.pnpm`, because the lockfile does not record
 * licences. So the gate needs `pnpm install` to have run, and it fails (rather than skipping) when a
 * package the lockfile names is missing — except platform-specific optional packages (`os:`/`cpu:`
 * in the lockfile), which pnpm installs only for the platform it runs on. Those are listed as not
 * read HERE; CI reads the Linux ones. That limit is printed on every run.
 *
 * Run with `--self-test` to prove it can fail: a planted GPL-3.0 dependency must fail it.
 */
import { existsSync, readdirSync, readFileSync, realpathSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** `deny.toml`'s `[licenses] allow`, verbatim. The self-test holds the two level. */
export const ALLOW = [
  "MIT",
  "Apache-2.0",
  "Apache-2.0 WITH LLVM-exception",
  "BSD-2-Clause",
  "BSD-3-Clause",
  "ISC",
  "Zlib",
  "Unicode-3.0",
  "Unlicense",
];

/**
 * Per-package exceptions. Each names one package, the licence its `package.json` declares (`null`
 * when it declares none), why it is acceptable, and — for D69 — whether it must stay out of the
 * production closure. Platform variants of one package are listed one by one: they are separate
 * packages in the lockfile, and a family wildcard would admit a variant nobody looked at.
 *
 * `pendingRuling` marks an exception that passes only until a ruling settles it. It is never
 * silent: every run, `--self-test` included, prints it as a warning naming the ruling it waits on.
 */
const lightningcssReason =
  "Vite 8's CSS minifier — a build tool; D69 permits MPL-2.0 for build and test tooling, and none " +
  "of its code is in the bundles we serve. It is NOT marked devOnly because it is in the " +
  "production closure: @solidjs/start lists `vite` as a dependency, so `pnpm deploy --prod` puts " +
  "vite and lightningcss into the web and admin images' node_modules although nothing loads them " +
  "at runtime. That is an open D69 item; " +
  "MPL-2.0 is file-level copyleft, so shipping it unmodified puts no obligation on our code, and " +
  "the generated third-party notices name it with its source.";
const lightningcssPending =
  "D69 — MPL-2.0 is allowed for build and test tooling only, and this ships in the web and admin " +
  "images (@solidjs/start -> vite -> lightningcss in the deployed node_modules). Accept, or prune " +
  "build-only packages from the deployed tree";
export const EXCEPTIONS = [
  {
    name: "axe-core",
    licence: "MPL-2.0",
    devOnly: true,
    reason:
      "the accessibility engine D23 requires; D69 permits MPL-2.0 for test tooling and names this " +
      "exact package. Used only by the Playwright suite.",
  },
  {
    name: "@axe-core/playwright",
    licence: "MPL-2.0",
    devOnly: true,
    reason: "axe-core's Playwright binding; same ruling (D69), same use (the e2e suite only).",
  },
  {
    name: "lightningcss",
    licence: "MPL-2.0",
    devOnly: false,
    reason: lightningcssReason,
    pendingRuling: lightningcssPending,
  },
  ...[
    "android-arm64",
    "darwin-arm64",
    "darwin-x64",
    "freebsd-x64",
    "linux-arm-gnueabihf",
    "linux-arm64-gnu",
    "linux-arm64-musl",
    "linux-x64-gnu",
    "linux-x64-musl",
    "win32-arm64-msvc",
    "win32-x64-msvc",
  ].map((platform) => ({
    name: `lightningcss-${platform}`,
    licence: "MPL-2.0",
    devOnly: false,
    reason: `the ${platform} native binary of lightningcss; see lightningcss.`,
    pendingRuling: lightningcssPending,
  })),
  {
    name: "caniuse-lite",
    licence: "CC-BY-4.0",
    devOnly: false,
    reason:
      "browser-support DATA for browserslist (Babel and the Vite build), not code — the same " +
      "reasoning as deny.toml's CDLA exception for webpki-roots. CC-BY asks for attribution, which " +
      "the generated third-party notices carry.",
  },
  {
    name: "tslib",
    licence: "0BSD",
    devOnly: false,
    reason:
      "TypeScript's runtime helpers. 0BSD is the BSD licence with the attribution clause removed — " +
      "strictly more permissive than MIT. Named here rather than added to the allow-list, as " +
      "deny.toml asks.",
  },
  {
    name: "dejavu-fonts-ttf",
    licence: "SEE LICENSE IN README.md AND LICENSE",
    devOnly: true,
    reason:
      "font DATA (DejaVu Sans) for the OG-card tests, under the Bitstream Vera licence with the " +
      "DejaVu changes in the public domain — the same faces crates/plugins/share/assets/ ships " +
      "with their licence file. A devDependency of @ever-now/web.",
  },
  {
    name: "@ever-co/ui",
    licence: "Apache-2.0 AND LicenseRef-Ever-Brand",
    devOnly: false,
    reason:
      "Ever's own shared package: the app launcher every Ever product has (D128). Its code is " +
      "Apache-2.0; LicenseRef-Ever-Brand covers the Ever names and drawings in it, which are ours " +
      "and which our own LICENSE does not grant either (NOTICE, TRADEMARKS.md).",
  },
  {
    name: "@solidjs/start",
    licence: null,
    devOnly: false,
    reason:
      "its package.json declares no licence; the LICENSE file it ships is MIT (Copyright (c) 2021 " +
      "Ryan Carniato), as the solidjs/solid-start repository states.",
  },
];

const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const YELLOW = "\x1b[33m";
const DIM = "\x1b[2m";
const OFF = "\x1b[0m";

// ── the lockfile ─────────────────────────────────────────────────────────────

/** `'@scope/name@1.2.3(peer@4)'` → `@scope/name@1.2.3(peer@4)`. */
function unquote(key) {
  const k = key.trim();
  return (k.startsWith("'") && k.endsWith("'")) || (k.startsWith('"') && k.endsWith('"'))
    ? k.slice(1, -1)
    : k;
}

/** Splits `@scope/name@1.2.3(peers)` into its name and its version (peer suffix kept). */
export function splitKey(key) {
  const at = key.indexOf("@", 1);
  return { name: key.slice(0, at), version: key.slice(at + 1) };
}

/** `1.2.3(peer@4)(other@5)` → `1.2.3`. */
export function bareVersion(version) {
  const paren = version.indexOf("(");
  return paren === -1 ? version : version.slice(0, paren);
}

/**
 * A pnpm v9 lockfile, reduced to what the gate needs. Not a YAML parser — the lockfile is
 * machine-written with a fixed indentation, and this reads only its three sections:
 *
 * - `importers`: per workspace package, `dependencies` / `optionalDependencies` /
 *   `devDependencies` as name → resolved version (peer suffix included);
 * - `packages`: every resolved `name@version`, whether it is platform-specific, and, for one that
 *   is installed from an address (`name@https://…`), the version its own manifest declares;
 * - `snapshots`: each `name@version(peers)` → its own dependencies, and whether pnpm marked it
 *   `optional: true` (reachable only through optional dependencies, such as a WASM fallback that
 *   only a platform without a native binary installs).
 *
 * @param {string} text
 */
export function parseLockfile(text) {
  const importers = new Map();
  const packages = new Map();
  const snapshots = new Map();
  let section = null;
  let entry = null;
  let group = null;
  let depName = null;
  for (const raw of text.split("\n")) {
    const line = raw.replace(/\r$/, "");
    if (line.trim() === "") continue;
    const indent = line.length - line.trimStart().length;
    if (indent === 0) {
      section = line.replace(/:.*$/, "");
      entry = null;
      continue;
    }
    if (indent === 2) {
      const key = unquote(line.trim().replace(/:\s*(\{\})?$/, ""));
      group = null;
      if (section === "importers") {
        entry = {
          dependencies: new Map(),
          optionalDependencies: new Map(),
          devDependencies: new Map(),
        };
        importers.set(key, entry);
      } else if (section === "packages") {
        entry = { platform: false };
        packages.set(key, entry);
      } else if (section === "snapshots") {
        entry = { dependencies: new Map(), optionalDependencies: new Map(), optional: false };
        snapshots.set(key, entry);
      } else entry = null;
      continue;
    }
    if (!entry) continue;
    const trimmed = line.trim();
    if (indent === 4) {
      const name = trimmed.replace(/:.*$/, "");
      if (section === "packages" && ["os", "cpu", "libc"].includes(name)) entry.platform = true;
      // A package installed from an address is keyed by the address, and says its version here.
      if (section === "packages" && name === "version")
        entry.version = unquote(trimmed.slice("version:".length));
      if (section === "snapshots" && trimmed === "optional: true") entry.optional = true;
      group = entry[name] instanceof Map ? entry[name] : null;
      // Snapshots write `dependencies:` entries inline: `name: version` at indent 6.
      continue;
    }
    if (!group) continue;
    if (section === "snapshots" && indent === 6) {
      const colon = trimmed.indexOf(": ");
      if (colon === -1) continue;
      group.set(unquote(trimmed.slice(0, colon)), unquote(trimmed.slice(colon + 2)));
      continue;
    }
    if (section === "importers") {
      // name:\n  specifier: …\n  version: …
      if (indent === 6) depName = unquote(trimmed.replace(/:\s*$/, ""));
      else if (indent === 8 && trimmed.startsWith("version:") && depName) {
        group.set(depName, unquote(trimmed.slice("version:".length)));
      }
    }
  }
  return { importers, packages, snapshots };
}

/**
 * Every package (`name@bareVersion`) reachable from a workspace package's `dependencies` or
 * `optionalDependencies` — what a production install pulls in. `devDependencies` are roots of
 * nothing here, which is the whole distinction D69 draws.
 *
 * @param {ReturnType<typeof parseLockfile>} lock
 */
export function productionClosure(lock) {
  const seen = new Set();
  const queue = [];
  const push = (name, version) => {
    if (version.startsWith("link:") || version.startsWith("workspace:")) return;
    const key = `${name}@${version}`;
    if (seen.has(key)) return;
    seen.add(key);
    queue.push(key);
  };
  for (const importer of lock.importers.values()) {
    for (const [name, version] of importer.dependencies) push(name, version);
    for (const [name, version] of importer.optionalDependencies) push(name, version);
  }
  while (queue.length > 0) {
    const snapshot = lock.snapshots.get(queue.pop());
    if (!snapshot) continue;
    for (const [name, version] of snapshot.dependencies) push(name, version);
    for (const [name, version] of snapshot.optionalDependencies) push(name, version);
  }
  return new Set(
    [...seen].map((key) => {
      const { name, version } = splitKey(key);
      return `${name}@${bareVersion(version)}`;
    }),
  );
}

// ── licences ─────────────────────────────────────────────────────────────────

/**
 * The licence a `package.json` declares, as one string: the SPDX `license` field, or the legacy
 * `{ type }` object, or the legacy `licenses` array joined with OR (each entry was an alternative).
 * `null` when it declares nothing.
 */
export function declaredLicence(pkg) {
  if (typeof pkg.license === "string") return pkg.license.trim();
  if (pkg.license && typeof pkg.license.type === "string") return pkg.license.type.trim();
  if (Array.isArray(pkg.licenses) && pkg.licenses.length > 0) {
    const types = pkg.licenses.map((l) => (typeof l === "string" ? l : l?.type)).filter(Boolean);
    if (types.length > 0) return types.length === 1 ? types[0] : `(${types.join(" OR ")})`;
  }
  return null;
}

/**
 * Does the SPDX expression admit use under the allow-list? `OR` needs one allowed branch (we pick
 * it); `AND` needs every branch; `X WITH Y` is allowed only as a whole listed term. Anything that
 * does not parse as SPDX is not allowed — that is what exceptions are for.
 *
 * @param {string | null} expression
 * @param {string[]} allow
 */
export function allowed(expression, allow = ALLOW) {
  if (!expression) return false;
  const tokens = expression.match(/\(|\)|[^\s()]+/g) ?? [];
  let at = 0;
  const peek = () => tokens[at];
  const fail = () => {
    throw new Error("unparseable");
  };
  // or := and ("OR" and)* ; and := term ("AND" term)* ; term := "(" or ")" | id ["WITH" id]
  function term() {
    if (peek() === "(") {
      at += 1;
      const value = or();
      if (peek() !== ")") fail();
      at += 1;
      return value;
    }
    const id = tokens[at];
    if (!id || ["AND", "OR", "WITH", ")"].includes(id.toUpperCase())) fail();
    at += 1;
    if (peek()?.toUpperCase() === "WITH") {
      at += 1;
      const exception = tokens[at];
      if (!exception) fail();
      at += 1;
      return allow.includes(`${id} WITH ${exception}`);
    }
    return allow.includes(id);
  }
  function and() {
    let value = term();
    while (peek()?.toUpperCase() === "AND") {
      at += 1;
      value = term() && value;
    }
    return value;
  }
  function or() {
    let value = and();
    while (peek()?.toUpperCase() === "OR") {
      at += 1;
      value = and() || value;
    }
    return value;
  }
  try {
    const value = or();
    return at === tokens.length ? value : false;
  } catch {
    return false;
  }
}

/**
 * Every installed package's manifest under `node_modules/.pnpm`, keyed `name@version`. pnpm's
 * virtual store holds each package once, at `.pnpm/<id>/node_modules/<name>`; the entries beside
 * it are links to its dependencies, which resolve to the same manifests and dedupe on the key.
 *
 * @param {string} nodeModules
 * @returns {Map<string, { licence: string | null, dir: string }>}
 */
export function installedManifests(nodeModules) {
  const index = new Map();
  const store = join(nodeModules, ".pnpm");
  if (!existsSync(store)) return index;
  for (const id of readdirSync(store)) {
    const inner = join(store, id, "node_modules");
    if (!existsSync(inner)) continue;
    let entries;
    try {
      entries = readdirSync(inner);
    } catch {
      continue;
    }
    for (const entry of entries) {
      const names = entry.startsWith("@")
        ? readdirSync(join(inner, entry)).map((child) => `${entry}/${child}`)
        : [entry];
      for (const name of names) {
        const manifest = join(inner, name, "package.json");
        if (!existsSync(manifest)) continue;
        let pkg;
        try {
          pkg = JSON.parse(readFileSync(manifest, "utf8"));
        } catch {
          continue;
        }
        const key = `${pkg.name}@${pkg.version}`;
        if (!index.has(key))
          index.set(key, { licence: declaredLicence(pkg), dir: join(inner, name) });
      }
    }
  }
  return index;
}

/**
 * The verdicts for every package the lockfile resolves. Pure: the self-test drives it with planted
 * inputs.
 *
 * @param {ReturnType<typeof parseLockfile>} lock
 * @param {Map<string, { licence: string | null }>} installed
 * @param {typeof EXCEPTIONS} exceptions
 */
export function evaluate(lock, installed, exceptions = EXCEPTIONS) {
  const production = productionClosure(lock);
  const byName = new Map(exceptions.map((e) => [e.name, e]));
  const used = new Set();
  const offences = [];
  const notHere = [];
  const missing = [];
  const counts = new Map();
  const applied = [];
  // A package every snapshot of which is `optional: true` is installed only where something needs
  // it — like a platform package, its absence here is expected rather than a stale install.
  const required = new Set();
  for (const [key, snapshot] of lock.snapshots) {
    if (snapshot.optional) continue;
    const { name, version } = splitKey(key);
    required.add(`${name}@${bareVersion(version)}`);
  }
  for (const [key, meta] of lock.packages) {
    const { name, version } = splitKey(key);
    const id = `${name}@${version}`;
    const found = installed.get(meta.version ? `${name}@${meta.version}` : id);
    if (!found) {
      if (meta.platform || (lock.snapshots.size > 0 && !required.has(id))) notHere.push(id);
      else missing.push(id);
      continue;
    }
    const licence = found.licence;
    counts.set(licence ?? "(none declared)", (counts.get(licence ?? "(none declared)") ?? 0) + 1);
    if (allowed(licence)) continue;
    const exception = byName.get(name);
    if (exception) used.add(name);
    if (!exception) {
      offences.push({ id, licence, why: "not on the allow-list and no exception names it" });
    } else if (exception.licence !== licence) {
      offences.push({
        id,
        licence,
        why: `its exception was written for ${JSON.stringify(exception.licence)} — the licence changed`,
      });
    } else if (exception.devOnly && production.has(id)) {
      offences.push({
        id,
        licence,
        why: "its exception is dev-only (D69: never the shipped product path) but it is in the production closure",
      });
    } else applied.push({ id, licence, exception, production: production.has(id) });
  }
  const lockNames = new Set([...lock.packages.keys()].map((key) => splitKey(key).name));
  for (const exception of exceptions) {
    if (!lockNames.has(exception.name)) {
      offences.push({
        id: exception.name,
        licence: exception.licence,
        why: "stale exception — the lockfile no longer has it",
      });
    }
  }
  return { offences, notHere, missing, counts, applied, production, used };
}

/**
 * One warning per pending ruling, naming every exception that waits on it. Printed on every
 * run: an exception that passes only until a ruling settles it must never look like a settled one.
 *
 * @param {typeof EXCEPTIONS} exceptions
 * @returns {string[]}
 */
export function pendingRulingWarnings(exceptions = EXCEPTIONS) {
  const byRuling = new Map();
  for (const exception of exceptions) {
    if (!exception.pendingRuling) continue;
    if (!byRuling.has(exception.pendingRuling)) byRuling.set(exception.pendingRuling, []);
    byRuling.get(exception.pendingRuling).push(`${exception.name} (${exception.licence})`);
  }
  return [...byRuling.entries()].map(
    ([ruling, names]) =>
      `⚠ PENDING RULING — ${names.length} exception(s) pass only until it is ruled: ` +
      `${names.join(", ")}. ${ruling}.`,
  );
}

// ── self-test ────────────────────────────────────────────────────────────────

const FIXTURE_LOCK = `lockfileVersion: '9.0'

importers:

  .:
    devDependencies:
      tool:
        specifier: ^1.0.0
        version: 1.0.0

  apps/web:
    dependencies:
      app-dep:
        specifier: ^1.0.0
        version: 1.0.0(peer@2.0.0)

packages:

  app-dep@1.0.0:
    resolution: {integrity: sha512-x}

  deep@1.0.0:
    resolution: {integrity: sha512-x}

  peer@2.0.0:
    resolution: {integrity: sha512-x}

  tool@1.0.0:
    resolution: {integrity: sha512-x}

  '@scope/native-linux@1.0.0':
    resolution: {integrity: sha512-x}
    cpu: [x64]
    os: [linux]

snapshots:

  app-dep@1.0.0(peer@2.0.0):
    dependencies:
      deep: 1.0.0
      peer: 2.0.0

  deep@1.0.0: {}

  peer@2.0.0: {}

  tool@1.0.0:
    optionalDependencies:
      '@scope/native-linux': 1.0.0

  '@scope/native-linux@1.0.0':
    optional: true
`;

function selfTest() {
  const results = [];
  const check = (name, ok) => results.push([name, ok]);

  // The allow-list is deny.toml's, read from deny.toml.
  const deny = readFileSync(join(ROOT, "deny.toml"), "utf8");
  const block = deny.match(/\[licenses\][\s\S]*?allow\s*=\s*\[([\s\S]*?)\]/);
  const denyAllow = block ? [...block[1].matchAll(/"([^"]+)"/g)].map((m) => m[1]) : [];
  check(
    "ALLOW is exactly deny.toml's [licenses] allow",
    JSON.stringify([...denyAllow].sort()) === JSON.stringify([...ALLOW].sort()),
  );

  // SPDX expressions.
  check("MIT is allowed", allowed("MIT"));
  check("GPL-3.0 is refused", !allowed("GPL-3.0"));
  check("(MIT OR GPL-3.0) is allowed — we take the MIT branch", allowed("(MIT OR GPL-3.0)"));
  check("MIT AND GPL-3.0 is refused", !allowed("MIT AND GPL-3.0"));
  check("Apache-2.0 WITH LLVM-exception is allowed", allowed("Apache-2.0 WITH LLVM-exception"));
  check(
    "MIT WITH Classpath-exception-2.0 is refused",
    !allowed("MIT WITH Classpath-exception-2.0"),
  );
  check("prose is refused", !allowed("SEE LICENSE IN LICENSE"));
  check("no licence is refused", !allowed(null));
  check("legacy { type } is read", declaredLicence({ license: { type: "MIT" } }) === "MIT");
  check(
    "legacy licenses[] becomes an OR",
    declaredLicence({ licenses: [{ type: "MIT" }, { type: "Apache-2.0" }] }) ===
      "(MIT OR Apache-2.0)",
  );

  // The lockfile and the production closure.
  const lock = parseLockfile(FIXTURE_LOCK);
  const production = productionClosure(lock);
  check("the closure follows dependencies through snapshots", production.has("deep@1.0.0"));
  check("the closure includes a resolved peer", production.has("peer@2.0.0"));
  check("a devDependency is not production", !production.has("tool@1.0.0"));
  check(
    "a platform package is marked",
    lock.packages.get("@scope/native-linux@1.0.0")?.platform === true,
  );
  check(
    "an optional-only snapshot is marked",
    lock.snapshots.get("@scope/native-linux@1.0.0")?.optional === true &&
      lock.snapshots.get("deep@1.0.0")?.optional === false,
  );

  const clean = new Map([
    ["app-dep@1.0.0", { licence: "MIT" }],
    ["deep@1.0.0", { licence: "ISC" }],
    ["peer@2.0.0", { licence: "Apache-2.0" }],
    ["tool@1.0.0", { licence: "BSD-3-Clause" }],
  ]);
  const ok = evaluate(lock, clean, []);
  check("a clean tree passes", ok.offences.length === 0 && ok.missing.length === 0);
  check("a platform package not installed here is listed, not failed", ok.notHere.length === 1);

  // DIRTY CONTROL (spec 035 A2): a GPL-3.0 dependency fails.
  const gpl = new Map(clean).set("deep@1.0.0", { licence: "GPL-3.0" });
  const dirty = evaluate(lock, gpl, []);
  check(
    "DIRTY CONTROL: a GPL-3.0 dependency fails the gate",
    dirty.offences.length === 1 && dirty.offences[0].id === "deep@1.0.0",
  );

  const mpl = new Map(clean).set("tool@1.0.0", { licence: "MPL-2.0" });
  const devException = [
    { name: "tool", licence: "MPL-2.0", devOnly: true, reason: "test tooling" },
  ];
  check(
    "a dev-only exception on a devDependency passes",
    evaluate(lock, mpl, devException).offences.length === 0,
  );
  const mplProd = new Map(clean).set("deep@1.0.0", { licence: "MPL-2.0" });
  const prodException = [
    { name: "deep", licence: "MPL-2.0", devOnly: true, reason: "claimed dev-only" },
  ];
  check(
    "a dev-only exception on a PRODUCTION package fails (D69)",
    evaluate(lock, mplProd, prodException).offences.length === 1,
  );
  const changed = new Map(clean).set("tool@1.0.0", { licence: "GPL-3.0" });
  check(
    "an exception does not cover a changed licence",
    evaluate(lock, changed, devException).offences.length === 1,
  );
  const stale = [...devException, { name: "gone", licence: "MPL-2.0", devOnly: true, reason: "x" }];
  check(
    "a stale exception fails",
    evaluate(lock, mpl, stale).offences.some((o) => o.id === "gone"),
  );
  const partial = new Map(clean);
  partial.delete("deep@1.0.0");
  check(
    "a lockfile package that is not installed is reported",
    evaluate(lock, partial, []).missing.length === 1,
  );
  const byAddress = parseLockfile(
    [
      "importers:",
      "  .:",
      "    dependencies:",
      "      '@own/ui':",
      "        specifier: https://host.test/ui.tar.gz",
      "        version: https://host.test/ui.tar.gz",
      "packages:",
      "  '@own/ui@https://host.test/ui.tar.gz':",
      "    resolution: {tarball: https://host.test/ui.tar.gz}",
      "    version: 0.2.3",
      "snapshots:",
      "  '@own/ui@https://host.test/ui.tar.gz': {}",
    ].join("\n"),
  );
  const own = (licence) => new Map([["@own/ui@0.2.3", { licence, dir: "" }]]);
  check(
    "a package installed from an address is found by the version it declares, and still judged",
    evaluate(byAddress, own("MIT"), []).missing.length === 0 &&
      evaluate(byAddress, own("MIT"), []).offences.length === 0 &&
      evaluate(byAddress, own("GPL-3.0-only"), []).offences.length === 1 &&
      evaluate(byAddress, new Map(), []).missing.length === 1,
  );
  const pending = pendingRulingWarnings([
    { name: "a", licence: "MPL-2.0", reason: "x", pendingRuling: "D69 — ships" },
    { name: "a-linux", licence: "MPL-2.0", reason: "x", pendingRuling: "D69 — ships" },
    { name: "b", licence: "0BSD", reason: "settled" },
  ]);
  check(
    "a pending-ruling exception is warned about, grouped by ruling; a settled one is not",
    pending.length === 1 &&
      pending[0].includes("a (MPL-2.0), a-linux (MPL-2.0)") &&
      !pending[0].includes("b ("),
  );
  check(
    "the real lightningcss exceptions are marked pending (D69)",
    pendingRulingWarnings().some((w) => w.includes("lightningcss (MPL-2.0)") && w.includes("D69")),
  );

  const failures = results.filter(([, passed]) => !passed);
  for (const [name] of failures) console.error(`  ${RED}self-test FAILED${OFF}: ${name}`);
  if (failures.length > 0) {
    console.error(
      `${RED}js-licences self-test: ${failures.length} of ${results.length} cases failed${OFF}`,
    );
    process.exit(1);
  }
  return results.length;
}

// ── main ─────────────────────────────────────────────────────────────────────

function main() {
  const total = selfTest();
  if (process.argv.includes("--self-test")) {
    console.log(
      `${GREEN}js-licences self-test ok${OFF}: ${total} cases — a GPL-3.0 dependency fails, a dev-only ` +
        "exception on a production package fails, a changed licence and a stale exception fail, " +
        "and the allow-list equals deny.toml's",
    );
    for (const warning of pendingRulingWarnings()) console.log(`${YELLOW}${warning}${OFF}`);
    return;
  }

  const lockPath = join(ROOT, "pnpm-lock.yaml");
  const nodeModules = join(ROOT, "node_modules");
  if (!existsSync(join(nodeModules, ".pnpm"))) {
    console.error(
      `${RED}js-licences: node_modules/.pnpm is absent — the gate reads licences from installed ` +
        `packages. Run: pnpm install --frozen-lockfile${OFF}`,
    );
    process.exit(1);
  }
  const lock = parseLockfile(readFileSync(lockPath, "utf8"));
  if (lock.packages.size === 0) {
    console.error(
      `${RED}js-licences: the lockfile parsed to zero packages — that is not a pass.${OFF}`,
    );
    process.exit(1);
  }
  const installed = installedManifests(nodeModules);
  const { offences, notHere, missing, counts, applied } = evaluate(lock, installed);

  const summary = [...counts.entries()].sort((a, b) => b[1] - a[1]);
  console.log(`${DIM}Licences of the ${lock.packages.size} lockfile packages read here:${OFF}`);
  for (const [licence, count] of summary)
    console.log(`${DIM}  ${String(count).padStart(4)}  ${licence}${OFF}`);
  if (applied.length > 0) {
    console.log(`${DIM}Exceptions applied (each names one package and its reason):${OFF}`);
    for (const { id, licence, exception, production } of applied) {
      console.log(
        `${DIM}  ${id}  ${licence ?? "(none declared)"}  [${production ? "production closure" : "dev only"}] — ${exception.reason}${OFF}`,
      );
    }
  }
  for (const warning of pendingRulingWarnings()) console.log(`${YELLOW}${warning}${OFF}`);
  if (notHere.length > 0) {
    console.log(
      `${YELLOW}  ${notHere.length} platform-specific or optional-only package(s) are not installed on this platform, so ` +
        `their licence was not read here (CI reads the Linux ones):${OFF} ${DIM}${notHere.join(", ")}${OFF}`,
    );
  }

  if (missing.length > 0) {
    console.error(
      `\n${RED}js-licences: ${missing.length} lockfile package(s) are not installed — node_modules does ` +
        `not match pnpm-lock.yaml. Run: pnpm install --frozen-lockfile${OFF}`,
    );
    for (const id of missing.slice(0, 20)) console.error(`  ${id}`);
    process.exit(1);
  }
  if (offences.length > 0) {
    console.error("");
    for (const { id, licence, why } of offences) {
      console.error(`${RED}✗${OFF} ${id}  ${licence ?? "(none declared)"} — ${why}`);
    }
    console.error(
      `\n${RED}js-licences: ${offences.length} package(s) outside the policy${OFF} (constitution II; ` +
        "allow-list = deny.toml). Replace the package, or add an exception naming it, its licence " +
        "and the reason — never widen the allow-list.",
    );
    process.exit(1);
  }
  console.log(
    `${GREEN}js-licences ok${OFF}: ${lock.packages.size - notHere.length} package(s) read, every one ` +
      `allowed or excepted with a reason (${applied.length} exception(s), of which ` +
      `${applied.filter((a) => a.exception.pendingRuling).length} pending a ruling — ` +
      `see the warning above; self-test ${total} cases)`,
  );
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
