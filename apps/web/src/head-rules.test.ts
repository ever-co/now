// SPDX-License-Identifier: Apache-2.0
/**
 * A response that is not a 200 publishes no canonical.
 *
 * ## The defect
 *
 * Spec 016 FR-028 has two halves and only the first was held. Measured on a real build served
 * against a dead API, before `head-rules.mjs` existed:
 *
 * ```
 * /       status=500  canonical=https://now.ever.co/
 * /tags   status=500  canonical=https://now.ever.co/tags
 * /daily  status=500  canonical=
 * /stats  status=500  canonical=
 * ```
 *
 * So a 500 on the domain root told a crawler that the outage page was the canonical version of
 * `https://now.ever.co/`. The 404s were already clean, which is why the whole class looked fine:
 * the pages whose canonical sits inside their resolved `<Show>` never register one on a failure,
 * and the pages that declare it outside had already registered it before the loader threw.
 *
 * ## Why the rule is tested here rather than end to end
 *
 * Producing a real 500 in the e2e stack means breaking the API mid-suite, which would take every
 * other spec down with it. The rule is a pure function of the document and the status, so it is
 * tested as one — and the status is a parameter here for exactly the reason it is a parameter in
 * `serve.mjs`: it is the one fact the framework does not have when it renders the head.
 *
 * `e2e/canonical-cardinality.spec.ts` keeps the other side: the 200s that must carry exactly one,
 * and the 404s that must carry none through the whole real stack.
 */

import { describe, expect, it } from "vitest";

import { canonicalOnlyOn200 } from "../head-rules.mjs";

const CANONICAL = '<link data-sm="0050" rel="canonical" href="https://now.ever.co/"/>';
const doc = (extra = "") =>
  `<html><head><title>Ever Now</title>${CANONICAL}<meta name="robots" content="noindex"/>${extra}</head><body><p>hi</p></body></html>`;

describe("canonicalOnlyOn200", () => {
  it("leaves a 200 byte-identical", () => {
    // The control, and the one that matters most: this function runs on EVERY html response, so a
    // version that quietly rewrote a successful page would be a site-wide defect with no symptom.
    const html = doc();
    expect(canonicalOnlyOn200(html, 200)).toBe(html);
  });

  it("drops the canonical from a 500", () => {
    const out = canonicalOnlyOn200(doc(), 500);
    expect(out).not.toContain("canonical");
    // Everything else survives — the error surface still needs its shell, its title and its
    // `noindex`, and this rule is not a place to be clever about head contents.
    expect(out).toContain("<title>Ever Now</title>");
    expect(out).toContain('name="robots"');
    expect(out).toContain("<p>hi</p>");
  });

  it("drops it from a 404, a 410 and a 301 too", () => {
    for (const status of [404, 410, 301, 302, 503]) {
      expect(canonicalOnlyOn200(doc(), status), `status ${status}`).not.toContain("canonical");
    }
  });

  it("drops every canonical, not just the first", () => {
    // Belt and braces against the duplicate `src/single-canonical.tsx` fixes upstream: if two ever
    // reach here again on an error response, both must go.
    const out = canonicalOnlyOn200(doc(CANONICAL), 500);
    expect(out).not.toContain("canonical");
  });

  it("tolerates the attribute order and quoting the serializer happens to use", () => {
    // A regex that only matched today's output would silently stop working, and the failure mode
    // is a canonical surviving on a 500 again with nothing to say so.
    const variants = [
      '<link rel=canonical href="https://now.ever.co/">',
      "<link href='https://now.ever.co/' rel='canonical'>",
      '<link REL="CANONICAL" href="https://now.ever.co/"/>',
    ];
    for (const variant of variants) {
      expect(canonicalOnlyOn200(`<head>${variant}</head>`, 500), variant).toBe("<head></head>");
    }
  });

  it("leaves other link elements alone", () => {
    // `icon`, `preload` and `stylesheet` are legitimately on an error page — the 500 surface is
    // the shell, and a shell with no stylesheet is a worse error page than one with a stray tag.
    const head =
      '<head><link rel="icon" href="/favicon.svg"/><link rel="preload" href="/f.woff2" as="font"/></head>';
    expect(canonicalOnlyOn200(head, 500)).toBe(head);
  });
});
