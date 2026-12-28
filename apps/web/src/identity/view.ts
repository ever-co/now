// SPDX-License-Identifier: Apache-2.0
/**
 * Identity verification, as the seller and the buyer will read it (spec 026 US3, US5, FR-024).
 *
 * Two things live here, and both are pure functions of the API's answer for the same reason the
 * market view is: the tests must render the real words from fixture JSON, for EVERY state, with no
 * Solid compiler in the way, and the profile card and board row are string renderers already, so a
 * badge they will one day share has to be a string too.
 *
 *  1. **One sentence per state** (`panelCopy`). Spec 026 US5 is a table — each state the record
 *     can be in, what Settings says, and what the seller can do — and this module IS that table,
 *     transcribed, with an exhaustive switch so a state the API adds and this file does not know
 *     fails the typecheck rather than rendering a blank panel. The panel component prints these
 *     lines; it composes none of them. That is the same posture `routes/dashboard/settings.tsx`
 *     already holds for the block ladder: the words a seller reads are decided in one place.
 *  2. **The badge** (`renderIdVerifiedPill`). Its text, its accessible name and its one meaning
 *     sentence are fixed by FR-024 and used identically on every surface — the profile card, the
 *     board row, `/docs/how-it-works` and the seller's own Settings preview — so they are constants
 *     here and nowhere else. It is **positive-only** (018 FR-060, spec 026 FR-023): for an
 *     unverified seller it returns the empty string, never an "unverified" mark, and the test for
 *     that absence carries the verified control beside it.
 *
 * # What is deliberately absent
 *
 * No price. `price_minor` arrives from the API, which reads it from `EVER_NOW_IDENTITY_PRICE_MINOR`,
 * which ships **unset** until Stripe Identity's current per-verification price has been read from
 * Stripe's own pricing page (spec 026's MUST-CONFIRM). This file formats whatever it is given with
 * the same `moneyMinor` the checkout page uses (FR-007: one number, one formatter), and would print
 * nothing sensible for a price nobody set — which is right, because the API answers
 * `offered: false` in that case and the panel never renders.
 *
 * Nothing here is reachable tonight: the panel is behind `EVER_NOW_IDENTITY_VERIFICATION=1` (default
 * off) AND an API route that does not exist yet, and the badge has no render site but the
 * seller's own preview. The words are pinned now so that when the route lands, the copy is already
 * the ruled copy, tested, rather than whatever the implementer types that evening.
 */

import { esc, moneyMinor } from "../market/view";
import type { IdentityOffer, IdentityState } from "../server/my";

/** The badge's visible text and its accessible name — the same two words, FR-024. */
export const ID_VERIFIED_TEXT = "ID verified";

/**
 * The one ruled sentence about what the badge means, and what it does not (spec 026 US3.1,
 * FR-024). It is the `title` on every rendering of the mark and the sentence
 * `/docs/how-it-works` will carry; a second wording anywhere would be a second claim.
 */
export const ID_VERIFIED_MEANING =
  "Ever Now has checked a government ID and a matching selfie through Stripe Identity. " +
  "It says who this seller is, not how good the work is.";

/** Every state a verification record can be in, in the order spec 026 FR-016 lists them. */
export const IDENTITY_STATES: readonly IdentityState[] = [
  "unverified",
  "pending_payment",
  "awaiting_check",
  "processing",
  "requires_input",
  "verified",
  "canceled",
  "failed_to_start",
  "revoked",
  "lapsed",
];

/**
 * What the seller can do from a state, if anything.
 *
 * `opt_in` is a form post (it prepares a checkout and the server redirects to it); `link` is a
 * plain anchor to a page the seller continues on — Stripe's hosted page, or the pending checkout.
 * `null` is a state with nothing to do, and the panel renders no control for it rather than a
 * disabled one: a button that cannot be pressed is a question the seller has to answer for
 * themselves, and every sentence here already says what is happening.
 */
export type IdentityControl =
  | { readonly kind: "opt_in"; readonly label: string }
  | { readonly kind: "link"; readonly label: string; readonly href: string }
  | null;

/** The panel's copy for one state: the lines to print, in order, and the control (or none). */
export type IdentityPanelCopy = {
  readonly lines: readonly string[];
  readonly control: IdentityControl;
};

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

/**
 * `YYYY-MM` → "September 2026". The public profile carries `verified_since` at MONTH precision
 * and nothing finer (spec 026 US3.4 — a day-precision timestamp is one more fact about a person
 * than the badge needs), so this is the only date shape the badge ever renders.
 *
 * Anything that is not `YYYY-MM` comes back as it arrived: a formatter that invented a month for a
 * malformed input would be lying with more confidence than the API did.
 */
export function monthYear(yyyyMm: string): string {
  const match = /^(\d{4})-(\d{2})$/.exec(yyyyMm);
  if (!match) return yyyyMm;
  const month = MONTHS[Number(match[2]) - 1];
  return month ? `${month} ${match[1]}` : yyyyMm;
}

/**
 * The UTC calendar day of an ISO timestamp → "5 September 2026". Used only on the seller's OWN
 * panel (when a verification was withdrawn or lapsed), where the day is theirs to know.
 */
export function dayOf(iso: string): string {
  const match = /^(\d{4})-(\d{2})-(\d{2})/.exec(iso);
  if (!match) return iso;
  const month = MONTHS[Number(match[2]) - 1];
  return month ? `${Number(match[3])} ${month} ${match[1]}` : iso;
}

/** The opt-in control's label, with the price the seller will be charged in it (US5). */
export function optInLabel(offer: Pick<IdentityOffer, "price_minor" | "currency">): string {
  return `Verify my ID for ${moneyMinor(offer.price_minor, offer.currency)}`;
}

/**
 * Spec 026 US5, as code: one sentence (or, for the unverified seller, the ordered paragraphs of
 * US1.2) and one control per state.
 *
 * The switch is exhaustive over `IdentityState`; the `never` at the bottom is what turns a state
 * this file does not know into a compile error instead of an empty panel.
 */
const LOST_VERIFICATION =
  "The badge is off your page and your guard is back to 48–72 hours. Verifying again is a new " +
  "check at the same price.";

export function panelCopy(offer: IdentityOffer): IdentityPanelCopy {
  const price = moneyMinor(offer.price_minor, offer.currency);
  const optIn: IdentityControl = { kind: "opt_in", label: optInLabel(offer) };
  switch (offer.state) {
    case "unverified":
      return {
        // US1.2's order: optional; what Stripe asks for, and where; the price and that it is not
        // refunded; what it buys; what it does not say.
        lines: [
          "Verifying your identity is optional. Nothing you have today depends on it.",
          "Stripe will ask for a government ID and a matching selfie, on Stripe's own page. Ever Now sees the result, never the documents.",
          `The check costs ${price}, paid when you opt in. It is not refunded if the check fails, is cancelled, or is not completed.`,
          "A verified seller carries an “ID verified” badge on their page and waits a guard of at most 24 hours instead of 48–72 hours.",
          "It says who you are, not how good the work is.",
        ],
        control: optIn,
      };
    case "pending_payment":
      return {
        lines: [
          "You started a check but have not paid for it yet. If you do not, the checkout expires on its own and nothing is charged.",
        ],
        control: offer.checkout_url
          ? { kind: "link", label: "Resume checkout", href: offer.checkout_url }
          : null,
      };
    case "awaiting_check":
      return offer.hosted_url
        ? {
            lines: ["Paid. Continue on Stripe's page to submit your ID."],
            control: { kind: "link", label: "Continue to Stripe", href: offer.hosted_url },
          }
        : { lines: ["Paid. We are starting your check with Stripe."], control: null };
    case "processing":
      return {
        lines: ["Stripe is checking your documents. This usually takes minutes; sometimes longer."],
        control: null,
      };
    case "requires_input":
      return {
        // The API turns Stripe's `last_error.code` into a plain-words category (FR-034 keeps the
        // free-text `reason` out of Ever Now entirely); this prints the category and nothing else.
        lines: [
          offer.error_category ??
            "Stripe needs something more from you before it can finish the check.",
        ],
        control: offer.hosted_url
          ? { kind: "link", label: "Try again on Stripe", href: offer.hosted_url }
          : null,
      };
    case "verified":
      return {
        lines: [
          `${
            offer.verified_since
              ? `ID verified since ${monthYear(offer.verified_since)}.`
              : "ID verified."
          } The badge is on your page; your guard is at most 24 hours.`,
        ],
        control: null,
      };
    case "canceled":
      return {
        lines: [
          "The check was cancelled before it finished. The charge is not returned, as shown at checkout. A new check needs a new opt-in.",
        ],
        control: optIn,
      };
    case "failed_to_start":
      return {
        lines: [
          "We could not start your check with Stripe, so the charge is being returned in full.",
        ],
        control: null,
      };
    // Both of these told a seller that something had been taken away and not WHAT — which is
    // the half that changes what they do next. The consequence sentence is the same for both
    // (the badge and the shorter guard are what verification buys, per the unverified panel
    // above), so it is stated once and shared, and the button beneath it already says the price.
    case "revoked":
      return {
        lines: [
          offer.last_updated
            ? `Your verification was withdrawn on ${dayOf(offer.last_updated)}.`
            : "Your verification was withdrawn.",
          LOST_VERIFICATION,
        ],
        control: optIn,
      };
    case "lapsed":
      return {
        lines: [
          offer.last_updated
            ? `Your verification lapsed on ${dayOf(offer.last_updated)}.`
            : "Your verification lapsed.",
          LOST_VERIFICATION,
        ],
        control: optIn,
      };
    default: {
      const unknown: never = offer.state;
      throw new Error(`identity state ${String(unknown)} has no copy`);
    }
  }
}

/**
 * The "ID verified" pill, or nothing.
 *
 * Positive-only (018 FR-060, spec 026 FR-023): `false` renders the empty string — no
 * "unverified" word, no muted class, no placeholder that a stylesheet could later paint. The
 * visible text and the accessible name are both `ID_VERIFIED_TEXT`; the `title` is the one ruled
 * meaning. `data-id-verified` is what the e2e will find it by, on every surface that renders it.
 *
 * The class is the DASHBOARD's page sheet's (`dash-id-pill`), because the seller's own Settings
 * preview is the only render site tonight; the profile card and the board row get their own rule
 * in their own page sheets when phase 5 lands (FR-025 — never `app.css`).
 */
export function renderIdVerifiedPill(verified: boolean): string {
  if (!verified) return "";
  return (
    `<span class="dash-id-pill" data-id-verified title="${esc(ID_VERIFIED_MEANING)}">` +
    `${esc(ID_VERIFIED_TEXT)}</span>`
  );
}
