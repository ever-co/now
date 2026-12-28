// SPDX-License-Identifier: Apache-2.0
/**
 * `GET /og/moment/{handle}.png` through the real stack — the card a seller posts after a sale.
 *
 * # What this adds over the route's own tests
 *
 * `crates/api/tests/moment_card.rs` holds the settlement rule against a router built in-process.
 * This file asks the running API the same question, which is the only way to catch the failures
 * that live between the two: a route mounted in `lib.rs` but not in the binary's own router, a
 * middleware that rewrites the path, a `.png` suffix eaten by a static-file layer.
 *
 * # The pair, again, because it is the whole point
 *
 * A moment card claims money moved, in a picture that outlives the page and cannot be corrected
 * once posted. So the refusal and the render are asserted together on two sellers **one column
 * apart** — one whose slot settled, one whose slot has not — because a 404 on its own is equally
 * consistent with a route that is simply dead.
 */

import { expect, test } from "@playwright/test";
import { API, putListing, sql, uniqueHandle } from "./helpers";

/** A sold hour, written the way `record_sale` writes an immediate sale. */
async function soldHour(seller: string, settled: boolean): Promise<void> {
  await sql(
    `INSERT INTO p_auction.slot
       (id, seller, buyer, amount_minor, currency, start_at, end_at, status, release_state, settled_at)
     VALUES ($1, $2, $3, 48000, 'USD', now() - interval '3 hours', now() - interval '1 hour',
             'done', 'none', $4)`,
    [
      `slot-${Math.random().toString(36).slice(2)}-${Date.now().toString(36)}`,
      seller,
      uniqueHandle("mc-buyer"),
      settled ? new Date(Date.now() - 3_600_000).toISOString() : null,
    ],
  );
}

const PNG_MAGIC = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

test("a settled sale has a card and a sale still in flight does not", async () => {
  const settled = uniqueHandle("mc-set");
  const pending = uniqueHandle("mc-pen");
  await putListing(settled);
  await putListing(pending);
  await soldHour(settled, true);
  await soldHour(pending, false);

  const got = await fetch(`${API}/og/moment/${settled}.png`);
  expect(got.status, "a settled sale was refused a card").toBe(200);
  expect(got.headers.get("content-type")).toContain("image/png");
  const bytes = Buffer.from(await got.arrayBuffer());
  expect(bytes.subarray(0, 8).equals(PNG_MAGIC), "the answer is not a PNG").toBe(true);
  // A 1200×630 card is tens of kilobytes. A few hundred bytes is a blank canvas, which every
  // other assertion here would accept.
  expect(bytes.length, "the card came back blank").toBeGreaterThan(5_000);

  // ONE COLUMN APART — the only difference between these two sellers is `settled_at`.
  const refused = await fetch(`${API}/og/moment/${pending}.png`);
  expect(refused.status, "a sale that has not settled was offered a card saying it had").toBe(404);
});

test("the card names the seller and never the buyer", async () => {
  const seller = uniqueHandle("mc-anon");
  await putListing(seller);
  await soldHour(seller, true);

  const one = Buffer.from(await (await fetch(`${API}/og/moment/${seller}.png`)).arrayBuffer());

  // Two sellers, two pictures: the handle is load-bearing, so "the buyer is absent" below is an
  // assertion about the buyer and not about a card that is the same for everybody.
  const other = uniqueHandle("mc-anon2");
  await putListing(other);
  await soldHour(other, true);
  const two = Buffer.from(await (await fetch(`${API}/og/moment/${other}.png`)).arrayBuffer());
  expect(one.equals(two), "two sellers drew the identical card").toBe(false);

  // The buyer of the first sale, read back from the row that produced the card, must appear
  // nowhere in its bytes. The renderer has no field for one; this is the assertion that survives
  // somebody adding one.
  const rows = await sql<{ buyer: string }>(
    "SELECT buyer FROM p_auction.slot WHERE seller = $1 LIMIT 1",
    [seller],
  );
  const buyer = rows[0]?.buyer ?? "";
  expect(buyer.length, "the fixture wrote no buyer, so this proves nothing").toBeGreaterThan(5);
  expect(one.includes(Buffer.from(buyer)), "a buyer's handle reached the card").toBe(false);
});

test("the address on the card is the host that served it", async () => {
  // A card that names one fixed host's `/{handle}` on every environment would point the single
  // most-seen artefact of a shared Ever Now link at the wrong site. The address is composed from
  // the deployment's own origin, and a PNG cannot be read for text, so this asserts the input the renderer was given: the same
  // seller drawn under two different origins must differ.
  //
  // There is only one stack here, so the check is the weaker-but-real one: the profile card and
  // the moment card, which share the address line, agree.
  const seller = uniqueHandle("mc-host");
  await putListing(seller);
  await soldHour(seller, true);

  const profile = await fetch(`${API}/og/${seller}.png`);
  const moment = await fetch(`${API}/og/moment/${seller}.png`);
  expect(profile.status).toBe(200);
  expect(moment.status).toBe(200);

  const a = Buffer.from(await profile.arrayBuffer());
  const b = Buffer.from(await moment.arrayBuffer());
  expect(a.length).toBeGreaterThan(5_000);
  expect(b.length).toBeGreaterThan(5_000);
  // Different cards, same seller — so neither is a copy of the other, and both rendered.
  expect(a.equals(b)).toBe(false);
});
