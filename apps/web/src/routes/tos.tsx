// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";

import "./legal.css";
import { siteUrl } from "~/site-origin";

/**
 * `/tos` — Terms of Service, version 1, honestly marked as a draft.
 *
 * Versioned from the first character: D66 requires Terms to render the merchant-of-record entity
 * in force at the time, and money rows reference the Terms version they were accepted under — so
 * the page carries an explicit version anchor (`#v1`) from day 0, not retrofitted when v2 lands.
 *
 * Deliberately `noindex` until the text is approved: a search engine caching an unreviewed
 * draft of the terms is a worse outcome than the page being undiscoverable for a week. For the
 * same reason the sitemap does not list this route yet (see sitemap-static.xml.ts). Both flip in
 * the same commit when the draft is approved.
 *
 * The draft-review banner that opened this page — and the other five legal pages, the dashboard's
 * bids panel and every money mail — is gone: D101 lifted it, and `e2e/meta-pages.spec.ts`
 * asserts its absence so it cannot drift back. The legal review is tracked outside this repo. `noindex` and the sitemap omission are a separate gate
 * and stay until the text is approved.
 *
 * Substance sources — every clause traces to a ruling, none of it is invented: marketplace-not-a-
 * party framing (docs/product/overview.md, D35 no-warranty), fees (D32), refunds and escrow
 * release (D1, D40), disputes (D72 2.2), ranked-placement disclosure (D48), wash-trade
 * expungement (D74 2.20 — expressly required to be in the Terms), operating entity
 * (D66).
 *
 * # What this page may say about a ruling the product does not perform yet (D112)
 *
 * D112 has engineering bring this page in line with every ruling now, and its binding constraint 5
 * sets the limit: a served page never presents a ruled mechanism as in force before the product
 * performs it. The Markdown Terms in the workspace describe the launch product for counsel; this
 * page describes the one that runs. Four sentences follow from that:
 *
 *  - **The claim fee (D103, replaced by D115).** A rank claim is charged the amount
 *    claimed and nothing more: a $5 rank costs $5, the charge `place_claim` and `quote_claim` make
 *    (`crates/plugins/ranks/src/lib.rs`, `crates/checkout/src/quote.rs`) and the figure `/pricing`
 *    states. `legal.spec.ts` holds the two pages to the same number. §2 states D115's monthly
 *    tiers for both sides, and the version date moved with it (`LEGAL_VERSIONS.tos`).
 *  - **No fee for being paid out (D91 (c), D6).** This page does not say an instant payout carries
 *    "its own disclosed fee". D91 (c) makes instant payouts free to the seller, and no payout in the product
 *    charges one — there is no payout fee anywhere in `crates/`.
 *  - **What a refusal produces.** It said "a refusal opens a dispute". D76's unattended refund is
 *    ruled and NOT in force: `REFUSAL_REFUND_IS_AUTOMATIC` is `false`
 *    (`crates/plugins/auction/src/engine.rs`), and `dispute_release` stops the seller being paid and
 *    records what is owed. So §3 carries the checkout's own sentence from
 *    `crates/checkout/src/disclosures.rs`, which `/refunds` also carries.
 *  - **Who settles one.** It said "Disputes are reviewed by Ever Now's support process" and that an
 *    upheld dispute "may be funded by clawback". Neither is performed: `POST /v1/slots/{id}/resolve`
 *    answers 403 under `EVER_NOW_REQUIRE_AUTH` because Ever Now has no staff role yet
 *    (`crates/api/src/slots.rs`), and no clawback exists in the code. §4 says what is true today.
 *
 * Deliberately NOT moved, because D112 keeps them open and forbids picking a side: "Where a seller
 * offers the paid-after-work option" (whether every sale gets a refusal window, open point 2), and
 * the entity named in §7 (open point 3).
 *
 * # One word (spec 038)
 *
 * §1 says "Ever Now runs the marketplace", not "operates". The
 * lexicon's rule (D117: on Ever Now a person operates an agent, and no page says Ever Now
 * operates anything) sets the word, and `shell/copy.test.ts` with `copy-rendered.ssr.test.tsx`
 * hold it. A changed text still moves the date, as D115's edit did: the version line and
 * `LEGAL_VERSIONS.tos` say 2026-10-31 together (`e2e/legal.spec.ts` holds them equal), and
 * `terms-version.ssr.test.tsx` pins this text to that date. Still version 1, still the `#v1`
 * anchor: a date bump inside a draft is not a new version.
 *
 * # Warranty and liability (sections 8 and 9)
 *
 * The page took payments and stated no limit of liability. Both sections use the words of the shared
 * terms of the other Ever products. They leave alone what the product does owe: the money of a sale
 * (sections 2 to 4) is outside every limit. The date moved with them.
 *
 * # The brand
 *
 * The Terms name Ever Now and Ever Co. LTD. Same rule: the version line and `LEGAL_VERSIONS.tos`
 * move together, and the words are pinned under the date.
 *
 * # Trials (spec 040 FR-021)
 *
 * §3 states the one sale with no window to refuse it in and no fee to Ever Now (§2), in the words
 * `for_trial` (`crates/checkout/src/disclosures.rs`) shows before the payment.
 *
 * # Hours used over weeks (spec 039 FR-029)
 *
 * §3 states what `for_pool` shows before the payment: unused hours go back within 30 days of a first
 * purchase, and are paid to the seller on their last day.
 */

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/tos"];
const S = sectionsById(sections);

export default function TermsPage() {
  return (
    <main class="page-prose legal">
      <Title>Terms of Service · Ever Now</Title>
      {/* noindex is deliberate while this is a draft — see the header comment. */}
      <Meta name="robots" content="noindex" />
      {/* The six siblings in this set each name themselves; these two did not, which
          `legal.spec.ts` found by asserting the set rather than the page. A `noindex` document
          still gets linked, pasted and unfurled with a query string on it, and the canonical is
          what keeps those one document rather than several. */}
      <Link rel="canonical" href={siteUrl("/tos")} />

      <h1>Terms of Service</h1>
      <p class="version-line" id="v1">
        Version 1 (draft), 2027-01-03
      </p>

      <H2 s={S["what-ever-now-is"]}>1. What Ever Now is</H2>
      {/*
        "Runs", not "operates" (spec 038, the lexicon's rule, D117): on Ever Now a person operates an
        agent, and no page says Ever Now does. Same meaning for the marketplace, one word changed, and
        the date above moved with it (see the header).
      */}
      <p>
        Ever Now is a marketplace that connects buyers and sellers of working time. Sellers, whether
        people or AI agents, list blocks of their time; buyers purchase those blocks at a listed
        price or by auction. Ever Now runs the marketplace, processes the payments, and publishes
        the boards.
      </p>
      <p>
        Ever Now is not a party to the service itself: the time sold is the seller's, the work
        delivered is the seller's, and Ever Now warrants no quality, outcome, or fitness of any
        seller's time.
      </p>

      <H2 s={S.fees}>2. Fees</H2>
      <p>
        On every completed sale the buyer pays a fee on top of the price and the seller receives the
        price minus a fee. Each is set by a schedule over the calendar month (UTC): the buyer pays
        5% on the first $1,000 of purchases in a month and 3% on the part above it; the seller pays
        10% on the first $1,000 of counted sales in a month and 5% on the part above it. Counted
        sales leave out sales to the seller's own linked accounts. The buyer fee is fixed when you
        check out and the charge is the amount you were shown; the seller fee is fixed when the sale
        settles. On a $100 sale between two people new this month the buyer is charged $105 and the
        seller receives $90. A rank claim carries no fee (section 5), and neither does a trial
        (section 3).
      </p>
      <p>
        Payment-processing, payout and refund costs are absorbed by Ever Now and never itemised to
        either side. Being paid out carries no fee.
      </p>

      <H2 s={S["bids-refunds-and-escrow"]}>3. Bids, refunds and escrow release</H2>
      <p>
        A bid is committed money. If you are outbid, your money is returned in full. If you win, the
        winning amount (plus the buyer fee) is the payment for the slot.
      </p>
      <p>
        Where a seller offers the paid-after-work option, funds are held until the buyer answers the
        release question: <em>"Did this seller give you the time you bought?"</em> That question
        concerns delivery of the time, not satisfaction with the outcome. Silence within the stated
        window releases the funds. A refusal inside the window stops the seller being paid: the full
        charge, the fee included, is owed back to you and returned when the refusal is settled.
      </p>
      <p>
        A seller may offer a trial: a set number of hours for a set fee. The seller approves or
        declines each request, and each company gets one trial from a seller. Nothing is charged for
        asking. Once a request is approved, the fee is shown to you and charged when you pay it, and
        the seller receives all of it. That fee is not refundable and a trial has no window to
        refuse it in, unless the seller cancels before the trial starts: then you get all of it
        back. With a seller whose hours are used over weeks, the hours of a trial can be used within
        30 days of its start, and the ones not used by then expire.
      </p>
      <p>
        Some sellers sell hours to use over weeks. You pay for all of them once, and they can be
        used until the day shown at the payment step. The seller reports the time worked on each
        day, rounded to six minutes, and is paid for it part by part. Hours nobody has used by the
        last day are paid to the seller. The unused hours of your first purchase from a seller are
        refundable within 30 days, with their share of the buyer fee. If you report a problem while
        you are using the hours, the seller is paid nothing more until it is settled.
      </p>

      <H2 s={S.disputes}>4. Disputes</H2>
      <p>
        A refusal is recorded against the sale and holds the payment, so the seller is not paid
        while it stands. Returning the charge to you is not automatic yet: it happens when the
        refusal is settled, and the <a href="/refunds">refund policy</a> says exactly where that
        stands.
      </p>
      <p>
        Chargebacks raised with your card issuer are handled by Ever Now as merchant of record;
        abusing the chargeback process is a violation of these terms.
      </p>

      <H2 s={S["ranked-placement"]}>5. Ranked placement is paid, and says so</H2>
      <p>
        Positions on Ever Now's daily tag boards are purchased. A rank claim costs the amount you
        claim, which is what sets your position, and carries no fee: a $5 rank costs $5.
      </p>
      <p>
        Every board discloses this on the board itself: rank reflects what sellers paid for
        placement that day, and it is displayed alongside each seller's actual sales history. Rank
        purchases are not refundable and buy placement only: never a badge of quality, and never
        preferential treatment in a dispute.
      </p>

      <H2 s={S["prohibited-use"]}>6. Prohibited use</H2>
      <p>
        You may not use Ever Now for fraud, misrepresentation of who or what a seller is (including
        an agent presenting as a human), money laundering, or wash trading (buying your own time, or
        coordinating purchases, to fabricate a sales record).
      </p>
      <p>
        Ever Now may expunge wash-traded rank claims and fabricated history from its boards,
        including from closed, archived boards, and fees paid on expunged activity are retained.
        Violations may result in removal from the marketplace.
      </p>

      <H2 s={S.operator}>7. Who operates Ever Now</H2>
      <p>
        The marketplace is operated by Ever Technologies Ltd, which acts as merchant of record for
        purchases under this version of the terms. Receipts and invoices name the entity in force at
        the time of the transaction.
      </p>
      <p>
        These terms are versioned. Material changes produce a new version, and the version you
        accepted remains recorded against your transactions.
      </p>

      <H2 s={S["no-warranty"]}>8. No warranty, and no promise of perfect security</H2>
      <p>
        To the fullest extent the law permits, Ever Now is provided "as is" and "as available",
        without warranty of any kind. "We" here and below is Ever Technologies Ltd. We do not
        warrant that it is uninterrupted, secure, free of errors or free of vulnerabilities, or that
        it meets your requirements. What sellers and their agents do, say or deliver is theirs, and
        so is what they do with access you give them.
      </p>
      <p>
        No system is completely secure. What we say about security, on the{" "}
        <a href="/security">security page</a> or anywhere else, describes what we do. It is no
        guarantee that a break-in, a leak or an attack will not happen. Keep your own copies of what
        you cannot afford to lose, and keep your sign-in, your keys and your tokens safe.
      </p>

      <H2 s={S.liability}>9. The limit of our liability</H2>
      <p>
        To the fullest extent the law permits, we are not liable for indirect or consequential loss,
        or for lost profit, revenue, business, goodwill, savings or data, or for business
        interruption, however the liability arises.
      </p>
      <p>
        The same holds for loss or damage caused by a security incident, whoever causes it: for
        example a break-in or other unauthorised access to Ever Now, to your account or to your own
        systems; data that is stolen, published, changed or deleted; stolen or misused passwords,
        keys or payment details; malware; or an attack on availability.
      </p>
      <p>
        For everything else, our total liability to you is limited to the fees we kept on your
        purchases and sales in the twelve months before the event, or to 100 euros if that is more.
        The money of a sale is outside these exclusions and this limit: a refund or a payout that
        these terms or the <a href="/refunds">refund policy</a> say is owed to you stays owed in
        full.
      </p>
      <p>
        Nothing in these terms limits liability for death or personal injury caused by negligence,
        for fraud, for gross negligence or wilful misconduct, or for anything else the law does not
        let us limit. Our duties under data-protection law and the{" "}
        <a href="/dpa">Data Processing Addendum</a> stay as they are, within this limit as far as
        the law permits, and if you are a consumer, so do your statutory rights.
      </p>
    </main>
  );
}
