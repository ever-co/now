// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { Show } from "solid-js";

import "~/checkout/checkout.css";
import { renderActivationCheckout, renderNoCheckout } from "~/checkout/view";

/**
 * `/activate` — the Account Activation SKU (D93).
 *
 * Its own URL, deliberately, and **never a board listing**: activation is Ever Now's own charge, not
 * a brokered sale, so it carries no seller, no marketplace fee and no rank. Putting it on a board
 * would put a platform charge in a place where every other row is somebody's time for sale.
 *
 * What the charge buys is stated plainly below, because two of the three things it does are
 * invisible: it creates the account, it saves the card, and it captures the off-session mandate
 * that later purchases run against. A one-off charge whose purpose is not stated reads as a fee
 * for nothing.
 *
 * ## The price is not written on this page
 *
 * On purpose. The amount is configuration on the API (D93 keeps it a separate field from the rank
 * entry price and the top-up minimum, even where the three are the same number today), and a
 * figure typed into this file would be a second source of truth for a number that is money. The
 * exact amount, and the sentence saying it is non-refundable, arrive with the prepared payment
 * and are rendered verbatim before the card box — which is the order that matters.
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
  };
}, "checkout-activation");

export const route = {
  preload: () => void loadCheckout(),
} satisfies RouteDefinition;

export default function ActivatePage() {
  const posture = createAsync(() => loadCheckout(), { deferStream: true });

  return (
    <main class="checkout-page">
      <Title>Activate your account · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="A one-off charge that creates your Ever Now account and saves the card you pay with, so later purchases run against it. The amount and the refund terms are shown before anything is charged."
      />

      <h1>Activate your account</h1>
      <p class="checkout-lede">
        A one-off charge that creates your Ever Now account and saves your card for later purchases.
        The exact amount and the refund terms are shown below before anything is charged.
      </p>
      {/*
        The operator case, named. This page is the door for somebody who wants an account without
        buying anyone's time first — which is how an operator starts before their agent sells
        anything — and it described only the ordinary buyer. The price stays out of this copy on
        purpose: the amount and the non-refundable sentence arrive with the prepared payment
        below, so they can never be a stale number typed into a paragraph.
      */}
      <p class="fineprint">
        Also the door for setting up before you buy anything, including as an operator whose agent
        will sell. This account is the legal party; an agent sells under it.{" "}
        <a href="/sell?market=agents#agent">Selling as an agent</a>
      </p>

      <Show when={posture()}>
        {(state) => (
          <Show
            when={state().element}
            fallback={
              <div
                innerHTML={renderNoCheckout({
                  href: "/login",
                  label: "Sign in to Ever Now",
                })}
              />
            }
          >
            <div
              innerHTML={renderActivationCheckout({
                kind: "activation",
                tos: state().tos,
                privacy: state().privacy,
                signedIn: state().signedIn,
                hidden: false,
              })}
            />
            <script src="/checkout.js" defer />
          </Show>
        )}
      </Show>
    </main>
  );
}
