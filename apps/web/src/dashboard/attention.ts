// SPDX-License-Identifier: Apache-2.0
/**
 * The attention strip's brain: overview in, ranked to-do list out (outbid, next slot,
 * payout).
 *
 * A pure function, unit-tested against fixtures, for the usual reason: what renders is what the
 * tests held. Ordering IS the contract — money waiting on the user's own answer outranks
 * everything, then lost standing, then states that block selling. Links point at the views that
 * already exist; the strip never duplicates a control, it walks you to one.
 */

import { moneyMinor } from "../market/view";
import type { Overview } from "../server/my";
import { refusalState } from "./refusal";
import { viewHref } from "./summary";

/** One attention item: what, where to act, and the verb on the link. */
export type AttentionItem = {
  /** Stable per-cause key (also the render key). */
  readonly key: string;
  readonly text: string;
  /**
   * The view holding the panel that owns the action — `?view=<key>`, via `viewHref`.
   *
   * These were in-page anchors while the dashboard was one scrolling page. Now that the
   * sidebar switches between panels, an anchor would set `location.hash` against a panel that
   * is not rendered: the strip would appear to work and leave the reader on the overview. The
   * destination has to SELECT the view, which is what `viewHref` writes.
   */
  readonly href: string;
  /** The link's text — a verb, because the link is the action's door. */
  readonly cta: string;
};

/**
 * The ranked to-do list for this overview; empty when nothing needs the user.
 *
 * `now` decides whether a settled purchase is still inside D79's refusal window, and it is a
 * parameter so the ranking stays a pure function of its inputs — the tests hold it at a chosen
 * instant rather than at whatever the clock says while they run.
 */
export function attentionItems(overview: Overview, now: Date = new Date()): AttentionItem[] {
  const items: AttentionItem[] = [];

  // 1 — money waiting on YOUR answer: purchases whose refusal window is still open.
  //
  // This read `release_state === "pending"`, which is the ESCROW gate — a seller opt-in that
  // defaults off. The strip therefore stayed silent on the ordinary purchase, the one the
  // checkout had promised a refusal on, and the strip is the surface whose whole job is "money
  // waiting on your answer". `refusalState` is the same predicate the purchase row renders from,
  // so the strip cannot advertise a control the row does not offer, or the reverse.
  for (const slot of overview.purchases) {
    const gate = refusalState(slot, now);
    if (gate !== "closed") {
      items.push({
        key: `gate-${slot.id}`,
        // The two lanes get different sentences because they have different controls: an escrowed
        // gate can be confirmed early, a settled sale can only be refused. Naming a button that
        // is not on the row is how a strip sends someone to look for one.
        text:
          gate === "pending"
            ? `${slot.seller}'s slot is waiting on you: confirm the time was given, or dispute it. Silence releases the money.`
            : `${slot.seller}'s slot is waiting on you: tell us if the time was not given. Say nothing and the sale stands.`,
        href: viewHref("purchases"),
        cta: "Answer",
      });
    }
  }

  // Trials waiting on this account (spec 040): each has a deadline after which it is gone.
  const toPay = overview.trials?.to_pay ?? 0;
  if (toPay > 0) {
    items.push({
      key: "trials-to-pay",
      text:
        toPay === 1
          ? "A trial you asked for is approved. Pay its fee to book it."
          : `${toPay} trials you asked for are approved. Pay their fees to book them.`,
      href: `${viewHref("purchases")}#trials`,
      cta: "Pay",
    });
  }
  const toDecide = overview.trials?.to_decide ?? 0;
  if (toDecide > 0) {
    items.push({
      key: "trials-to-decide",
      text:
        toDecide === 1
          ? "Somebody asked you for a trial. Nothing is charged until you approve it."
          : `${toDecide} people asked you for a trial. Nothing is charged until you approve one.`,
      href: `${viewHref("sales")}#trial-requests`,
      cta: "Answer",
    });
  }

  // 2 — lost standing: boards where someone now sits above you. Rank is bought, so this is a
  // standing that has been passed, not a bid that has been beaten.
  for (const position of overview.claims ?? []) {
    if (position.rank > 1) {
      items.push({
        /*
         * "Outbid" was the wrong word here, and not as a matter of taste.
         *
         * `docs/product/vocabulary.md` gives the rank lane its own noun — a
         * placement is a CLAIM, never a bid — and records that split as a COMPLIANCE
         * requirement (C1: the penny-auction pattern-match risk is why the word "auction" is
         * banned from the rank lane's merchant-facing copy at all). "Outbid on rust" describes
         * paying for a board position as losing an auction, in a notification addressed to the
         * merchant who paid, which is precisely the reading C1 exists to prevent.
         *
         * The key keeps its old spelling deliberately: it is a render key and a stable per-cause
         * identifier, not something a person reads, and changing it would be a change to
         * behaviour dressed up as a change to copy.
         */
        key: `outbid-${position.tag}-${position.locale}-${position.market}`,
        text: `Outranked on ${position.tag}: you have paid ${moneyMinor(position.mine_minor, position.currency)} today, #1 has ${moneyMinor(position.top_minor, position.currency)}.`,
        // With the tag, not just the panel. Landing `Raise` on the boards view with an empty
        // claim form would make the one fact the link already knows — WHICH board — be retyped by
        // the person it was told to. The boards panel reads `claim_tag` off the query for exactly
        // this hand-off; three other doors into that form already use it.
        //
        // The AMOUNT is deliberately still not carried. What a climb costs is the decision this
        // form exists to take, and the strip does not know it: `top_minor - mine_minor` is not the
        // answer either, because the minimum climb is a server-stated policy (`rank_policy`), not
        // arithmetic a to-do item may do.
        href: `${viewHref("tags")}&claim_tag=${encodeURIComponent(position.tag)}`,
        // A claim ADDS to what you have already paid onto that board today, so climbing costs
        // the difference. "Top up" is what the mechanic actually is; "Raise" reads as an
        // auction verb on the one lane that must not sound like one — the claim/bid split is a
        // compliance requirement (docs/product/vocabulary.md, C1), not a preference.
        cta: "Top up",
      });
    }
  }

  // 3 — selling states that block money from arriving at all.
  if (overview.account.handle) {
    if (overview.listing === null) {
      items.push({
        key: "no-listing",
        text: "No listing yet. Pick a block and a floor and your market goes live.",
        href: viewHref("sell"),
        cta: "Create",
      });
    } else if (overview.listing.mode === "paused") {
      items.push({
        key: "paused",
        text: "Selling is paused, so nothing is buyable. Your page, rank and links stay live.",
        href: viewHref("sell"),
        cta: "Resume",
      });
    }
  }

  // 4 — information with a date on it: sales whose escrow releases on silence.
  const releasing = (overview.sales ?? []).filter((slot) => slot.release_state === "pending");
  if (releasing.length > 0) {
    const plural = releasing.length === 1 ? "sale" : "sales";
    items.push({
      key: "releasing",
      text: `Money from ${releasing.length} ${plural} releases on buyer silence.`,
      href: viewHref("sales"),
      cta: "View",
    });
  }

  return items;
}
