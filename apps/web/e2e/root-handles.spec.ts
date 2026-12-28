// SPDX-License-Identifier: Apache-2.0
/**
 * The root-namespace regime on real responses (pages-and-ia.md): handles live at
 * `now.ever.co/<handle>`; the legacy `/t/` namespace answers 301 forever; reserved names are pages,
 * never markets; malformed names get an honest 404 instead of an API round-trip.
 *
 * The page is `now.ever.co/@<handle>`. This suite's stack runs with
 * `EVER_NOW_BARE_HANDLE_PAGES` unset, so the bare address still answers here, and both are held;
 * `at-handles.spec.ts` holds the switch turned off.
 *
 * The predicate itself is unit-held in `src/reserved.test.ts` — these tests are what prove the
 * route and the production server actually consult it, which no unit test can.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN, putListing, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

test("a seller's market is served at the root URL", async ({ page }) => {
  const handle = uniqueHandle("e2e-root");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  // Both addresses render the page, and both name the `@` one as canonical — the bare address
  // while it still answers, too.
  for (const address of [`/@${handle}`, `/${handle}`]) {
    await page.goto(address);
    await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
    // No card for this seller, so the market's own h1 names the page — written as an address, the
    // way the card and the held-handle page write it (`~/market/view`). Under a card there is no
    // `.market-handle` at all; profile-jsonld.spec.ts holds that branch.
    await expect(page.locator("h1.market-handle")).toHaveText(`@${handle}`);
    // The page names its own root address as canonical — the /t/ era must not linger in metadata.
    await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
      "href",
      `${ORIGIN}/@${handle}`,
    );
  }
});

test("the legacy /t/ page URL answers 301 to the root", async () => {
  const handle = uniqueHandle("e2e-root-301");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  const response = await fetch(`${WEB}/t/${handle}`, { redirect: "manual" });
  expect(response.status).toBe(301);
  // Tolerant of an absolutized Location — what matters is where it lands: the `@` address, in one
  // hop, never the bare one the switch may already have turned into a 404.
  expect(response.headers.get("location")).toMatch(new RegExp(`/@${handle}$`));
  // An encoded letter is decoded once, not encoded again: `/t/%65…` lands on `/@e…`.
  const encoded = await fetch(`${WEB}/t/%65${handle.slice(1)}`, { redirect: "manual" });
  expect(encoded.status).toBe(301);
  expect(encoded.headers.get("location")).toMatch(new RegExp(`/@${handle}$`));

  // And following the redirect (fetch's default) reaches the real market page.
  const followed = await fetch(`${WEB}/t/${handle}`, {
    headers: { accept: "text/html,application/xhtml+xml" },
  });
  expect(followed.status).toBe(200);
  expect(await followed.text()).toContain("data-market");
});

test("the markdown projection lives at the root and its /t/ alias 301s", async () => {
  const handle = uniqueHandle("e2e-root-md");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  for (const address of [`/@${handle}.md`, `/${handle}.md`]) {
    const markdown = await fetch(`${WEB}${address}`);
    expect(markdown.status, address).toBe(200);
    expect(markdown.headers.get("content-type")).toContain("text/markdown");
    expect(await markdown.text()).toContain(handle);
  }
  // And negotiated on the page URL itself, at both addresses.
  for (const address of [`/@${handle}`, `/${handle}`]) {
    const negotiated = await fetch(`${WEB}${address}`, { headers: { accept: "text/markdown" } });
    expect(negotiated.status, address).toBe(200);
    expect(negotiated.headers.get("content-type")).toContain("text/markdown");
    expect(negotiated.headers.get("vary")).toContain("accept");
  }

  const legacy = await fetch(`${WEB}/t/${handle}.md`, { redirect: "manual" });
  expect(legacy.status).toBe(301);
  expect(legacy.headers.get("location")).toBe(`/@${handle}.md`);
});

test("a reserved word never renders a market", async () => {
  // Control first (constitution VII): the substring probe below demonstrably finds a market
  // where one exists — without this, "not found on /dashboard" could be a broken probe passing.
  const control = uniqueHandle("e2e-root-res");
  await putListing(control, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });
  const seller = await fetch(`${WEB}/${control}`, { headers: { accept: "text/html" } });
  expect(await seller.text()).toContain("data-market");

  for (const reserved of ["dashboard", "admin", "today", "docs"]) {
    const response = await fetch(`${WEB}/${reserved}`, { headers: { accept: "text/html" } });
    const body = await response.text();
    expect(body, `/${reserved} must not be a market`).not.toContain("data-market");
    // Behind the `@` a reserved word is no seller either: the plain 404, without an API read.
    const at = await fetch(`${WEB}/@${reserved}`, { headers: { accept: "text/html" } });
    expect(at.status, `/@${reserved} must 404`).toBe(404);
    expect(await at.text(), `/@${reserved} must not be a market`).not.toContain("data-market");
  }

  // /admin is ruled off this origin entirely (D26: now-admin.ever.co) — on now.ever.co it must stay a
  // hard 404 forever, so it is the reserved name whose status can be pinned without going stale
  // when a future page route lands.
  const admin = await fetch(`${WEB}/admin`, { headers: { accept: "text/html" } });
  expect(admin.status).toBe(404);
});

test("a malformed handle 404s instead of fetching", async ({ page }) => {
  // "/x" (C2: all 1-2 char names reserved) and "/UPPER" (fails the handle shape). If the gate
  // were missing, the route would fetch the API, get "no such seller", and throw — the honest
  // 404 page rendering is itself the evidence the string was rejected before any fetch.
  //
  // One precision, added when FR-017's case-normalising 301 landed: "/x" still reaches the route
  // without any upstream call at all, but "/UPPER" now costs `serve.mjs` ONE bounded
  // `GET /v1/handles/upper` before it gets here — the redirect has to know whether anybody holds
  // the canonical spelling, and `upper` is a well-formed name. It answers "available", nothing
  // redirects, and this 404 is unchanged. The PROFILE API is still untouched by both, which is
  // what FR-019 governs; the same trade is already made, and documented, for `/tag/Marketing`.
  for (const path of ["/x", "/UPPER", "/@x", "/@@x", "/@"]) {
    const response = await fetch(`${WEB}${path}`, { headers: { accept: "text/html" } });
    expect(response.status, `${path} must 404`).toBe(404);
    expect(await response.text()).not.toContain("data-market");
  }
  // The 404 is a real page saying what it is, not a blank body vacuously lacking a market.
  await page.goto("/UPPER");
  await expect(page.locator("h1")).toHaveText("Nothing lives at this address");
});

test("a mixed-case spelling of a HELD handle 301s to the canonical one, once", async () => {
  // Spec 018 FR-017: "a valid non-canonical handle spelling for a published seller MUST issue one
  // server-side 301 to the canonical root URL".
  //
  // `HANDLE` is lowercase by construction, so a `reserved.ts` that classified every capital letter
  // as RESERVED would make the root route answer a 404 — the available-handle one, so a visitor
  // who typed a capital, or followed a link a mail client had title-cased, would be told the
  // seller's name is FREE while the seller's page sits one byte away. That is worse than a plain
  // dead end, and a search engine reading it draws the same conclusion.
  const handle = uniqueHandle("e2e-root-case");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });

  const upper = handle.toUpperCase();
  const response = await fetch(`${WEB}/${upper}`, {
    redirect: "manual",
    headers: { accept: "text/html" },
  });
  expect(response.status, "a held seller's mixed-case URL is a permanent redirect").toBe(301);
  expect(response.headers.get("location")).toMatch(new RegExp(`/${handle}$`));

  // The `@` address folds the same way, and stays on the `@` form.
  const at = await fetch(`${WEB}/@${upper}`, {
    redirect: "manual",
    headers: { accept: "text/html" },
  });
  expect(at.status).toBe(301);
  expect(at.headers.get("location")).toMatch(new RegExp(`/@${handle}$`));
  const atFollowed = await fetch(`${WEB}/@${upper}`, { headers: { accept: "text/html" } });
  expect(atFollowed.status).toBe(200);
  expect(await atFollowed.text()).toContain("data-market");

  // ONE hop: following it lands on the market itself, not on another redirect.
  const followed = await fetch(`${WEB}/${upper}`, { headers: { accept: "text/html" } });
  expect(followed.status).toBe(200);
  expect(followed.redirected).toBe(true);
  expect(await followed.text()).toContain("data-market");

  // The markdown alias takes the same treatment, so an agent reading `/HANDLE.md` is not the one
  // reader still sent to a dead end.
  const markdown = await fetch(`${WEB}/${upper}.md`, { redirect: "manual" });
  expect(markdown.status).toBe(301);
  expect(markdown.headers.get("location")).toMatch(new RegExp(`/${handle}\\.md$`));
  const atMarkdown = await fetch(`${WEB}/@${upper}.md`, { redirect: "manual" });
  expect(atMarkdown.status).toBe(301);
  expect(atMarkdown.headers.get("location")).toMatch(new RegExp(`/@${handle}\\.md$`));

  // THE CONTROL, and the reason the redirect asks the API rather than rewriting every capital it
  // sees: a mixed-case spelling of a name NOBODY holds is not improved by a hop to the same
  // refusal, so it keeps its honest 404. This is also what keeps `/UPPER` at 404 above.
  const unheld = await fetch(`${WEB}/${uniqueHandle("e2e-root-free").toUpperCase()}`, {
    redirect: "manual",
    headers: { accept: "text/html" },
  });
  expect(unheld.status, "an unheld mixed-case name must not redirect").toBe(404);
});

test("a valid handle nobody holds is an available-handle page with a true 404", async () => {
  // The gap the suite missed first time: malformed handles 404'd, but a WELL-FORMED unknown
  // handle threw upstream and 500'd — found by probing the deployed page. The name is real
  // inventory, so the page sells it; the status stays 404 so probed names are never indexed.
  const nobody = uniqueHandle("e2e-nobody");
  const response = await fetch(`${WEB}/${nobody}`);
  expect(response.status).toBe(404);
  expect(await response.text()).toContain("is available");
  // The `@` address says the same, naming the handle once, without its address `@` doubled.
  const at = await fetch(`${WEB}/@${nobody}`);
  expect(at.status).toBe(404);
  const body = await at.text();
  expect(body).toContain(`@${nobody} is available`);
  expect(body).not.toContain(`@@${nobody}`);
});
