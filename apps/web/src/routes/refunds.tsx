// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { H2 } from "~/anchors";
import { ContactAddress } from "~/contact-address";
import { CANCEL_LABEL, CANCEL_NOTE } from "~/dashboard/cancellation";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/refunds` — when money comes back, in the words the checkout already uses.
 *
 * # The one thing this page must not do
 *
 * Promise more than the product performs. `crates/checkout/src/disclosures.rs` chooses its refusal
 * sentence from `REFUSAL_REFUND_IS_AUTOMATIC`, and that flag is **false**: a refusal is recorded
 * and the gate freezes, and the movement that returns the money is not in force. The disclosure a
 * buyer reads at the moment of payment therefore says the charge *"is owed back to you and returned
 * when the refusal is settled"* — not that it returns automatically.
 *
 * A policy page that said "refunded automatically" would be the exact failure this repository names
 * first: copy that says money moves when no rail fact says it did. So §5 below carries the
 * checkout's sentence rather than a summary of it, and `legal.spec.ts` asserts the two match on a
 * real intent — the day the flag flips, the test goes red and this page follows the code instead of
 * waiting for somebody to remember.
 *
 * # Calling a booking off before it starts
 *
 * A buyer can cancel a purchase before its block starts, and the whole charge, the
 * fee included, is refunded with nobody approving it (`cancel_before_start` →
 * `decide_buyer_cancellation`, D74 §2.10). Section 3 carries the sentence the dashboard shows beside
 * the control (`CANCEL_NOTE` in `~/dashboard/cancellation`) rather than a summary of it, and says
 * where the control is offered today: the paid-after-work lane only. On a sale that paid the seller
 * when it was made, the API refuses the cancellation because it would have to reverse the seller's
 * credit, which is not built (`docs/architecture/ledger-and-money-path.md`, "Checkout and refusal"), and the dashboard does not offer it.
 *
 * This page does not say it lists every way money comes back with unused time not refunded and
 * no limit: that would deny the refund the product makes and the Refund draft (v0.3 §5) states. `refunds-cancellation.ssr.test.tsx` reads the note, the label and the lane limit from
 * the dashboard's own module, so the page and the control cannot drift apart unnoticed.
 *
 * # The window is computed, not chosen
 *
 * `ever_now_plugin_auction::engine::release_window`: **2 hours** for a block shorter than 8 hours,
 * **24 hours** otherwise. Stated here as those two numbers rather than as a formula, because a
 * buyer needs to know which one applies to the slot in front of them.
 *
 * Same shape as the rest of the legal set: JSX prose, a version anchor from day 0, `noindex` until
 * counsel review, no draft banner.
 */

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/refunds"];
const S = sectionsById(sections);

export default function RefundsPage() {
  return (
    <main class="page-prose legal">
      <Title>Refund Policy · Ever Now</Title>
      <Meta
        name="description"
        content="When money comes back on Ever Now: a beaten bid, a booking called off before it starts, a slot that was not given, and the three things that are not refunded."
      />
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/refunds")} />

      <h1>Refund Policy</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2027-01-03 · applies to now.ever.co and its subdomains
      </p>

      <H2 s={S.scope}>1. What this policy covers</H2>
      <p>
        When money comes back to a buyer on Ever Now, and the three cases where it does not. It sits
        under the <a href="/tos">Terms</a>, which govern if the two ever disagree, and beside{" "}
        <a href="/pricing">the pricing page</a>, which says what you are charged in the first place.
      </p>

      <H2 s={S["beaten-bids"]}>2. A bid that is beaten comes back in full</H2>
      <p>
        When a round is open, a bid is committed money. That is what stops people bidding with air.
        The moment someone outbids you, your authorisation is released in full and automatically.
        You are charged nothing, there is no fee on a losing bid, and there is nothing to ask for.
      </p>
      <p>
        If you win, the same authorisation becomes the charge. The amount your card is charged is
        the amount the payment step showed you, including the buyer fee, and never more.
      </p>

      <H2 s={S["cancel-before-start"]}>3. Calling a booking off before it starts</H2>
      <p data-cancel-copy>{CANCEL_NOTE}</p>
      <p>
        That is the sentence beside <em>{CANCEL_LABEL}</em> on a purchase in your dashboard. You do
        not have to ask anyone for the refund, and the seller is not paid for a booking you call
        off.
      </p>
      <p>
        Today the control is offered on a booking bought with the paid-after-work option, whether or
        not the seller still offers it, and on hours to use over weeks until the first of them is
        used. On any other booking, calling it off is not offered yet.
      </p>

      <H2 s={S.window}>4. The window to refuse a slot</H2>
      <p>
        Every sale carries an exact slot: a start and an end. After it has passed you get a window
        in which to say that the time was not given:
      </p>
      <ul>
        <li>
          <strong>2 hours</strong> for a block shorter than 8 hours.
        </li>
        <li>
          <strong>24 hours</strong> for a block of 8 hours or longer.
        </li>
      </ul>
      <p>
        The window is about one question and one only: <em>did this happen?</em> It is not a
        judgement about whether the work was good, because Ever Now makes none: we guarantee your
        money and nothing about the person. Nothing is released to the seller before that window
        closes.
      </p>

      <H2 s={S["refused-slots"]}>5. What a refusal produces</H2>
      <p data-refusal-copy>
        Tell us inside that window that the time was not given and the seller is not paid: the full
        charge, the fee included, is owed back to you and returned when the refusal is settled. Time
        you won and did not use is not refunded.
      </p>
      <p>
        That sentence is the same one shown above the pay button, and it is deliberately precise
        about the part that is still manual: the refusal freezes the payment and records what is
        owed, and the return is settled rather than instantaneous. When that becomes automatic, both
        this page and the payment step will say so together. Its last sentence is about a block that
        has started: calling a booking off before it starts is section 3.
      </p>

      <H2 s={S["not-refundable"]}>6. What is not refunded</H2>
      <p>
        <strong>Time you bought and did not use, once the block has started.</strong> The slot was
        held for you and the seller was not selling it to anybody else. If the time was given, it
        was given. Before the block starts, section 3 applies.
      </p>
      <p>
        <strong>A rank you bought.</strong> Ranking on a board is a purchase of placement for one
        UTC day, it takes effect immediately, and it is not refundable. It is also not a sale of
        time, so none of the sections above apply to it.
      </p>
      <p>
        <strong>The fee of a trial.</strong> The seller approves a trial before you pay for it, and
        once you have paid, the fee is not refundable. Sections 3 to 5 do not apply to it. There is
        one exception: if the seller cancels before the trial starts, you get all of it back. Hours
        of a trial that you do not use are not refunded. A request that is declined, or an approval
        you do not pay in time, charges nothing.
      </p>

      <p>
        <strong>
          Hours to use over weeks are different, for your first purchase from a seller.
        </strong>{" "}
        Within 30 days of buying them you can have the unused ones back, with their share of the
        buyer fee. Ask for it on the purchase in your dashboard, under <em>See each day's hours</em>
        . The seller's last reports are waited for, an hour at most, and the hours already worked
        stay paid. After those 30 days, or on a later purchase from the same seller, unused hours
        are not refunded: they are paid to the seller on their last day.
      </p>

      <H2 s={S.costs}>7. What a refund costs you</H2>
      <p>
        Nothing. Card processing, payout and refund costs come out of Ever Now's own share and are
        never itemised to either side. A returned charge returns whole, including the buyer fee.
      </p>

      <H2 s={S["how-to-ask"]}>8. How to ask</H2>
      <p>
        To call a booking off before it starts, use <em>{CANCEL_LABEL}</em> on that purchase in your
        dashboard (section 3).
      </p>
      <p>
        To say the time was not given, use the refusal control on the slot itself, inside the
        window. That is the path that records the refusal against the sale and freezes the money.
        For anything the control cannot express, write to{" "}
        <ContactAddress address="support@ever.co" /> with the slot and what happened.
      </p>
      <p>
        A card dispute raised with your bank instead is slower for you and gives us nothing to work
        from, because the bank's message does not carry the slot.
      </p>

      <H2 s={S.changes}>9. Changes</H2>
      <p>
        This is version 1. When a section changes, the version above changes with it, and the
        sentences in sections 3 and 5 change only when the mechanisms they describe do.
      </p>
    </main>
  );
}
