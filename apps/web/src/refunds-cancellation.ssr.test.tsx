// SPDX-License-Identifier: Apache-2.0
/**
 * **`/refunds` carries the refund a buyer gets for calling a booking off before it starts.**
 *
 * A buyer on the paid-after-work lane can cancel a purchase before its block
 * starts, and the whole charge, the buyer fee included, is refunded without anybody approving it
 * (`cancel_before_start` → `decide_buyer_cancellation`, D74 §2.10). The refund policy went on
 * saying it listed "every way money comes back" without that one, and its "not refunded" section
 * said time you bought and did not use is not refunded, with no limit, which denies the refund the
 * dashboard offers beside the button. The Refund draft (v0.3 §5) states the same pre-start refund,
 * so the page contradicted both the product and the draft on one point (D112 binding constraint 4).
 *
 * What is held here, and why each is read from the code rather than typed:
 *
 *  - The promise is the dashboard's own sentence, `CANCEL_NOTE`, imported, so the page cannot
 *    promise more (or less) than the note beside the control says.
 *  - The control is named by `CANCEL_LABEL`, so a buyer reading the policy can find it.
 *  - The lane limit is stated, because `cancelState` refuses to offer the control on a sale that
 *    paid the seller at the moment of sale, and a policy saying "any booking" would be a promise the
 *    product refuses (D112 binding constraint 5). The limit's existence is asserted from
 *    `cancelState` itself, so the day it lifts, this goes red and the page follows the code.
 *  - "Not refunded" is limited to a block that has started, which is where the draft and the API
 *    both put the line.
 *
 * SSR project, because the question is what is in the bytes of the page.
 */

import { readFileSync } from "node:fs";
import path from "node:path";
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it } from "vitest";

import { CANCEL_LABEL, CANCEL_NOTE, cancelState } from "./dashboard/cancellation";
import RefundsPage from "./routes/refunds";
import type { SlotSummary } from "./server/my";

/** `/refunds` as the server sends it, inside the providers its `Title` and `Meta` read. */
function renderRefunds(): string {
  const event = {
    request: new Request("http://ever.test/refunds"),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url="/refunds">
          <Route path="/refunds" component={RefundsPage} />
        </Router>
      </MetaProvider>
    )),
  );
}

/**
 * What a reader gets: markup and hydration markers removed, entities decoded, whitespace folded.
 * Tags go to nothing, so an inline `<strong>` or `<em>` leaves its sentence whole.
 */
function prose(markup: string): string {
  return markup
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<(script|style)\b[\s\S]*?<\/\1>/gi, "")
    .replace(/<[^>]+>/g, "")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}

/** The prose of one section: from the heading with this id up to the next `<h2`. */
function section(markup: string, id: string): string {
  return prose(new RegExp(`id="${id}"[\\s\\S]*?(?=<h2\\b|</main>)`).exec(markup)?.[0] ?? "");
}

/** A purchase not yet started with its gate open — the dashboard's own offer condition. */
function purchase(extra: Partial<SlotSummary>): SlotSummary {
  return {
    id: "01M2H4TQ9PHPPRYJ0KNNBKJDB6",
    seller: "ada",
    amount_minor: 6_000,
    charged_minor: 6_300,
    currency: "USD",
    start_at: "2026-09-20T12:00:00Z",
    end_at: "2026-09-20T13:00:00Z",
    status: "scheduled",
    release_state: "pending",
    release_at: "2026-09-20T15:00:00Z",
    ...(extra as Record<string, unknown>),
  } as SlotSummary;
}

describe("/refunds and the cancellation before a block starts", () => {
  const markup = renderRefunds();
  const page = prose(markup);

  it("renders the policy it is checked against", () => {
    // The control: the page rendered, and it still carries the checkout's refusal sentence that
    // `e2e/legal.spec.ts` pins, so an absence below is about the text and not an empty render.
    expect(markup).toMatch(/<h1[^>]*>Refund Policy<\/h1>/);
    expect(page).toContain("is owed back to you and returned when the refusal is settled");
  });

  it("states the pre-start refund in the dashboard's own sentence and names its control", () => {
    expect(page, "/refunds does not carry the note beside the cancel control").toContain(
      prose(CANCEL_NOTE),
    );
    expect(page, "/refunds does not name the control a buyer uses").toContain(CANCEL_LABEL);
  });

  it("says where the control is offered today, because the dashboard withholds it elsewhere", () => {
    const now = new Date("2026-09-19T12:00:00Z");
    // The limit exists in the code: offered on the paid-after-work lane, withheld where the sale
    // paid the seller when it was made (no `release_at`). If this ever flips, the sentence below
    // is out of date and this test says so first.
    expect(cancelState(purchase({}), now)).toBe("open");
    expect(cancelState(purchase({ release_at: null }), now)).toBe("closed");

    const cancel = section(markup, "cancel-before-start");
    expect(cancel, "/refunds has no section on calling a booking off").not.toBe("");
    expect(cancel, "/refunds offers the cancellation on every booking").toContain(
      "paid-after-work",
    );
  });

  it("gives unused hours back for as many days as the API does", () => {
    const rule = readFileSync(
      path.resolve(__dirname, "../../../crates/plugins/auction/src/pool/refund.rs"),
      "utf8",
    );
    const days = /MONEY_BACK_DAYS: i64 = (\d+);/.exec(rule)?.[1];
    const notRefunded = section(markup, "not-refundable");
    expect(notRefunded).toContain(`Within ${days} days of buying them`);
    expect(notRefunded).toContain("on a later purchase from the same seller");
  });

  it("says a trial's fee stays paid, with the one exception the checkout states", () => {
    const checkout = readFileSync(
      path.resolve(__dirname, "../../../crates/checkout/src/disclosures.rs"),
      "utf8",
    ).replace(/\\\s+/g, "");
    expect(checkout).toContain(
      "non-refundable. If the seller cancels the trial before it starts, you get all of it back.",
    );
    const notRefunded = section(markup, "not-refundable");
    expect(notRefunded).toContain("The fee of a trial.");
    expect(notRefunded).toContain(
      "if the seller cancels before the trial starts, you get all of it back",
    );
  });

  it("no longer denies that refund anywhere on the page", () => {
    // It said it listed "every" way money comes back while leaving this one out.
    expect(page).not.toContain("Every way money comes back");
    // "Not refunded" holds once the block has started, and not before (draft §5; the API).
    const notRefunded = section(markup, "not-refundable");
    expect(notRefunded, "/refunds has no not-refunded section").toContain("did not use");
    expect(notRefunded, "unused time is denied a refund with no start limit").toContain(
      "once the block has started",
    );
  });
});
