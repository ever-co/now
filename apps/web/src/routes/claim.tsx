// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { Show } from "solid-js";

import "~/checkout/checkout.css";
import { claimDoneUrl, claimPrefill, renderClaimCheckout, renderNoCheckout } from "~/checkout/view";

/**
 * `/claim` — buying a day's rank on a board, paid for with a card.
 *
 * ## Why rank has its own page rather than a form on the dashboard
 *
 * Two reasons, and the second is the one that decided it. The first is the ordinary one: the home
 * board's claim widget and `/tags` both hand a visitor here mid-intent, and a signed-out visitor
 * would otherwise meet a sign-in door before being allowed to spend money — which is backwards
 * now that **payment creates the account**. The second is that card entry may
 * not live on a hydrating page: the payment pages' Content-Security-Policy is written without
 * `'unsafe-inline'` and without a nonce, and that is only possible because they ship no framework
 * bootstrap script (design §10.4). The dashboard hydrates, so the dashboard cannot host a card.
 *
 * The dashboard's own claim form stays exactly as it is and keeps working on deployments that
 * take payment the direct way; on one that takes payment at a checkout it links here instead.
 *
 * ## What is server-rendered and what is not
 *
 * All of it, except the figures and the disclosures — those arrive with the prepared payment and
 * are authored by the API (D79/D86/D89 copy lives in `crates/checkout/src/disclosures.rs`, and a
 * second copy on this page would be a second thing to drift). The route is runtime-free: the form
 * and the payment sheet are driven by `/checkout.js`, which has its own byte budget.
 */

/**
 * The posture and the session, resolved together on the server.
 *
 * Only booleans and the legal versions cross the wire. The account's id, address and handle stay
 * here: this page renders a card form, and a card form has no business shipping identity fields
 * it does not display. `hasHandle` is the one detail that changes what is rendered — an account
 * with no handle yet must be asked for one, because rank belongs to a seller and a claim that
 * cannot name one is refused at the quote (`claim_handle`, crates/checkout/src/prepare.rs).
 */
const loadCheckout = query(async () => {
  "use server";
  const { checkoutPosture } = await import("~/server/checkout");
  const { currentAccount } = await import("~/server/session");
  const [posture, account] = await Promise.all([checkoutPosture(), currentAccount()]);
  return {
    element: posture.element,
    tos: posture.tos,
    privacy: posture.privacy,
    signedIn: account !== null,
    hasHandle: account?.handle != null,
  };
}, "checkout-claim");

export const route = {
  preload: () => void loadCheckout(),
} satisfies RouteDefinition;

export default function ClaimPage() {
  const location = useLocation();
  const posture = createAsync(() => loadCheckout(), { deferStream: true });
  const prefill = () => claimPrefill(location.query);

  /**
   * The dashboard link a direct-mode deployment falls back to, carrying the prefill so nothing
   * is retyped. The parameter names are the dashboard's (`claim_tag` and friends), not this
   * page's — a hand-off that arrives under the wrong names is a hand-off that silently drops.
   */
  const dashboardHref = () => {
    const params = new URLSearchParams();
    if (prefill().tag) params.set("claim_tag", prefill().tag);
    if (prefill().amount) params.set("claim_amount", prefill().amount);
    params.set("claim_market", prefill().market);
    return `/dashboard?${params.toString()}`;
  };

  return (
    <main class="checkout-page">
      <Title>Claim rank · Ever Now</Title>
      {/*
        Never indexed. This is a transactional page whose whole content is a form and a card box;
        a search result pointing at it would be a search result pointing at somebody else's
        half-finished purchase intent, and the query string it is usually reached with is a
        prefill rather than a document.
      */}
      <Meta name="robots" content="noindex" />
      {/* noindex governs the INDEX, not the card a chat client builds from a pasted link — and
          `/claim?tag=…` is pasted, because every tag board links to it. */}
      {/*
        🛑 The same false sentence the dashboard's claim form carried, on the second surface that
        carries it. Both read "You pay the full amount you enter, now" — and entering 8.00 charges
        8.40. The pay step below is correct and always was ("Your card is charged $8.40 now for
        today's position on …", `crates/checkout/src/disclosures.rs::for_claim`), but a buyer reads
        this lede FIRST and decides the number here.

        The amount entered IS the rank — that half is true and is the rule the board is sorted by.
        What was missing is that the fee rides on top of it, and that the exact figure is one
        screen away rather than a surprise on the receipt.
      */}
      <Meta
        name="description"
        content="Buy today's position on an Ever Now board. The amount you enter is your rank; it adds to what you have already paid onto that board today. Rank carries no fee: a $5 rank costs $5."
      />

      <h1>Claim your rank</h1>
      <p class="checkout-lede">
        The amount you enter is your rank: it adds to what you have already paid onto that board
        today, and today's total is where you stand. Rank carries no fee: what you enter is what
        your card is charged, and the next step shows it before you pay.
      </p>
      {/* Fine print: the paid-rank fact the boards also state, said once and
          quietly rather than as the lede. */}
      <p class="fineprint">
        Rank on Ever Now is earned or bought, one UTC day at a time, and every board says which.
      </p>

      <Show when={posture()}>
        {(state) => (
          <Show
            when={state().element}
            fallback={
              <div
                innerHTML={renderNoCheckout({
                  href: dashboardHref(),
                  label: "Claim rank from your dashboard",
                })}
              />
            }
          >
            <div
              innerHTML={renderClaimCheckout(
                prefill(),
                {
                  kind: "claim",
                  tos: state().tos,
                  privacy: state().privacy,
                  signedIn: state().signedIn,
                  hidden: false,
                  // Land the buyer on the board they just bought a rank on, rather than leaving
                  // them on "Rank claimed." with no way to see it. Only when a tag is actually
                  // known — a claim reached without one has nowhere specific to go. The BOARD
                  // too: the bare tag URL is the Humans board, so a team that paid for the Teams
                  // board of rust landed on the one board of rust it is not on (spec 032).
                  //
                  // Spread rather than `doneUrl: … : undefined`, because `exactOptionalPropertyTypes`
                  // distinguishes an ABSENT property from one explicitly set to `undefined`, and
                  // the field is declared `doneUrl?: string`. Omitting the key keeps that
                  // distinction honest instead of widening the type to `string | undefined`.
                  ...(prefill().tag ? { doneUrl: claimDoneUrl(prefill()) } : {}),
                },
                !state().hasHandle,
              )}
            />
            <script src="/checkout.js" defer />
          </Show>
        )}
      </Show>
    </main>
  );
}
