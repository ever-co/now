// SPDX-License-Identifier: Apache-2.0
/**
 * The OG cards (share plugin): what an Ever Now link unfurls into. Real PNG bytes off the real
 * lanes, and the same 404 discipline as the HTML routes — a probe-shaped URL must not mint a
 * plausible card, because scrapers cache whatever they are shown.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN, postClaim, putListing, uniqueHandle } from "./helpers";

const PNG_MAGIC = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

test("a seller's card is a real PNG and the page points scrapers at it", async ({
  page,
  request,
}) => {
  const handle = uniqueHandle("ogseller");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  const card = await request.get(`${E2E_WEB}/og/${handle}.png`);
  expect(card.status()).toBe(200);
  expect(card.headers()["content-type"]).toBe("image/png");
  const bytes = await card.body();
  expect(bytes.subarray(0, 8).equals(PNG_MAGIC)).toBe(true);
  expect(bytes.length).toBeGreaterThan(2000);

  await page.goto(`/@${handle}`);
  await expect(page.locator('meta[property="og:image"]')).toHaveAttribute(
    "content",
    `${ORIGIN}/og/${handle}.png`,
  );
  await expect(page.locator('meta[name="twitter:card"]')).toHaveAttribute(
    "content",
    "summary_large_image",
  );
});

test("a tag board's card exists exactly when the board does", async ({ page, request }) => {
  const tag = uniqueHandle("ogtag");
  // Before any claim: the board does not exist, so neither does its card.
  const before = await request.get(`${E2E_WEB}/og/tag/${tag}.png`);
  expect(before.status()).toBe(404);

  await postClaim({ seller: uniqueHandle("ogclaimer"), tag, amountMinor: 2500 });
  const after = await request.get(`${E2E_WEB}/og/tag/${tag}.png`);
  expect(after.status()).toBe(200);
  const bytes = await after.body();
  expect(bytes.subarray(0, 8).equals(PNG_MAGIC)).toBe(true);

  await page.goto(`/tag/${tag}`);
  await expect(page.locator('meta[property="og:image"]')).toHaveAttribute(
    "content",
    `${ORIGIN}/og/tag/${tag}.png`,
  );
});

test("an agents board is shared with its own picture, and a tag only agents hold has one", async ({
  page,
  request,
}) => {
  const tag = uniqueHandle("ogagents");
  const agent = uniqueHandle("ogagent");
  await postClaim({ seller: agent, tag, amountMinor: 2500, market: "agent" });

  // The bare page exists, so its picture must too.
  for (const path of [`/tag/${tag}`, `/tag/${tag}?market=agents`]) {
    await page.goto(path);
    const named = path.includes("?") ? "?market=agent" : "";
    await expect(page.locator('meta[property="og:image"]')).toHaveAttribute(
      "content",
      `${ORIGIN}/og/tag/${tag}.png${named}`,
    );
    const card = await request.get(`${E2E_WEB}/og/tag/${tag}.png${named}`);
    expect(card.status(), path).toBe(200);
    expect((await card.body()).subarray(0, 8).equals(PNG_MAGIC)).toBe(true);
  }
});

test("probe-shaped card URLs 404 like their pages do", async ({ request }) => {
  // A reserved word is a page, never a seller — and never a card.
  expect((await request.get(`${E2E_WEB}/og/docs.png`)).status()).toBe(404);
  // A handle nobody holds unfurls as nothing (the HTML sales surface is not a card's business).
  expect((await request.get(`${E2E_WEB}/og/${uniqueHandle("nobody")}.png`)).status()).toBe(404);
  // Off the .png spelling there is nothing here at all.
  expect((await request.get(`${E2E_WEB}/og/docs`)).status()).toBe(404);
});
