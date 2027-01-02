// SPDX-License-Identifier: Apache-2.0
/**
 * Exactly one `<link rel="canonical">` on every public marketplace surface — counted, not sought.
 *
 * ## The defect
 *
 * Spec 016 FR-028: *"Every indexable 200 response MUST emit exactly one absolute canonical …
 * every redirect, 404, 410, and 500 MUST emit none."* Its requirements checklist item CHK030 asks
 * for tests that count **exact cardinality**, and that word is the whole point of this file.
 *
 * A suspending route (`/`, `/today`, `/tags`, `/about`, `/sell`) re-renders under `app.tsx`'s
 * Suspense boundary, and `@solidjs/meta` appends `link` tags rather than replacing them, so one
 * declaration can be serialized twice: two canonical elements with the same `data-sm` id and the
 * same href. Routes that do not suspend (`/stats`, `/daily`, `/docs`, `/pricing`, `/manifesto`)
 * serialize it once either way. `src/single-canonical.tsx`
 * documents the mechanism and closes it; this file is the proof over the bytes.
 *
 * `e2e/canonical.spec.ts` counts cardinality on the seller profile route only. Nothing else counts
 * it on the discovery surfaces, and the accessor most specs reach for
 * (`docs.spec.ts::canonicalHref`) returns the FIRST match, so it stays green on a page that
 * publishes two.
 *
 * ## Why raw HTTP with redirects disabled
 *
 * FR-027 and FR-029 are about the response, not the rendered document: a redirect must be a real
 * HTTP response before any HTML exists, and a redirect must publish no canonical at all. A
 * browser that follows the redirect can only ever see the destination's head. So every request
 * here is a bare `fetch` with `redirect: "manual"`, and the status is asserted alongside the
 * count.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { ORIGIN } from "./helpers";

/**
 * EVERY canonical href in the document head, in order.
 *
 * The same accessor `canonical.spec.ts` uses, and deliberately not a "first match wins" one: an
 * accessor that returns a single string can only ever report that a canonical exists, which was
 * true the entire time these pages were serving two.
 */
function canonicalHrefs(html: string): string[] {
  const head = /<head[^>]*>([\s\S]*?)<\/head>/i.exec(html)?.[1] ?? html;
  return (head.match(/<link[^>]*>/gi) ?? [])
    .filter((tag) => /rel="canonical"/i.test(tag))
    .map((tag) => /href="([^"]+)"/i.exec(tag)?.[1] ?? "");
}

async function raw(path: string): Promise<{ status: number; html: string }> {
  const response = await fetch(`${E2E_WEB}${path}`, { redirect: "manual" });
  const type = response.headers.get("content-type") ?? "";
  const html = type.includes("text/html") ? await response.text() : "";
  return { status: response.status, html };
}

/**
 * The routes Feature 016 owns that render without a fixture, and the canonical each must publish.
 *
 * `/tag/{slug}` is absent on purpose: it needs a claimed tag, and `tag-canonical.spec.ts` already
 * owns that route's redirect and canonical behaviour with the fixture to build one. What was
 * missing everywhere was the COUNT, which is what this table supplies.
 */
const OWNED: readonly { path: string; canonical: string }[] = [
  { path: "/", canonical: "/" },
  // The alias. Its canonical points at `/` — which is exactly why it must publish only one:
  // two tags naming the same target still ask a crawler to reconcile a page with itself.
  { path: "/today", canonical: "/" },
  { path: "/?scope=all", canonical: "/?scope=all" },
  // A market variant canonicalises onto its scope's URL (the route file's stated stance), so the
  // count and the target are two different assertions and both belong here.
  { path: "/?market=agent", canonical: "/" },
  { path: "/hire", canonical: "/hire" },
  // A later page of one kind names the first as its own.
  { path: "/hire?market=agents&after=selling.aaa", canonical: "/hire?market=agents" },
  { path: "/tags", canonical: "/tags" },
  { path: "/sell/tags", canonical: "/sell/tags" },
  { path: "/daily", canonical: "/daily" },
  { path: "/stats", canonical: "/stats" },
  { path: "/about", canonical: "/about" },
  { path: "/sell", canonical: "/sell" },
];

for (const { path, canonical } of OWNED) {
  test(`${path} publishes exactly one canonical`, async () => {
    const { status, html } = await raw(path);
    // The control: a page that failed to render would publish zero canonicals and satisfy
    // "not more than one" without ever being the page under test.
    expect(status, path).toBe(200);
    expect(html.length, path).toBeGreaterThan(1000);
    expect(canonicalHrefs(html), path).toEqual([`${ORIGIN}${canonical}`]);
  });
}

test("a filtered tag index canonicalises to the index, exactly once", async () => {
  // `/tags?q=` is a server-side filter, so it is a distinct render of the same resource — the
  // shape most likely to grow a second tag when somebody adds a conditional arm for the
  // "nothing matched" state. FR-029: a query variant not selected for independent indexing
  // canonicalises to its base URL rather than becoming a second page.
  const { status, html } = await raw("/tags?q=zzzznope");
  expect(status).toBe(200);
  expect(canonicalHrefs(html)).toEqual([`${ORIGIN}/tags`]);
});

test("an unknown path publishes no canonical at all", async () => {
  // FR-028's other half. A canonical on a 404 asks a crawler to index a page we have just said
  // does not exist.
  const { status, html } = await raw("/this-path-has-no-route-016");
  expect(status).toBe(404);
  expect(canonicalHrefs(html)).toEqual([]);
});

test("an unclaimed tag board 404s and publishes no canonical", async () => {
  const { status, html } = await raw("/tag/basket-weaving-zzz-016");
  expect(status).toBe(404);
  expect(canonicalHrefs(html)).toEqual([]);
});

test("a malformed daily archive 404s and publishes no canonical", async () => {
  const { status, html } = await raw("/daily/not-a-date");
  expect(status).toBe(404);
  expect(canonicalHrefs(html)).toEqual([]);
});

/*
 * FR-027's redirect half — "a redirect is an HTTP response before any HTML, never a link
 * element" — is NOT re-asserted here. `tag-canonical.spec.ts` owns it with the fixture the
 * assertion needs: `serve.mjs` asks the API for a slug's canonical form, so only a tag somebody
 * has actually claimed can produce the 301, and a version of that test written without the claim
 * would pass on a 404 while appearing to prove a redirect.
 */
