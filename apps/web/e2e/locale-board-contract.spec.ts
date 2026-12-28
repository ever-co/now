// SPDX-License-Identifier: Apache-2.0
/**
 * D19 Phase 3.1 at the HTTP boundary: a locale-scoped rank claim belongs only to that locale's
 * board. The unscoped board is a separate board, not a roll-up and not a fallback for `de-be`.
 *
 * This catches either read path dropping its locale predicate. Both absence assertions carry a
 * positive row from the same response, so an empty or wrong board cannot make isolation pass.
 */

import { expect, test } from "@playwright/test";
import { API, postClaim, uniqueHandle } from "./helpers";

type ClaimBoard = {
  tag: string;
  locale: string;
  market: string;
  rows: { seller: string }[];
};

test("unscoped, de-be, and de-de claims stay on separate HTTP boards", async ({ request }) => {
  const tag = uniqueHandle("locale-board");
  const unscopedSeller = uniqueHandle("locale-global");
  const deBeSeller = uniqueHandle("locale-debe");
  const deDeSeller = uniqueHandle("locale-dede");

  await postClaim({ seller: unscopedSeller, tag, amountMinor: 700 });
  await postClaim({ seller: deBeSeller, tag, locale: "de-be", amountMinor: 900 });
  await postClaim({ seller: deDeSeller, tag, locale: "de-de", amountMinor: 800 });

  const unscopedResponse = await request.get(
    `${API}/v1/tags/${encodeURIComponent(tag)}/claims?market=human`,
  );
  const deBeResponse = await request.get(
    `${API}/v1/tags/${encodeURIComponent(tag)}/claims?market=human&locale=de-be`,
  );
  const deDeResponse = await request.get(
    `${API}/v1/tags/${encodeURIComponent(tag)}/claims?market=human&locale=de-de`,
  );
  expect(unscopedResponse.status()).toBe(200);
  expect(deBeResponse.status()).toBe(200);
  expect(deDeResponse.status()).toBe(200);

  const unscoped = (await unscopedResponse.json()) as ClaimBoard;
  const deBe = (await deBeResponse.json()) as ClaimBoard;
  const deDe = (await deDeResponse.json()) as ClaimBoard;
  expect(unscoped).toMatchObject({ tag, locale: "", market: "human" });
  expect(deBe).toMatchObject({ tag, locale: "de-be", market: "human" });
  expect(deDe).toMatchObject({ tag, locale: "de-de", market: "human" });

  const unscopedSellers = unscoped.rows.map((row) => row.seller);
  expect(unscopedSellers.length).toBeGreaterThan(0);
  expect(unscopedSellers).toContain(unscopedSeller);
  expect(unscopedSellers).not.toContain(deBeSeller);
  expect(unscopedSellers).not.toContain(deDeSeller);

  const deBeSellers = deBe.rows.map((row) => row.seller);
  expect(deBeSellers.length).toBeGreaterThan(0);
  expect(deBeSellers).toContain(deBeSeller);
  expect(deBeSellers).not.toContain(unscopedSeller);
  expect(deBeSellers).not.toContain(deDeSeller);

  const deDeSellers = deDe.rows.map((row) => row.seller);
  expect(deDeSellers.length).toBeGreaterThan(0);
  expect(deDeSellers).toContain(deDeSeller);
  expect(deDeSellers).not.toContain(unscopedSeller);
  expect(deDeSellers).not.toContain(deBeSeller);
});
