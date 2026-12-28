// SPDX-License-Identifier: Apache-2.0
/**
 * Exactly one canonical link on a seller page, in every state it can be in.
 *
 * A page can emit TWO: if the card-without-a-market arm and the market arm each carry their own
 * `<link rel="canonical">` naming the same URL, `@solidjs/meta` accumulates tags rather than
 * replacing them, so a render where both conditions had held leaves both behind. A Linux CI
 * runner reproduces that where local runs and a real browser may not.
 *
 * That commit changed no test, which is why this file exists. The proof it needs is CARDINALITY,
 * and nothing in the suite was measuring it:
 *
 *  - `root-handles.spec.ts` asserted `toHaveAttribute("href", …)` on the locator, which throws on
 *    two matches — a strict-mode violation reporting "resolved to 2 elements". That is how the
 *    defect surfaced, but it only covers the market-only case and it reports a duplicate as a
 *    locator error rather than as the SEO defect it is.
 *  - `docs.spec.ts` has `canonicalHref(html)`, which returns the FIRST canonical it finds. An
 *    accessor that stops at the first match cannot see a second one by construction.
 *  - `ssr-check.mjs` asserts presence, not count.
 *
 * So every assertion here counts, and the raw-SSR half reads the bytes a crawler receives rather
 * than a hydrated DOM.
 *
 * # Which of these is the detector, measured rather than assumed
 *
 * Run against the two-arm shape, **exactly one test goes red:** "a card that GAINS a market". The
 * four raw-SSR assertions and the plain hydrated one all pass WITH the defect present, and that is
 * not a criticism of them — it is the finding. The server never emits two: with both resources
 * resolved before the HTML is flushed only the market arm's condition holds. A single page load in
 * a browser never emits two either. The duplicate needs the profile arm to render and the market
 * arm to render AFTER it, which is why a slow runner reproduces it and fast local repeats of the
 * market-only page do not.
 *
 * The others stay because they pin cardinality in states the detector does not visit — a
 * profile-only page, a 404 — and because the next person to touch this route will not know which
 * arm is dangerous. But if this file is ever trimmed, the transition test is the one that must
 * survive: the rest would go green again on the very defect they were added for.
 *
 * # What is still NOT explained, said plainly
 *
 * The transition above is a real defect and this file holds it shut. It does **not** explain a
 * duplicate on `root-handles.spec.ts`, which loads a market-only seller with a fresh `page.goto` —
 * no navigation, no card arm, nothing to transition from — and which the two-arm shape does not
 * turn red. That mechanism is open.
 *
 * Two duplicate tags carrying the same server-stamped `data-sm` would not show that they came from
 * one call site rather than two. `@solidjs/meta`'s client provider makes that shape impossible:
 * `getElement()` adopts a server tag by `[data-sm="<id>"]` and immediately does
 * `removeAttribute("data-sm")`, and a tag it creates instead is never stamped at all — so an
 * adopted tag and a created one can never both carry the attribute, and two stamped tags would
 * mean the SERVER emitted two, which the four raw-SSR assertions here rule out. Recorded because a
 * wrong explanation that sounds mechanical costs more than an open question does.
 *
 * # The 404 arms publish nothing, deliberately
 *
 * Canonicalising a 404 asks a crawler to index the name we just said nobody holds. Both 404 shapes
 * are covered — a valid handle nobody claimed, and a malformed one — because they are different
 * code paths: the first is decided after two lookups, the second from the string alone.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { API, ORIGIN, putListing, sellerSession, uniqueHandle } from "./helpers";

/**
 * EVERY canonical href in the document head, in order.
 *
 * Deliberately not `canonicalHref`'s "first match wins" shape. The whole failure being guarded
 * against is a second tag, and an accessor that returns one string can only ever report that a
 * canonical exists — which was true the entire time the page was serving two.
 */
function canonicalHrefs(html: string): string[] {
  const head = /<head[^>]*>([\s\S]*?)<\/head>/i.exec(html)?.[1] ?? html;
  return (head.match(/<link[^>]*>/gi) ?? [])
    .filter((tag) => /rel="canonical"/i.test(tag))
    .map((tag) => /href="([^"]+)"/i.exec(tag)?.[1] ?? "");
}

async function ssr(path: string): Promise<{ status: number; html: string }> {
  const response = await fetch(`${E2E_WEB}${path}`);
  return { status: response.status, html: await response.text() };
}

/** A seller with a profile card and no listing — the arm that owned the second canonical. */
async function profileOnly(handle: string): Promise<void> {
  // `sellerSession` rather than a fresh `apiSession`, so the account that claims the handle is the
  // same one `putListing` acts as. Minting a second identity here left the handle owned by a
  // stranger and every combined-state test failed with "claim your handle before listing" — the
  // API being right about ownership while the fixture had two sellers and thought it had one.
  const token = await sellerSession(handle);
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: `Card ${handle}`,
      bio: "A card without a market.",
      kind: "human",
      links: [],
    }),
  });
  if (!response.ok) {
    throw new Error(`my/profile answered ${response.status}: ${await response.text()}`);
  }
}

test("the raw SSR carries exactly one canonical for a market-only seller", async () => {
  const handle = uniqueHandle("canon-market");
  await putListing(handle, { floorMinor: 7000 });

  const { status, html } = await ssr(`/@${handle}`);
  expect(status).toBe(200);
  expect(canonicalHrefs(html)).toEqual([`${ORIGIN}/@${handle}`]);
});

test("the raw SSR carries exactly one canonical for a profile-only seller", async () => {
  const handle = uniqueHandle("canon-card");
  await profileOnly(handle);

  const { status, html } = await ssr(`/@${handle}`);
  expect(status).toBe(200);
  expect(canonicalHrefs(html)).toEqual([`${ORIGIN}/@${handle}`]);
});

test("the raw SSR carries exactly one canonical when a seller has BOTH a card and a market", async () => {
  // The state the duplicate came from: both halves present, both arms' conditions satisfiable.
  const handle = uniqueHandle("canon-both");
  await profileOnly(handle);
  await putListing(handle, { floorMinor: 7000 });

  const { status, html } = await ssr(`/@${handle}`);
  expect(status).toBe(200);
  expect(canonicalHrefs(html)).toEqual([`${ORIGIN}/@${handle}`]);
});

test("the bare address, while it still answers, names the @ address as its canonical", async () => {
  // 2026-12-12: the page moved to `/@{handle}`. The bare address renders the same page until
  // `EVER_NOW_BARE_HANDLE_PAGES` turns it off, and it must not compete with the `@` one meanwhile.
  const handle = uniqueHandle("canon-bare");
  await profileOnly(handle);
  await putListing(handle, { floorMinor: 7000 });

  const { status, html } = await ssr(`/${handle}`);
  expect(status).toBe(200);
  expect(canonicalHrefs(html)).toEqual([`${ORIGIN}/@${handle}`]);
});

test("a 404 publishes NO canonical, for either shape of 404", async () => {
  // A valid handle nobody holds: decided after both lookups come back empty.
  const unclaimed = uniqueHandle("canon-nobody");
  for (const address of [`/@${unclaimed}`, `/${unclaimed}`]) {
    const available = await ssr(address);
    expect(available.status, address).toBe(404);
    expect(canonicalHrefs(available.html)).toEqual([]);
  }

  // A malformed handle: refused from the string alone, without touching the API.
  const malformed = await ssr("/NotAHandle");
  expect(malformed.status).toBe(404);
  expect(canonicalHrefs(malformed.html)).toEqual([]);
});

test("the hydrated page holds exactly one canonical, with the right href", async ({ page }) => {
  // The raw SSR was ALWAYS correct — one tag, right href — while the browser was the thing serving
  // two. Counting in the DOM is what closes the gap the SSR assertions above cannot see.
  const handle = uniqueHandle("canon-dom");
  await profileOnly(handle);
  await putListing(handle, { floorMinor: 7000 });

  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toBeVisible();
  const canonical = page.locator('link[rel="canonical"]');
  await expect(canonical).toHaveCount(1);
  await expect(canonical).toHaveAttribute("href", `${ORIGIN}/@${handle}`);
});

test("a card that GAINS a market keeps exactly one canonical", async ({ page }) => {
  // The transition the duplicate actually needed: the profile arm renders, then the market arrives
  // and the market arm renders too. Driven as a state change rather than hoped for as a timing
  // accident — five uncontrolled repeats of the market-only page never reproduced the CI failure,
  // and a test that cannot make the transition happen is not proof that it is safe.
  const handle = uniqueHandle("canon-gains");
  await profileOnly(handle);

  await page.goto(`/@${handle}`);
  await expect(page.locator("p.market-note")).toBeVisible();
  await expect(page.locator('link[rel="canonical"]')).toHaveCount(1);

  await putListing(handle, { floorMinor: 7000 });
  await page.goto(`/@${handle}`);
  await expect(page.locator("[data-market]")).toBeVisible();

  const canonical = page.locator('link[rel="canonical"]');
  await expect(canonical).toHaveCount(1);
  await expect(canonical).toHaveAttribute("href", `${ORIGIN}/@${handle}`);
});
