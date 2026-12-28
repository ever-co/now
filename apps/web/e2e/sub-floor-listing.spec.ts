// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 45 — D47's fallback: a seller who is **listed but not auctioned**, and what their
 * public page owes a visitor.
 *
 * # The shape, and the failure it prevents
 *
 * Not every seller has time for sale at every moment. A rate that cannot reach the minimum sale for
 * the block they want, a seller who has claimed a name and written a card and listed nothing yet —
 * both land in the same state, and D47 rules what it looks like: the profile stays live, the rank
 * they paid for stays visible, the links stay clickable, and **there is no bid or buy path at all**.
 *
 * The failure this guards is the dead door. A purchase control on a seller with no listing is a
 * button that cannot complete: a buyer presses it, the API refuses, and the refusal is about a
 * state they had no way to see. `dashboard-settings.spec.ts` holds the seller's side of this (the
 * settings matrix derives `listed_not_auctioned` server-side, in one transaction with the round, so
 * the page cannot say "not auctioned" while showing locked fields). Nothing has ever held the
 * BUYER's side — what the public page shows a stranger who arrives on it.
 *
 * # The control is a second seller, in the same run
 *
 * Every absence below is asserted twice: once on the seller with no listing, and once on a seller
 * who has one, whose page must carry exactly the control the first page must not. Without that
 * pair, "no buy button" is satisfied by a page that failed to render, by a selector that was
 * renamed, and by a market that is broken for everybody.
 */

import { expect, type Page, test } from "@playwright/test";
import { postClaim, putListing, putProfile, sellerSession, uniqueHandle } from "./helpers";

/** The JSON-LD document a page publishes about its seller, or `null` when it publishes none. */
async function jsonLd(page: Page): Promise<Record<string, unknown> | null> {
  const raw = await page.locator('script[type="application/ld+json"]').first().textContent();
  return raw ? (JSON.parse(raw) as Record<string, unknown>) : null;
}

test("a seller with no listing keeps their page, their rank and their links — and offers no way to buy", async ({
  page,
}) => {
  const tag = uniqueHandle("sf-tag");

  // ── The seller this row is about ──────────────────────────────────────────
  //
  // A real identity: a name, a bio, a link, and a rank they paid for. Everything except a listing.
  const quiet = uniqueHandle("sf-quiet");
  await sellerSession(quiet);
  await putProfile(quiet, {
    display_name: "Iris Vale",
    bio: "Ships small things carefully.",
    links: [{ kind: "website", url: "https://example.com/iris", label: "Site" }],
  });
  await postClaim({ seller: quiet, tag, amountMinor: 5_000 });

  const response = await page.goto(`/@${quiet}`);
  // A real page, not a 404 and not a redirect: a seller who is not selling is a person, never a
  // gap in the inventory. This is also the control for every absence that follows.
  expect(response?.status()).toBe(200);

  // What they keep: the card, the rank, the links.
  await expect(page.locator("[data-profile-name]")).toHaveText("Iris Vale");
  const body = (await page.locator("main").textContent()) ?? "";
  expect(body).toContain(quiet);
  expect(body).toContain("Ships small things carefully.");
  expect(body).toContain(tag);
  expect(body).toContain("Ranked on");
  const link = page.locator(".profile-links a").first();
  // The seller's label for the link, and the host it actually goes to — every pill names its
  // destination now, because the `/out/{id}` href makes the browser's own status bar say
  // "now.ever.co" for a place Ever Now does not control (`profile/view.ts::linkHost`). This test's
  // subject is a seller who is NOT selling, which is exactly who most needs their links intact.
  await expect(link).toHaveText("Site example.com");
  // Through the click-counting redirect, like every profile link — a seller who is not selling
  // still learns that somebody followed them.
  await expect(link).toHaveAttribute("href", /^\/out\//);

  // The honest label. It says the state AND that the profile is unaffected, because a visitor who
  // reads only "not selling" is left wondering whether the page is broken or the person is gone.
  expect(body).toContain("Not selling right now");
  expect(body).toContain("The profile and its links stay live.");
  // …and it offers somewhere to go rather than ending in a full stop.
  await expect(page.locator('main a[href="/today"]')).not.toHaveCount(0);

  // ── The absence, on a page proved to have rendered ────────────────────────
  await expect(page.locator("[data-market]")).toHaveCount(0);
  await expect(page.locator("[data-bid-submit]")).toHaveCount(0);
  await expect(page.locator("[data-charged]")).toHaveCount(0);
  await expect(page.locator("[data-slot-range]")).toHaveCount(0);
  // No price of any kind: a figure with no way to act on it is the same dead end wearing a label.
  expect(body).not.toMatch(/\$\d/);

  // The machine-readable half agrees. A seller with no listing publishes a Service and no `offers`
  // — there is nothing to describe — so a crawler cannot advertise time that cannot be bought.
  const document = await jsonLd(page);
  expect(document).not.toBeNull();
  expect(document?.["@type"]).toBe("Service");
  expect(document).not.toHaveProperty("offers");
});

test("CONTROL: a seller who IS listed carries the whole buy path on the same template", async ({
  page,
}) => {
  // The other half of every assertion above. If this failed, the first test would be describing a
  // broken market rather than D47's fallback — and a suite that only ever looked at the quiet
  // seller could not tell those apart.
  const selling = uniqueHandle("sf-live");
  await sellerSession(selling);
  await putProfile(selling, { display_name: "Nils Ekman", bio: "Available." });
  await putListing(selling, { blockMinutes: 60, floorMinor: 6_000 });

  const response = await page.goto(`/@${selling}`);
  expect(response?.status()).toBe(200);
  await expect(page.locator("[data-profile-name]")).toHaveText("Nils Ekman");

  // Everything the quiet page must not have, this one must.
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expect(page.locator("[data-bid-submit]")).toHaveCount(1);
  await expect(page.locator("[data-charged]")).toHaveAttribute("data-minor", "6300");
  await expect(page.locator("[data-slot-range]")).toBeVisible();

  // And the sentence that belongs to the other state is absent here — the label is a statement
  // about this seller, not a fixture of the template.
  const body = (await page.locator("main").textContent()) ?? "";
  expect(body).not.toContain("Not selling right now");

  // The offer the quiet seller could not make is published for this one.
  const document = await jsonLd(page);
  expect(document?.["@type"]).toBe("Service");
  expect(document).toHaveProperty("offers");
});
