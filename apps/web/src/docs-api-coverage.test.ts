// SPDX-License-Identifier: Apache-2.0
/**
 * `/docs/api` says, in its own first paragraph, that it lists **every route the server mounts**.
 * This is what makes that sentence true instead of aspirational.
 *
 * Without it the sentence drifts. Once, the router mounted 51 paths and the page listed 33 — eighteen
 * missing, and not trivia: the whole `/v1/checkout` family, which is how a purchase is actually
 * paid on any deployment with a real payment rail (the direct bid and claim lanes answer 402 and
 * point at it), and `/v1/my/slots/{id}/relay`, the only buyer-to-seller channel after a sale. An
 * operator reading the reference cover to cover could find neither the purchase path nor the
 * fulfilment path.
 *
 * A prose claim of completeness rots the next time a route lands. A test does not.
 *
 * ## Why parse the Rust rather than call the server
 *
 * The question is "does the reference cover the surface", which is answerable from the router's
 * own `.route(…)` literals and needs no database, no Postgres and no running process — so it can
 * live in the fast unit gate that already runs on every change, rather than in an integration
 * suite that is skipped without a database. The parse is deliberately dumb: a literal path string
 * inside `.route(`. If somebody builds a path by concatenation the parse will miss it, which is
 * why the first assertion pins the COUNT it expects to find — a regex that silently matched
 * nothing is the classic way a guard like this goes green over an empty set.
 */

import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * Resolved from the working directory: Vitest runs with `apps/web` as its root. The second
 * candidate covers a run invoked from the repository root, and `locate` throws rather than
 * returning a path that does not exist, so a wrong guess fails loudly instead of scanning nothing.
 */
function locate(...segments: string[]): string {
  for (const base of [join(process.cwd(), "..", ".."), process.cwd()]) {
    const candidate = join(base, ...segments);
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(`cannot locate ${segments.join("/")} from ${process.cwd()}`);
}

/** `/v1/tags/{slug}/board` and `/v1/tags/{s}/board` name one route; the parameter's spelling is free. */
const shape = (path: string) => path.replace(/\{[^}]+\}/g, "{}");

/**
 * The router's mounted paths, with the one nest prefix applied.
 *
 * `/sse` is mounted inside a `realtime` router that the site nests at `/rt`, so the address a
 * caller uses — and the address the reference lists — is `/rt/sse`. Hard-coding the single nest
 * here is honest: the alternative is a Rust parser, and one special case with a comment is easier
 * to trust than a parser that is wrong in a way nobody notices.
 */
function mountedPaths(): string[] {
  const source = readFileSync(locate("crates", "api", "src", "lib.rs"), "utf8");
  const literals = [...source.matchAll(/\.route\(\s*"([^"]+)"/g)].flatMap((match) =>
    match[1] ? [match[1]] : [],
  );
  return literals.map((path) => (path === "/sse" ? "/rt/sse" : path));
}

/** Every `path:` in the reference's own route table. */
function documentedPaths(): string[] {
  const source = readFileSync(locate("apps", "web", "src", "routes", "docs", "api.tsx"), "utf8");
  return [...source.matchAll(/^\s+path: "([^"]+)",$/gm)].flatMap((match) =>
    match[1] ? [match[1]] : [],
  );
}

/**
 * Rows the page writes with the concrete extension a caller actually requests. The route literal
 * is `/og/{name}`, and the page lists `/og/{handle}.png` because `.png` is not optional — the
 * handler 404s off that spelling. Mapped rather than allowlisted, so the route is still COVERED
 * and a genuinely undocumented `/og/*` route would still fail.
 */
const SPELLED_WITH_EXTENSION: Record<string, string> = {
  "/og/{}.png": "/og/{}",
  "/og/moment/{}.png": "/og/moment/{}",
  "/og/tag/{}.png": "/og/tag/{}",
  "/badge/{}.svg": "/badge/{}",
  // The badge lane serves TWO representations off one route literal, and the extension is what
  // picks between them — so both spellings map to the same mounted path and neither is a phantom.
  "/badge/{}.json": "/badge/{}",
};

const canonical = (path: string) => {
  const shaped = shape(path);
  return SPELLED_WITH_EXTENSION[shaped] ?? shaped;
};

describe("the API reference covers every route the router mounts", () => {
  const mounted = mountedPaths();
  const documented = documentedPaths();

  it("finds a plausible number of routes on both sides", () => {
    // The control. Both regexes are brittle by design — a refactor that stops writing literal
    // paths in `.route(` calls, or that renames the `path:` field, would otherwise make every
    // assertion below pass over an empty comparison.
    expect(mounted.length).toBeGreaterThan(40);
    expect(documented.length).toBeGreaterThan(40);
    expect(mounted).toContain("/v1/checkout/intents");
    expect(documented).toContain("/v1/checkout/intents");
  });

  it("documents every mounted path", () => {
    const covered = new Set(documented.map(canonical));
    const missing = mounted.map(canonical).filter((path) => !covered.has(path));
    expect(missing).toEqual([]);
  });

  it("documents nothing the router does not mount", () => {
    // The other direction, and not decoration: a route deleted from the router while its row
    // stayed here would leave the reference describing an endpoint that answers 404, which is
    // worse for a caller than an omission — they would write code against it.
    const real = new Set(mounted.map(canonical));
    const phantom = documented.map(canonical).filter((path) => !real.has(path));
    expect(phantom).toEqual([]);
  });
});
