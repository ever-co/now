// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  createAsync,
  query,
  type RouteDefinition,
  useParams,
  useSearchParams,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Show } from "solid-js";

import { boughtWhat, isTestMode, paidOn, purchaseLines } from "~/checkout/receipt";
import { moneyMinor } from "~/market/view";
import "./receipt.css";

/**
 * `/receipts/{id}?token=` — the record a buyer keeps.
 *
 * # Two live surfaces promise this
 *
 * The checkout sheet tells the buyer, on the page where they type their address, *"Your receipt
 * and your sign-in link go here"* (`~/checkout/view.ts`). The published terms say *"Receipts and
 * invoices name the entity in force at the time of the transaction"* (ToS §7). And `receipts` is
 * reserved in `~/reserved.ts` so no seller can take the handle.
 *
 * Without this route, money would leave a buyer's card and the product would hand back nothing
 * they could file, forward to accounts payable, or quote in a dispute.
 *
 * # Server-rendered, unlike `/pay/return`
 *
 * That page is deliberately runtime-free and refuses to render anything from its query string,
 * because Stripe appends `redirect_status` to it and *the browser's return is not authority*
 * (D83 §3) — a page that believed it could be made to say "Bid placed" by typing a URL.
 *
 * This page has the opposite requirement and no such hazard. Nothing here is read from the query
 * string except the capability itself, which is handed to the API and either matches a row or does
 * not. And a receipt has to work as a DOCUMENT: printable, readable with scripting off, and
 * complete in the HTML rather than assembled afterwards.
 *
 * # It is a receipt and not an invoice
 *
 * No tax line, no VAT number, no invoice number, and the word "invoice" appears nowhere. D66
 * scopes VAT and OSS out as an open item for counsel; a document that looks like a tax invoice
 * will be used as one. See `~/checkout/receipt.ts`.
 */

const loadReceipt = query(async (id: string, token: string) => {
  "use server";
  const { receipt } = await import("~/server/receipt");
  return receipt(id, token);
}, "checkout-receipt");

export const route = {
  preload: () => {
    // Nothing to preload without the capability, and the capability lives in the query string,
    // which `preload` does not get. The component's own `createAsync` does the read.
  },
} satisfies RouteDefinition;

export default function ReceiptPage() {
  const params = useParams();
  const [search] = useSearchParams();
  const token = () => (typeof search.token === "string" ? search.token : "");
  const receipt = createAsync(() => loadReceipt(params.id ?? "", token()), {
    deferStream: true,
  });

  return (
    <main class="receipt-page" id="main">
      <Title>Receipt · Ever Now</Title>
      {/*
        Never indexed, and this matters more than the usual noindex: the URL carries a checkout id
        and its read token. A crawler that indexed it would publish a link that reads somebody
        else's purchase. Same reasoning as `/pay/return`.
      */}
      <Meta name="robots" content="noindex, nofollow" />

      <Show
        when={receipt()}
        fallback={
          <>
            {/*
              One answer for every way this can fail to be your receipt — unknown id, wrong token,
              a purchase that never completed. The API refuses all three alike so its id space
              cannot be probed, and saying more here would hand back the difference it withholds.
            */}
            <HttpStatusCode code={404} />
            <h1>No receipt here</h1>
            <p>
              This link does not open a receipt. Receipt links are long and easy to break in half in
              a chat or an email client, so check you have the whole one.
            </p>
            <p>
              If you are signed in, your purchases are listed on{" "}
              <a href="/dashboard?view=purchases">your dashboard</a>.
            </p>
          </>
        }
      >
        {(record) => (
          <>
            <h1>Receipt</h1>

            {/*
              Said first and said plainly when true. A test-mode receipt that looked like a real
              one is a document somebody could file, forward to their accounts department, or show
              us — for money that never moved.
            */}
            <Show when={isTestMode(record())}>
              <p class="receipt-test" role="note" data-receipt-test>
                This is a <strong>test payment</strong>. No real money moved.
              </p>
            </Show>

            <dl class="receipt-facts">
              <dt>What you bought</dt>
              <dd data-receipt-bought>{boughtWhat(record())}</dd>

              {/* A purchase's itemised quote (spec 037 A9): list price, time, discount, start. */}
              <For each={purchaseLines(record(), moneyMinor)}>
                {([term, value]) => (
                  <>
                    <dt>{term}</dt>
                    <dd data-receipt-item>{value}</dd>
                  </>
                )}
              </For>

              <Show when={paidOn(record())}>
                {(on) => (
                  <>
                    <dt>Paid</dt>
                    <dd data-receipt-paid>{on()}</dd>
                  </>
                )}
              </Show>

              <dt>Price</dt>
              <dd>{moneyMinor(record().amount_minor, record().currency)}</dd>

              {/*
                D32 §3 — the fee is shown as its own line and the total is the figure the buyer
                agreed to. This is where the fee is disclosed AFTER the charge: the dashboard's
                purchase rows render only `charged`.
              */}
              {/* A rank claim carries no fee (D115): its receipt shows the amount alone. */}
              <Show when={record().fee_minor > 0}>
                <dt>Buyer fee</dt>
                <dd>{moneyMinor(record().fee_minor, record().currency)}</dd>
              </Show>

              <dt>Total charged</dt>
              <dd data-receipt-total>
                <strong>{moneyMinor(record().charged_minor, record().currency)}</strong>
              </dd>

              <dt>Billed to</dt>
              <dd>{record().buyer_email}</dd>

              {/*
                🔑 D66 §3: the entity that was merchant of record WHEN THE CHARGE HAPPENED, read
                off the purchase and not from today's configuration. ToS §7 promises exactly this.
              */}
              <dt>Sold by</dt>
              <dd data-receipt-entity>{record().platform_entity}</dd>

              <Show when={record().payment_reference}>
                {(reference) => (
                  <>
                    <dt>Payment reference</dt>
                    <dd data-receipt-reference>
                      <code>{reference()}</code>
                    </dd>
                  </>
                )}
              </Show>

              <dt>Receipt number</dt>
              <dd>
                <code>{record().receipt_id}</code>
              </dd>
            </dl>

            <p class="receipt-terms fineprint">
              Bought under our <a href="/tos">terms</a> version {record().tos_version} and{" "}
              <a href="/privacy">privacy notice</a> version {record().privacy_version}, the versions
              in force when you paid.
            </p>

            <p class="receipt-links">
              <a href="/dashboard?view=purchases">Your purchases</a> ·{" "}
              <a href="/refunds">Refunds and cancellations</a>
            </p>
          </>
        )}
      </Show>
    </main>
  );
}
