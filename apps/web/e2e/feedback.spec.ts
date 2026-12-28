// SPDX-License-Identifier: Apache-2.0
/**
 * Two-sided post-slot feedback, end to end (D5, D50).
 *
 * # What this holds shut that the Rust tests cannot
 *
 * `crates/plugins/feedback/tests/double_blind.rs` proves the reveal rule against Postgres, and
 * `crates/api/src/feedback.rs` proves who may write. Neither can answer the question this file
 * exists for: **can a person actually leave a review.** The route landed before any page posted to
 * it, and a route nothing posts to is not a feature — backend-exists is not user-can-do-it. So the
 * assertions below drive the real dashboard with a real session against a real API.
 *
 * # Why the slot is back-dated in SQL
 *
 * The window opens when the block ENDS, and a slot bought now is scheduled for later — the lead
 * offset guarantees it. Waiting is not an option and shortening the window in the product to suit
 * a test would be the test rewriting the rule it is checking. Back-dating the row moves the CLOCK,
 * which is the one input the rule is about, and leaves the rule itself untouched.
 *
 * The un-backdated state is asserted FIRST, deliberately: it is the control that proves the form
 * appears because the block ended, and not because it was always there.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import {
  API,
  apiSession,
  gotoDashboard,
  putListing,
  sellerSession,
  sessionBid,
  sql,
  uniqueHandle,
} from "./helpers";

test("a buyer can review the block they bought, and is told the review is blind", async ({
  page,
  context,
}) => {
  const email = `${uniqueHandle("fb-buy")}@example.test`;
  const token = await apiSession(email);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  const seller = uniqueHandle("fb-sell");
  await putListing(seller, { floorMinor: 6_000 }, await sellerSession(seller));
  // As the buying ACCOUNT, not a guest: the dashboard's purchases key on the account id, and a
  // guest purchase could not be reviewed at all — nothing later can prove an anonymous bidder is
  // the person now typing.
  const won = await sessionBid(token, seller, {
    amountMinor: 6_000,
    idempotencyKey: uniqueHandle("fb-key"),
  });
  expect(won.outcome).toBe("won");
  // `slot_id`, not `slot` — `slot` is the commitment WINDOW object (start and end), and reading
  // the wrong one here would produce a locator that matches nothing and a failure that looks like
  // a missing feature rather than a missing field.
  const slotId = String(won.slot_id ?? "");
  expect(slotId, "the win names its slot").not.toBe("");

  // ── Before the block ends: the row SAYS so, and offers no form ────────────────────────────────
  //
  // Rendering nothing here would be the defect this row exists to avoid: a seller reads about
  // two-sided feedback, finds no trace of it on their own dashboard, and concludes it does not
  // exist.
  await gotoDashboard(page, "purchases");
  const row = page.locator(`[data-purchase="${slotId}"]`);
  await expect(row).toBeVisible();
  await expect(row.locator("[data-feedback-early]")).toBeVisible();
  await expect(row.getByRole("button", { name: "Leave review" })).toHaveCount(0);

  // ── Move the clock, not the rule ─────────────────────────────────────────────────────────────
  await sql(
    `UPDATE p_auction.slot
        SET start_at = now() - interval '3 hours', end_at = now() - interval '2 hours'
      WHERE id = $1`,
    [slotId],
  );

  await gotoDashboard(page, "purchases");
  const open = page.locator(`[data-purchase="${slotId}"]`);
  // The control for the assertions above: the SAME row, the SAME page, one column different.
  await expect(open.locator("[data-feedback-early]")).toHaveCount(0);

  // The blind is stated on the form. A reviewer who does not know the other side cannot read this
  // yet writes a different review, which is the entire reason D5 chose this model.
  await expect(open.locator("[data-feedback-blind]")).toContainText(
    "Neither of you sees the other's review until you have both written one",
  );
  await expect(open.locator("[data-feedback-closes]")).toBeVisible();

  // The click starts a server function, and everything after it has to WAIT for that round trip.
  //
  // This is where the test could race, and it is worth spelling out because the shape recurs:
  // `toHaveCount(0)` on the error element does not wait for anything. An absence assertion is
  // satisfied the instant it is evaluated, and the error element is absent before the submission
  // starts as surely as it is after one that succeeded — so the database read below ran while the
  // write was still in flight. On a fast machine it won that race every time; on a loaded CI
  // runner it lost, and reported `Received array: []` — "nobody reviewed" — for a product that
  // was working correctly. A red that names the wrong thing is worse than no test.
  //
  // Waiting on the response is the positive signal the page cannot give: the form deliberately
  // stays on screen after a successful review (the dashboard's single-request overview does not
  // carry whether this side has already reviewed — see `FeedbackBlock`), so there is no rendered
  // "done" state to wait for. The round trip is the fact.
  const submitted = page.waitForResponse(
    // SolidStart posts a server function to `_server`, not to the page it was called from —
    // matching on "/dashboard" would wait thirty seconds for a request that is never made.
    (response) => response.request().method() === "POST" && response.url().includes("_server"),
  );
  await open.getByRole("button", { name: "Leave review" }).click();
  const response = await submitted;
  expect(response.status(), "the review submission was refused").toBeLessThan(400);

  // It was accepted: the row carries no action error. Asserted against the element every other
  // dashboard action reports through (`ActionError` renders `p.dash-error[role=alert]`), so a
  // failure here surfaces as the message the API actually sent rather than as a timeout. Now that
  // the round trip is done, this absence means something.
  await expect(open.locator("p.dash-error")).toHaveCount(0);

  // …and the database says so, which is the assertion that cannot be satisfied by a page that
  // merely stopped complaining. Polled rather than read once: the response above proves the action
  // returned, and the commit it made is visible to this connection a moment later. A single read
  // would be asserting on the scheduler.
  await expect
    .poll(
      async () =>
        (
          await sql<{ role: string; rating: number }>(
            "SELECT role, rating FROM p_feedback.review WHERE block_id = $1",
            [slotId],
          )
        ).length,
      { message: "exactly one side has reviewed" },
    )
    .toBe(1);
  const stored = await sql<{ role: string; rating: number }>(
    "SELECT role, rating FROM p_feedback.review WHERE block_id = $1",
    [slotId],
  );
  expect(stored[0]?.role).toBe("buyer");
});

test("the feedback route refuses a caller with no session, and takes no author from the body", async ({
  request,
}) => {
  // A body-supplied reviewer would let anyone who can read a slot review as its buyer:
  // `GET /v1/slots/{id}` names both parties without a credential. This lane therefore requires a
  // session ALWAYS, whatever EVER_NOW_REQUIRE_AUTH is set to.
  //
  // A WELL-FORMED body, deliberately. A body the API would reject on its shape could produce the
  // same refusal for the wrong reason, and this assertion is about the credential.
  const refused = await request.post(`${API}/v1/slots/01ANYTHING/feedback`, {
    data: { rating: 5, comment: "" },
    headers: { "content-type": "application/json" },
  });
  expect(refused.status(), "an unauthenticated review must be refused").toBe(401);

  // The control: the route EXISTS. Without it a 404 from a mis-typed path would satisfy the
  // refusal above and this test would be asserting that nothing is closed.
  expect(refused.status(), "the route must exist to be refused").not.toBe(404);

  // And there is no author field to supply in the first place — `ReviewBody` denies unknown
  // fields, so an attempt to name a reviewer is a 4xx that says which field, not a silently
  // ignored key answered 200. That difference is the whole of D58's argument applied here: a
  // refusal that looks like a success is the worst possible answer.
  const named = await request.post(`${API}/v1/slots/01ANYTHING/feedback`, {
    data: { rating: 5, comment: "", author: "someone-else" },
    headers: { "content-type": "application/json" },
  });
  expect(named.ok(), "naming an author must never be accepted").toBe(false);
});
