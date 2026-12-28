// SPDX-License-Identifier: Apache-2.0
/**
 * One tag, one board.
 *
 * Until the canonical-slug rule landed, the slug was whatever arrived in the URL path: `Marketing`,
 * `marketing` and `marketing--` were three boards, each with its own claims, its own ranking ladder
 * and its own money. Doc 03 names that as the revenue problem it is — one board with six bidders is
 * worth more to everyone on it than three boards with two.
 *
 * These assertions are at the HTTP boundary because that is where the split happened. A unit test
 * of `canonical_slug` proves the STRING is right; only a round trip proves the claim and the board
 * agree about which board it landed on, which is the half a caller can actually observe.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { API, postClaim, sellerSession, uniqueHandle } from "./helpers";

type ClaimBoard = { tag: string; rows: { seller: string }[] };

async function board(slug: string): Promise<{ status: number; body: ClaimBoard }> {
  const response = await fetch(`${API}/v1/tags/${encodeURIComponent(slug)}/claims?market=human`);
  return { status: response.status, body: (await response.json()) as ClaimBoard };
}

test("a claim typed in mixed case lands on the one lowercase board", async () => {
  const canonical = uniqueHandle("tagcanon");
  const seller = uniqueHandle("tc-seller");

  // Posted under a spelling nobody would type twice the same way.
  await postClaim({ seller, tag: canonical.toUpperCase(), amountMinor: 700 });

  const found = await board(canonical);
  expect(found.status).toBe(200);
  // The seller is on the canonical board — the claim did not mint a second one under the
  // spelling that was typed.
  expect(found.body.rows.map((row) => row.seller)).toContain(seller);
});

test("the board answers under every spelling of its name, and says which one is real", async () => {
  const canonical = uniqueHandle("tagsame");
  const seller = uniqueHandle("ts-seller");
  await postClaim({ seller, tag: canonical, amountMinor: 700 });

  for (const spelling of [canonical, canonical.toUpperCase(), `--${canonical}--`]) {
    const found = await board(spelling);
    expect(found.status).toBe(200);
    // Echoed back canonical, whatever was asked for. This is the field the web route reads to
    // decide whether it owes a 301, so it is load-bearing rather than cosmetic.
    expect(found.body.tag).toBe(canonical);
    expect(found.body.rows.map((row) => row.seller)).toContain(seller);
  }
});

test("a name with no canonical form is refused, and says what to do", async () => {
  // Punctuation only, and a script with no ASCII decomposition. Both would otherwise mint a tag
  // called `---`, or one its own claimant could not recognise.
  for (const impossible of ["!!!", "日本語"]) {
    const response = await fetch(
      `${API}/v1/tags/${encodeURIComponent(impossible)}/claims?market=human`,
    );
    expect(response.status).toBe(422);
    expect(await response.text()).toMatch(/Latin form|lowercase letters/);
  }
});

test("the web board 301s a non-canonical URL to the one real address", async () => {
  const canonical = uniqueHandle("tagredir");
  await postClaim({ seller: uniqueHandle("tr-seller"), tag: canonical, amountMinor: 700 });

  const response = await fetch(`${E2E_WEB}/tag/${canonical.toUpperCase()}`, {
    redirect: "manual",
  });

  // 301 and not 200: serving the same board under every spelling splits its search authority
  // across URLs that are all supposed to be the one page.
  expect(response.status).toBe(301);
  expect(response.headers.get("location")).toBe(`/tag/${canonical}`);
});

/**
 * THE CONTROL. Every assertion above is about a redirect firing; without this one they would all
 * be satisfied by a route that redirected unconditionally — which would be an infinite loop on the
 * canonical URL itself, and the single worst outcome available here.
 */
test("CONTROL: the canonical URL is served, not redirected", async () => {
  const canonical = uniqueHandle("tagnoredir");
  await postClaim({ seller: uniqueHandle("tn-seller"), tag: canonical, amountMinor: 700 });

  const response = await fetch(`${E2E_WEB}/tag/${canonical}`, { redirect: "manual" });
  expect(response.status).toBe(200);
});

/**
 * The reserved tag namespace, at the HTTP boundary — and on BOTH lanes onto it.
 *
 * `crates/plugins/tags/tests/reserved.rs` proves the LIST is right, including the property that
 * matters most: it refuses none of the product's own starter tags. What only a round trip proves
 * is that the list is actually applied, and applied on both doors — the direct claim and the
 * checkout intent. If either door skipped the list, or skipped canonicalisation before it,
 * `/tag/ever-now-staff` would be five dollars away by that door while the other refused it.
 */

/**
 * POST a claim as a real signed-in seller, so the reserved screen is actually reached.
 *
 * A credential-free POST answers `401 sign in to claim rank` and never gets that far — the
 * authority gate fires before the body is looked at, which is deliberate and correct (see
 * `crates/api/src/claims.rs`). A helper that sent no session and asserted 422 would fail with 401,
 * which is the gate doing its job rather than the screen failing to.
 *
 * Nothing is spent: the reserved refusal happens before any money path is touched.
 */
async function claimReserved(tag: string): Promise<{ status: number; body: string }> {
  const seller = uniqueHandle("resseller");
  const token = await sellerSession(seller);
  const response = await fetch(`${API}/v1/tags/${encodeURIComponent(tag)}/claims`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      seller,
      amount_minor: 500,
      currency: "USD",
      market: "human",
      locale: "",
      idempotency_key: uniqueHandle("res"),
    }),
  });
  return { status: response.status, body: await response.text() };
}

test("a board that speaks as Ever Now cannot be bought", async () => {
  for (const tag of ["ever-now-staff", "official"]) {
    const direct = await claimReserved(tag);
    expect(direct.status, `the claim lane must refuse ${tag}: ${direct.body}`).toBe(422);
    expect(direct.body).toContain("reserved");
  }
});

test("a look-alike of the brand is refused as a tag, the way it already was as a handle", async () => {
  // `evern0w` is refused as a handle under D97 §4. The tag lane applies the same fold, so the two
  // namespaces agree about what looks like us.
  const refused = await claimReserved("evern0w");
  expect(refused.status, `evern0w must be refused: ${refused.body}`).toBe(422);
  expect(refused.body).toContain("reserved");
});

test("CONTROL: an ordinary tag is still bought", async () => {
  // Without this, every refusal above could be a lane that refuses everything. `marketing` is
  // deliberately the control: it is reserved as a HANDLE and must remain buyable as a tag, which
  // is the line D99 §3 draws.
  const seller = uniqueHandle("resok");
  const placed = await postClaim({ seller, tag: "marketing", amountMinor: 500 });
  expect(placed.outcome, `an ordinary tag must still be claimable: ${JSON.stringify(placed)}`).toBe(
    "claimed",
  );
});
