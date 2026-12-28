// SPDX-License-Identifier: Apache-2.0
/**
 * Matrix row 18 — claiming a name: what a seller gets, and the two walls in front of the names
 * they may not have.
 *
 * # Why the walls are the part worth a browser
 *
 * A handle is the identity an entire account trades under, it lives at the root of the site, and
 * it is claimed **once, for ever**. Two rules protect that namespace, and both of them are
 * anti-impersonation rules rather than tidiness:
 *
 *  - **D84** — reserved names are pages, never sellers. Every static route is reserved before it
 *    ships, which is the whole reason handles can live at the root at all.
 *  - **D97 §4** — a name that FOLDS to an existing one is refused: `0`/`o`, `1`/`l`/`i`, `5`/`s`,
 *    `3`/`e` and hyphens are collapsed before comparison, against the reserved list and against
 *    every handle already held. Without it, `n0ra-hale` sits one character away from a seller's
 *    real page and takes their buyers.
 *
 * The Rust side proves the fold (`core/src/handle.rs`, `auth/tests/identity.rs`). What has never
 * been proved anywhere is that the wall stands at the door a person actually walks through, and
 * that the refusal is one they can act on rather than a bare 422.
 *
 * # Every refusal here carries its own control
 *
 * Each test makes the refused claim and then a claim that differs ONLY in the name — same account,
 * same session, same request shape — and requires that one to succeed. That is what separates "the
 * namespace refused this name" from "claiming is broken today", and it is the difference between a
 * wall and a suite that would pass if the door were nailed shut.
 *
 * # What this posture cannot reach
 *
 * The account-less journey — no account, pay with a card, and the payment mints the account — lives
 * at `/claim` behind a real checkout rail, and `e2e/checkout/claim-and-activation.spec.ts` owns it.
 * This stack runs the in-memory rail with the direct money lanes open, so `/claim` renders its
 * no-checkout door here and there is no card to type into. The 15-minute handle hold named by the
 * row belongs to that same lane and is likewise not reachable from this posture.
 */

import { expect, test } from "@playwright/test";
import { API, apiSession, uniqueHandle } from "./helpers";

/** Claim a name, keeping the status and the server's own words. Never throws on a refusal. */
async function claim(token: string, handle: string): Promise<{ status: number; body: string }> {
  const response = await fetch(`${API}/v1/handles/claim`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ handle }),
  });
  return { status: response.status, body: await response.text() };
}

/** A short unique tail, so two runs of this file never fight over one name. */
function tail(): string {
  return `${Date.now().toString(36).slice(-5)}${Math.random().toString(36).slice(2, 5)}`;
}

test("a name that answers 'available' becomes a seller's own page the moment it is claimed", async ({
  page,
}) => {
  const handle = uniqueHandle("mint");

  // ── Before ────────────────────────────────────────────────────────────────
  //
  // A free name is a SALES surface rather than an error, and still a true 404 — a 200 here would
  // index every probed name. This is also the control for everything after it: the URL resolves,
  // the route runs, and the page is the one the product means to serve.
  const before = await page.goto(`/@${handle}`);
  expect(before?.status()).toBe(404);
  await expect(page.locator("h1")).toHaveText(`@${handle} is available`);

  // ── The claim ─────────────────────────────────────────────────────────────
  const token = await apiSession(`${handle}@example.test`);
  const claimed = await claim(token, handle);
  expect(claimed.status).toBe(200);
  expect(JSON.parse(claimed.body)).toMatchObject({ ok: true, handle });

  // ── After ─────────────────────────────────────────────────────────────────
  //
  // The same URL, no longer for sale. A seller who holds a name and has listed nothing is a real
  // person who is not selling — never inventory — so the page must stop offering the name without
  // pretending there is a market on it.
  const after = await page.goto(`/@${handle}`);
  expect(after?.status()).toBe(200);
  await expect(page.locator("h1")).not.toHaveText(`@${handle} is available`);
  const text = (await page.locator("body").textContent()) ?? "";
  expect(text).toContain(handle);
  expect(text).not.toContain("is available");

  // And the name is spent: the same account cannot claim a second one, and nobody else can have
  // this one. Both halves matter — a namespace that let a seller re-mint would let them abandon a
  // page buyers had already linked to.
  const second = await claim(token, uniqueHandle("mint2"));
  expect(second.status).toBe(422);
  const stranger = await apiSession(`stranger-${handle}@example.test`);
  const taken = await claim(stranger, handle);
  expect(taken.status).toBe(422);
  expect(taken.body).toMatch(/taken/i);
});

test("reserved names are pages, never sellers — and nor are their look-alikes", async () => {
  // ONE account for the whole test. Every refusal below leaves it without a handle, so the control
  // at the end is the identical request with a different name — which is what makes each 422 a
  // statement about the NAME rather than about the account, the session or the route.
  const token = await apiSession(`reserved-${tail()}@example.test`);

  // D84: a static route, reserved before it shipped.
  const reserved = await claim(token, "dashboard");
  expect(reserved.status).toBe(422);
  // The refusal states the rule a person can act on — the shape AND that reserved names are pages.
  // A bare "invalid handle" would leave a seller retyping the same name.
  expect(reserved.body).toContain("reserved names are pages, never sellers");

  // D97 §4: `5` folds to `s`, so this is `dashboard` wearing a hat.
  const lookalike = await claim(token, "da5hboard");
  expect(lookalike.status).toBe(422);
  expect(lookalike.body).toContain("too close to a reserved name");

  // Ruling C2: one- and two-character names are held back, so the shape rule refuses them twice
  // over. Asserted because it is the case a "just check the reserved list" implementation misses.
  const tiny = await claim(token, "ab");
  expect(tiny.status).toBe(422);

  // ── The control ───────────────────────────────────────────────────────────
  //
  // Same account, same session, same shape of request. If this failed too, every assertion above
  // would be describing a broken claim route rather than a namespace.
  const mine = `dashboarder-${tail()}`.slice(0, 30);
  const ok = await claim(token, mine);
  expect(ok.status).toBe(200);
  expect(JSON.parse(ok.body).handle).toBe(mine);
});

test("a look-alike of a seller who already exists is refused, and it names the seller it collides with", async () => {
  // The impersonation case the fold exists for: not a reserved word, but somebody's real page.
  const suffix = tail();
  const real = `nora-hale-${suffix}`.slice(0, 30);
  const owner = await apiSession(`owner-${suffix}@example.test`);
  expect((await claim(owner, real)).status).toBe(200);

  // `0` folds to `o` and `1` folds to `l`, so this is the same skeleton as the handle above — one
  // glance apart from a seller's page, and pointed at their buyers.
  const impostor = await apiSession(`impostor-${suffix}@example.test`);
  const lookalike = await claim(impostor, real.replace("nora", "n0ra").replace("hale", "ha1e"));
  expect(lookalike.status).toBe(422);
  // It names the handle it collided with, because a refusal a claimant cannot understand is one
  // they will read as a bug and retry.
  expect(lookalike.body).toContain(real);

  // ── The control ───────────────────────────────────────────────────────────
  //
  // A name in the SAME shape, one letter different, that folds to something else. The impostor's
  // account is still handle-less and its session is still good, so a 200 here proves the refusal
  // above was about the fold and nothing else.
  const distinct = `zora-hale-${suffix}`.slice(0, 30);
  const ok = await claim(impostor, distinct);
  expect(ok.status).toBe(200);
  expect(JSON.parse(ok.body).handle).toBe(distinct);
});
