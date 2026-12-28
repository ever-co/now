// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";

import "~/checkout/checkout.css";
import { renderReturn } from "~/checkout/view";

/**
 * `/pay/return` — where a payment comes back to, and the one page on the site that is careful to
 * know nothing.
 *
 * ## Why it exists even though the Payment Element is in-page
 *
 * Because `allow_redirects` is on: several methods the Element can present take the buyer to
 * their bank and back, and Stripe requires a return URL for those regardless of integration
 * (D83 §4). The hosted-checkout fallback lands here too, with `?cancelled=1` when the buyer walks
 * away from Stripe's page. So this route is reached three ways and must be honest under all of
 * them.
 *
 * ## The browser's return is NOT authority (D83 §3)
 *
 * Stripe appends `payment_intent`, `payment_intent_client_secret`, `redirect_status` and
 * `session_id` to this URL. Those are read for exactly one purpose — choosing which sentence to
 * show first — and are never treated as a fact about money. The account is minted and the
 * purchase booked by a **verified webhook**; this page learns the outcome by polling
 * `GET /v1/checkout/intents/{id}?token=`, which reads what that webhook wrote. A page that
 * believed `redirect_status=succeeded` would be a page anybody could make say "Bid placed" by
 * typing a URL.
 *
 * Which is also why nothing here is server-rendered from the query string: this route touches no
 * data loader, makes no upstream call, and ships a shell plus `/checkout.js`. Server-rendering a
 * message from `?redirect_status=` would put a stranger's claim about a payment into our HTML.
 *
 * The route is runtime-free (`routes-runtime.ts`), which is what lets its Content-Security-Policy
 * be written without `'unsafe-inline'`.
 */

export default function PayReturnPage() {
  return (
    <main class="checkout-page checkout-return-page">
      <Title>Your payment · Ever Now</Title>
      {/*
        Never indexed, and this one matters more than the usual noindex: the URL carries a
        checkout id and its read token. A crawler that indexed it would publish a link that reads
        somebody else's purchase.
      */}
      <Meta name="robots" content="noindex, nofollow" />
      <Meta
        name="description"
        content="Where an Ever Now payment comes back to. The outcome is read from our own record of what the payment provider confirmed, never from what the browser was sent back with."
      />

      <h1>Your payment</h1>
      <div innerHTML={renderReturn()} />
      <p class="checkout-return-links">
        <a href="/dashboard">Go to your dashboard</a> · <a href="/today">Back to the board</a>
      </p>
      <script src="/checkout.js" defer />
    </main>
  );
}
