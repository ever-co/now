// SPDX-License-Identifier: Apache-2.0
/**
 * The rank-claim surface (D34/D48): claim from the dashboard,
 * see your standing, get displaced, raise — with the D74 2.12 money rule held by an absence
 * assertion: you pay the FULL amount you enter and it ADDS to your day standing; the words
 * "top up" appear nowhere, because the product does not sell "pay the difference".
 *
 * Identity mirrors the bid lane: the session PINS the seller server-side — a signed-in claim
 * naming somebody else in the body ranks the SESSION's handle anyway; a dead session is 401.
 *
 * The last test covers the dashboard overview, not the tags view. It lives here
 * anyway: being outranked is the only thing that makes the strip's outbid item exist, and that
 * displacement is already this file's opening act.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, apiSession, claimHandle, gotoDashboard, postClaim, uniqueHandle } from "./helpers";

test("claim, get displaced, raise — the panel and the public board agree", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("ranker");
  const tag = uniqueHandle("boost");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // Claim $25 through the real form. The boards panel is its own view now (the
  // dashboard's blocks are separate mini-pages the sidebar switches between).
  await gotoDashboard(page, "tags");
  await page.fill("#claim-tag", tag);
  await page.fill("#claim-amount", "25");
  await page.getByRole("button", { name: "Pay and claim" }).click();
  const row = page.locator(`[data-position-tag="${tag}"]`);
  await expect(row.locator("[data-position-rank]")).toHaveText("#1");
  await expect(row.locator("[data-position-mine]")).toHaveText("$25.00");

  // A rival outbids from the guest lane; my panel tells me the truth on next load.
  await postClaim({ seller: uniqueHandle("rival"), tag, amountMinor: 4000 });
  await gotoDashboard(page, "tags");
  await expect(row.locator("[data-position-rank]")).toHaveText("#2");
  await expect(row).toContainText("$40.00");

  // Top up: pay $20 MORE (the full amount entered, never a difference) → day total $45 → #1.
  await page.fill("#claim-tag", tag);
  await page.fill("#claim-amount", "20");
  await page.getByRole("button", { name: "Pay and claim" }).click();
  await expect(row.locator("[data-position-mine]")).toHaveText("$45.00");
  await expect(row.locator("[data-position-rank]")).toHaveText("#1");

  // D74 2.12's wording rule, as an absence with its control: the panel explains additive
  // full-amount payment and never says "top up".
  const panelText = (await page.locator("[data-dash-tags]").textContent()) ?? "";
  expect(panelText).toContain("adds to what you have already paid");
  expect(panelText.toLowerCase()).not.toContain("top up");

  // The public board agrees with the panel, and carries the sell-side door back in.
  await page.goto(`/tag/${tag}`);
  await expect(page.locator("main")).toContainText(handle);
  // ...carrying the tag, so the claim form opens on the board the visitor was reading rather
  // than empty (the same prefill the home widget and /tags hand over).
  //
  // WHICH form, and therefore which parameter name, depends on the deployment: `/claim` where a
  // checkout rail is installed, the dashboard's rank panel where there is none. An assertion
  // that named the dashboard unconditionally would stay green on a page hardcoded to it — and
  // the seller doors would answer 401 on the deployment that has a checkout. `seller-doors.spec.ts` owns the full statement; this line does not agree with
  // a literal. Read from the stack, never from an environment variable: the server owns the fact.
  const terms = (await (await fetch(`${API}/v1/checkout/terms`)).json()) as Record<string, unknown>;
  const element = terms.checkout === true && terms.tos !== "" && terms.privacy !== "";
  await expect(page.locator("[data-claim-cta]")).toHaveAttribute(
    "href",
    element
      ? `/claim?tag=${encodeURIComponent(tag)}`
      : `/dashboard?claim_tag=${encodeURIComponent(tag)}`,
  );
});

test("a signed-in claim is pinned to the session's handle — the body cannot spend as anyone else", async () => {
  const handle = uniqueHandle("pinned");
  const tag = uniqueHandle("pin-tag");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);

  const spoofed = await fetch(`${API}/v1/tags/${encodeURIComponent(tag)}/claims`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      seller: "somebody-else",
      amount_minor: 700,
      currency: "USD",
      market: "human",
      idempotency_key: uniqueHandle("pin-key"),
    }),
  });
  expect(spoofed.ok).toBe(true);

  const board = await fetch(`${API}/v1/tags/${encodeURIComponent(tag)}/claims`);
  const rows = ((await board.json()) as { rows: { seller: string }[] }).rows;
  expect(rows.map((r) => r.seller)).toContain(handle);
  expect(rows.map((r) => r.seller)).not.toContain("somebody-else");

  // A dead session is a 401 on the money path, never a quiet guest claim.
  const dead = await fetch(`${API}/v1/tags/${encodeURIComponent(tag)}/claims`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": "not-a-live-token" },
    body: JSON.stringify({
      seller: "guest-x",
      amount_minor: 700,
      currency: "USD",
      market: "human",
      idempotency_key: uniqueHandle("dead-key"),
    }),
  });
  expect(dead.status).toBe(401);

  // A session WITHOUT a handle cannot rank: rank belongs to a seller (409 says claim one).
  const handleless = await apiSession(`${uniqueHandle("nohandle")}@example.test`);
  const refused = await fetch(`${API}/v1/tags/${encodeURIComponent(tag)}/claims`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": handleless },
    body: JSON.stringify({
      seller: "irrelevant",
      amount_minor: 700,
      currency: "USD",
      market: "human",
      idempotency_key: uniqueHandle("nh-key"),
    }),
  });
  expect(refused.status).toBe(409);
});

test("outranked on a board — the strip says so on first load, and Top up reaches the panel", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("outranked");
  const tag = uniqueHandle("retake");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // $12 clears the $5 entry a first claim of the day must reach (D55, the rank lane's one number).
  await gotoDashboard(page, "tags");
  await page.fill("#claim-tag", tag);
  await page.fill("#claim-amount", "12");
  await page.getByRole("button", { name: "Pay and claim" }).click();
  await expect(page.locator(`[data-position-tag="${tag}"] [data-position-rank]`)).toHaveText("#1");

  // The absence with its control: the strip is already on the page — this account has a handle
  // and no listing, so it carries THAT item — and the same locator finds no outbid item while
  // the board is still mine. Waiting on "#1" above is what makes the zero a state rather than a
  // page that has not caught up yet.
  const strip = page.locator("[data-dash-attention]");
  // "Outranked", not "Outbid", and the spec follows the page rather than the page following
  // the spec. `docs/product/vocabulary.md` gives the rank lane its own noun — a placement is a
  // CLAIM, never a bid — and records it as a COMPLIANCE requirement (C1: the penny-auction
  // pattern-match is why "auction" is banned from this lane's merchant-facing copy at all).
  // `dashboard/attention.ts` and its unit test use that noun, and so does this locator.
  const outbid = strip.getByRole("listitem").filter({ hasText: `Outranked on ${tag}` });
  await expect(strip).toBeVisible();
  // The control has to match the LOCATOR, not just the container: a visible strip proves the
  // section exists, while the zero below is a claim about `getByRole("listitem")` inside it.
  // Exactly one item stands here — the no-listing one this account earns by having a handle and
  // no market — so the role lookup is proven to resolve before its absence means anything.
  await expect(strip.getByRole("listitem")).toHaveCount(1);
  await expect(outbid).toHaveCount(0);

  // A rival takes #1 from the guest lane. The acceptance is "on first load", so a fresh
  // navigation is what proves it — never a revalidation an action on this page happened to fire.
  await postClaim({ seller: uniqueHandle("rival"), tag, amountMinor: 3000 });
  // The overview, deliberately: the attention strip sits ABOVE the view and belongs to the whole
  // account, so an outbid has to reach the reader on the page they land on — not only on the one
  // panel that already shows the standing they lost.
  await gotoDashboard(page);
  await expect(outbid).toBeVisible();
  await expect(outbid).toContainText("$12.00");
  await expect(outbid).toContainText("$30.00");

  // The CTA is the item's whole point: the strip walks you to a control, it never carries one.
  //
  // The strip SELECTS the boards view (`?view=tags`) rather than pointing at a `#dash-tags`
  // fragment. A fragment with no target STILL sets `location.hash`, so a hash would prove nothing;
  // a selected view cannot fail that way, because the panel is not in the document at all until
  // the link works. Arriving at it is therefore the whole proof.
  //
  // The link carries the TAG as well as the view. Landing on the boards view with an
  // empty claim form would make the one fact the item already knows — which board you lost — be
  // retyped by the person it was telling to act. `claim_tag` is the hand-off that panel already
  // reads from three other doors (the home widget, the board CTA, /claim).
  // "Top up" for the same reason: a claim ADDS to what you have paid onto that board today, so
  // climbing costs the difference — and "Raise" reads as an auction verb on the one lane that
  // must not sound like one. The label does not touch the link's DESTINATION, which the
  // assertion below pins as the whole href.
  const raise = outbid.getByRole("link", { name: "Top up" });
  // Asserted as the WHOLE href, deliberately. Parsing the two parameters out of the URL would be
  // a weaker test wearing a stronger-sounding comment: it would still pass when the link gains a
  // parameter it should not carry, or loses one it never names. The href IS the hand-off, so
  // equality is the assertion, and a change to the link shape has to be made in the open here
  // rather than absorbed by a lookup that shrugs.
  await expect(raise).toHaveAttribute("href", `?view=tags&claim_tag=${tag}`);
  // The control, before the click: the panel this link promises is genuinely not here yet, so
  // its appearance below is the link working rather than the page having always shown it.
  await expect(page.locator("#dash-tags")).toHaveCount(0);
  await raise.click();
  const tagsPanel = page.locator("#dash-tags[data-dash-tags]");
  await expect(tagsPanel).toBeVisible();
  await expect(tagsPanel).toBeInViewport();
  // ARRIVING is not the whole promise — arriving READY is. The href assertion above is about a
  // string; this is about the form the seller has to fill in, and it is the half a changed
  // attribute could not break silently.
  await expect(page.locator("#claim-tag")).toHaveValue(tag);
  // The control on that prefill: the AMOUNT is deliberately NOT carried. What a climb costs is
  // the decision this form exists to take, and the minimum is server-stated policy — a to-do
  // item filling it in would be a number somebody else chose.
  await expect(page.locator("#claim-amount")).toHaveValue("");
});
