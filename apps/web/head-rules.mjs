// SPDX-License-Identifier: Apache-2.0
/**
 * Head rules the SERVER enforces, after the framework has rendered.
 *
 * ## The one rule here, and the defect it prevents
 *
 * Spec 016 FR-028: *"Every indexable 200 response MUST emit exactly one absolute canonical …
 * **every redirect, 404, 410, and 500 MUST emit none.**"* Without this rule the second half holds
 * for the 404s and fails for the 500s, on the two most-linked URLs in the market.
 *
 * Measured on a real build served against a dead API, without this rule:
 *
 * ```
 * /       status=500  canonical=https://now.ever.co/
 * /tags   status=500  canonical=https://now.ever.co/tags
 * /daily  status=500  canonical=
 * /stats  status=500  canonical=
 * ```
 *
 * The split is the same mechanism as the duplicate canonical `src/single-canonical.tsx` documents,
 * seen from the other side. A route registers its head tags as it renders; `/` and `/tags` declare
 * their canonical OUTSIDE the async boundary, so it is already in the head when the loader throws
 * and the error boundary swaps the body. `/daily` and `/stats` declare theirs inside the resolved
 * `<Show>`, which never opens on a failure, so they never register one.
 *
 * So a 500 on the domain root would tell a crawler: *this failure page is the canonical version of
 * `https://now.ever.co/`.* That is worse than a bare 500 — it is an instruction to index the
 * outage under the URL of the product.
 *
 * ## Why the rule is at the boundary rather than in the pages
 *
 * The error boundary cannot un-declare a tag a route already registered; by the time it runs, the
 * tag is in the head collector. Moving every canonical inside its page's resolved branch WOULD fix
 * it and is the wrong trade for the reason `single-canonical.tsx` records — `/about` would then
 * lose its canonical whenever the counters API is down, on a page that is otherwise careful to
 * render through exactly that outage.
 *
 * The status, on the other hand, is known here and nowhere earlier. One rule, one place, applied to
 * every route including ones nobody has written yet: **if this response is not a 200, it publishes
 * no canonical.** A page cannot opt out of it by accident.
 *
 * ## What it deliberately does not do
 *
 * It does not add, reorder or rewrite anything, and it does not touch a 200. A page that publishes
 * the wrong canonical, or two of them, is a different defect with its own guard
 * (`e2e/canonical-cardinality.spec.ts`) — this is not a place to be clever about head contents.
 *
 * Held by `src/head-rules.test.ts`, including the control that a 200 passes through byte-identical.
 */

/**
 * Every `<link rel="canonical">` element, matched as a whole tag.
 *
 * Deliberately tolerant about attribute order and quoting, because the framework's serializer is
 * free to change both, and a regex that only matched today's output would silently stop working —
 * the failure mode being a canonical that survives on a 500 again, with nothing to say so.
 *
 * Non-greedy up to the first `>`, so it can never swallow the markup after a tag.
 */
const CANONICAL_LINK = /<link\b[^>]*\brel=["']?canonical["']?[^>]*>/gi;

/**
 * The canonical, removed unless this response is a 200.
 *
 * @param {string} html The rendered document.
 * @param {number} status The HTTP status this document will be served with.
 * @returns {string} The document, unchanged for a 200 and with every canonical link dropped
 *   otherwise.
 */
export function canonicalOnlyOn200(html, status) {
  if (status === 200) return html;
  return html.replace(CANONICAL_LINK, "");
}
