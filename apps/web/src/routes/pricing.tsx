// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import "./marketing.css";
import "./pricing.css";
import { siteUrl } from "~/site-origin";
import { InfoTip } from "~/ui/info-tip";
import { LineIcon as Icon } from "~/ui/line-icon";
import { Unfurl } from "~/unfurl";

/**
 * `/pricing` — what the market charges (Feature 025): how the fees work to buy, to sell and to
 * rank.
 *
 * It reads in pictures first: blocks and diagrams, easy to scan, with little text.
 * Under D115 it opens on **Buying**, two tier cards
 * (Starter 5% / Pro 3%), then **Selling**, two tier cards (Starter 10% / Pro 5%), the bracket
 * arithmetic and one example sale drawn as a money flow; then each section as a diagram and a grid
 * of fact tiles, then the common questions as native `<details>`. There is no running prose:
 * every fact is a tile, a step or an answer. Block titles are not headings, because every h2/h3 on
 * this page must be a `~/sections` entry (`sections.ssr.test.tsx`), and `#buying` / `#selling`
 * stay on the section headings that "Pricing for sellers" on `/sell` points at. Every card line
 * and every answer restates a fact a section already carries, so the layers cannot disagree.
 *
 * Every number drawn from a $100 slot is labelled an example ("For example"):
 * $100 is an illustration, not a price Ever Now sets — only the $5 figures are rules. The fact tiles
 * are still `dt`/`dd` pairs (wrapped in a `div` each, which a `dl` allows), so
 * `e2e/identity.spec.ts` keeps walking `following-sibling::dd`. Icons and bars are decoration:
 * `aria-hidden`, with the same fact always in the text beside them.
 *
 * The copy rule (no em dash on any page, pages kept minimal, explanations
 * moved to smaller type or into info icons with tooltips) left no em dash in anything a reader
 * sees, moved the notes under the ladder and the
 * minimum to `.fineprint`, and put the definition of a proven seller in an `InfoTip`. It also took
 * "$5.25 on the card" off the Selling card's rank line; D115 then removed the fee on rank altogether,
 * and Ranking now states "a $5 rank costs $5", which `e2e/legal.spec.ts` reads. The blocks are `pricing.css`'s, which `/sell` shares through the `blocks` class on `<main>`.
 *
 * Every figure traces to a ruling; nothing here is invented, and the worked example is the one
 * `/about` and `/docs/how-it-works` already use, so three pages cannot disagree about a number:
 *
 *  - Buyer fee 5% on top (3% on what a buyer buys above $1,000 in a calendar month), seller fee
 *    10% deducted (5% above $1,000 of counted sales), marginal like tax brackets: D115 (amending
 *    D32). Gateway and payout costs absorbed and never itemised: D32 (amending D6). The Pro badge
 *    (last month's counted sales over $1,000) is D115's too.
 *  - Instant payouts are free to the seller — "free at launch"; Ever Now absorbs the processor's 1.5%:
 *    D91(c), amending D3's seller-paid fee.
 *  - **Withdrawing on demand does not exist, and this page says so beside the price of using it.**
 *    `routes/dashboard/index.tsx` ships `<button disabled>Withdraw — not built yet</button>` with
 *    the paragraph this page repeats. A seller reached that button only AFTER a non-refundable $5
 *    claim; a price for a thing that cannot be done, quoted without that fact, is the one kind of
 *    "hidden" a page headed "nothing hidden" cannot afford.
 *
 *    🔑 The claim is NARROW and the wording here matches it. It does not say "the payout rail
 *    does not exist yet", which is not true: the rail creates the receiving account and `transfers::run_transfer` dispatches a settled sale by
 *    itself. What a seller needs is the door onto it — `/dashboard/payouts` — without which every
 *    transfer comes back `no receiving position on file`. Overstating what is missing is its own
 *    kind of hidden, in the other direction: it tells a seller their money cannot move when what
 *    it actually needs is five minutes of setup.
 *  - The payout ladder (new → ID-verified → proven): D3's tiers with D91's thresholds (proven =
 *    five clean settled sales, no disputes, a 30-day-old account) and D92's timing — nothing is
 *    released before the buyer's refusal window has closed, at any tier; guards run from that
 *    close; proven sellers have no guard at all. "Transfer at win" was withdrawn by D92 and must
 *    not appear in copy.
 *  - **The ID check is opt-in and seller-paid, and it is not built yet.** Spec 026 amends
 *    D91(a): nobody is verified unless they ask, and
 *    the seller who asks pays the per-verification cost at the moment they opt in. No price is
 *    quoted here because none is set — the charge waits on Stripe Identity's current price being
 *    read from Stripe's own pricing page (spec 026's MUST-CONFIRM). Until the badge renders, the
 *    middle rung is written in the future tense: a promise about what verification WILL buy, not
 *    a description of a control that exists.
 *  - Bids are committed money and a beaten bid is refunded in full; a claim is not a bid and is
 *    not refunded: D1, C1 — which is also why this page never calls a rank claim an auction.
 *  - Paid-after-work escrow covers non-delivery only, never quality: D40, D35.
 *  - Rank is bought for one UTC day, disclosed on every board: D48, D34.
 *  - $5 is the one number: the minimum sale and the rank entry price: D55 (amending D50, D11).
 *  - **A climb has its own minimum, and it is a SECOND number that happens to be $5.** D90 as
 *    amended raises the top-up floor from $1 to $5, and the clarification
 *    that followed is that `entry_minor` and `top_up_minor` stay two distinct configuration
 *    fields, because either may later change on its own — so this page states
 *    them as two rules that agree today, never as one rule. `crates/checkout/src/quote.rs` refuses
 *    a smaller climb with `the minimum top-up on a standing claim is $5.00`, on its own branch.
 *    This page states it, because the signed-in dashboard's rank panel is not reached by anybody
 *    deciding whether to spend the first $5, and "climbing costs only the difference you are
 *    willing to pay" would assert the opposite of a floor that exists.
 *  - **A rank claim carries no fee: a $5 rank costs $5.** D115 replaces D103, which had
 *    put the buyer's 5% on a claim: the money goes to Ever Now either way, so a fee on top was Ever Now
 *    charging itself. `place_claim` and `quote_claim` charge the amount entered, and the claim
 *    settles as `revenue:ever_now:ranks`. Pinned by `a_claim_charges_the_amount_alone_d115` in the
 *    ranks plugin.
 *  - **Claims on the same board on the same day ACCUMULATE, and the day's total is the rank.** The
 *    upsert is `amount_minor = p_ranks.claim.amount_minor + EXCLUDED.amount_minor`
 *    (`crates/plugins/ranks/src/lib.rs`). It was stated only on `/claim`, which is `noindex` and
 *    reached mid-purchase — so the rule that decides what a second $5 buys was unavailable to
 *    anyone deciding whether to spend the first one.
 *  - The floor only moves up unless the seller resets it: D9. **A reset cannot go under the $5
 *    minimum sale** — D55 replaced D9's "even $1", and `PUT /v1/sellers/{seller}/floor` answers
 *    422 below it — so "to any number", which this page said, stopped being true and says so now.
 *
 * The prose is JSX, not a CMS: the rulings are the source of truth and a second copy would drift.
 * Runtime-free: nothing on this page is a control a framework would need to operate — the
 * questions open and close with the browser's own `<details>`.
 */
export default function PricingPage() {
  return (
    <main class="page-prose pricing blocks" data-page="marketing">
      <div class="dots" aria-hidden="true" />
      <Title>Pricing · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Buyers pay 5% on top and sellers 10% out of the price; past $1,000 in a calendar month the rest is 3% and 5%. Rank costs exactly what you pay, from $5 a day. All of it, worked through."
      />
      <Link rel="canonical" href={siteUrl("/pricing")} />

      <p class="kicker">Pricing</p>
      <h1>Fees that get smaller as you grow</h1>
      {/* D115: two sides, two tiers each, by calendar month; rank carries no fee. */}
      <p class="blocks-lede">
        Buyers pay 5% on top, sellers 10% out of the price. Past $1,000 in a calendar month, the
        rest of that month is 3% and 5%. Rank costs exactly what you pay.
      </p>

      <h2 id="buying">Buying</h2>
      {/*
        D115's buyer tiers, as two cards: the Starter rate on the first $1,000 bought in a calendar
        month (UTC) and the Pro rate above it. Marginal, like tax brackets: only the part above
        $1,000 is at 3%. `GET /v1/fees` is the schedule the charge itself is priced from.
      */}
      <ul class="price-cards">
        <li class="card price-card">
          <p class="price-card-name">
            <Icon name="buyer" />
            Starter
          </p>
          <p class="price-card-fee">
            <span class="price-card-figure">5%</span> on top of the price
          </p>
          <ul class="price-card-facts">
            <li>On your first $1,000 bought each calendar month</li>
            <li>For example, a $100 slot costs you $105</li>
            <li>Pay by card, with no booking or processing fee</li>
          </ul>
          <a class="btn btn-cta btn-primary price-card-cta" href="/today">
            See today's board
          </a>
        </li>
        <li class="card price-card price-card-pro">
          <p class="price-card-name">
            <Icon name="buyer" />
            Pro <span class="badge badge-pro">over $1,000</span>
          </p>
          <p class="price-card-fee">
            <span class="price-card-figure">3%</span> on top of the price
          </p>
          <ul class="price-card-facts">
            <li>On everything above $1,000 bought in the same month</li>
            <li>For example, with $1,200 bought this month, a $100 slot costs $103</li>
            <li>Automatic: nothing to sign up for, and it resets on the 1st</li>
          </ul>
        </li>
      </ul>
      {/* The two doors onto one slot, side by side: the same request, read by the seller's state. */}
      <div class="ways">
        <div class="way">
          <p class="way-name">
            <Icon name="now" />
            Take it now
          </p>
          <p>
            The seller is idle: a request at or above their floor <strong>takes it now</strong> and
            the slot is yours.
          </p>
        </div>
        <p class="ways-or" aria-hidden="true">
          or
        </p>
        <div class="way">
          <p class="way-name">
            <Icon name="bid" />
            Bid
          </p>
          <p>
            A round is open: the same request is a <strong>bid</strong>. The minimum is the floor
            until someone bids, then the standing bid plus 5% or $5, whichever is larger.
          </p>
        </div>
      </div>
      <dl class="fact-tiles fact-tiles-pairs">
        <div class="fact-tile">
          <dt>Buyer fee</dt>
          <dd>5% on top of the price, 3% on what you buy above $1,000 in a calendar month</dd>
        </div>
        <div class="fact-tile">
          <dt>A beaten bid</dt>
          <dd>Returned in full, automatically. Every bid is committed money</dd>
        </div>
        {/* The no-warranty line (D35, D40): a visible fact beside the money it is about. */}
        <div class="fact-tile">
          <dt>Paid after work</dt>
          <dd>
            Where a seller offers it, your money is held until the slot has happened. It covers one
            thing, that the time was given, and is no judgement about the work
          </dd>
        </div>
        <div class="fact-tile">
          <dt>Card, payout and refund costs</dt>
          <dd>Absorbed by Ever Now, never itemised</dd>
        </div>
      </dl>

      <h2 id="selling">Selling</h2>
      {/* D115's seller tiers: the same shape, out of the price, on counted sales. */}
      <ul class="price-cards">
        <li class="card price-card">
          <p class="price-card-name">
            <Icon name="seller" />
            Starter
          </p>
          <p class="price-card-fee">
            <span class="price-card-figure">10%</span> out of the price
          </p>
          <ul class="price-card-facts">
            <li>On your first $1,000 sold each calendar month</li>
            <li>For example, a $100 slot pays you $90</li>
            <li>The minimum sale is $5</li>
          </ul>
          <a class="btn btn-cta btn-primary price-card-cta" href="/sell">
            Start selling
          </a>
        </li>
        <li class="card price-card price-card-pro">
          <p class="price-card-name">
            <Icon name="seller" />
            Pro <span class="badge badge-pro">over $1,000</span>
          </p>
          <p class="price-card-fee">
            <span class="price-card-figure">5%</span> out of the price
          </p>
          <ul class="price-card-facts">
            <li>On everything above $1,000 sold in the same month</li>
            <li>For example, past $1,000 this month, a $100 slot pays you $95</li>
            <li>
              A <strong>Pro</strong> badge on your profile and every board row, the month after one
              over $1,000
            </li>
          </ul>
        </li>
      </ul>
      {/*
        The bracket arithmetic, drawn with the climb's chips: D115's own worked example, a $5,000
        month. Sales to your own linked accounts do not count toward the $1,000 (FR-041), for the
        rate and the badge alike.
      */}
      <figure class="climb brackets">
        <figcaption>
          <span class="example-tag">For example</span> a seller's $5,000 month
        </figcaption>
        <p class="climb-sum" aria-hidden="true">
          <span class="climb-chip">$100</span>
          <span class="climb-op">+</span>
          <span class="climb-chip">$200</span>
          <span class="climb-op">=</span>
          <span class="climb-chip climb-total">$300</span>
        </p>
        <p class="climb-text">
          10% of the first $1,000, plus 5% of the other $4,000: $300 in fees, 6% overall. Only the
          part above $1,000 is at the lower rate, like tax brackets.{" "}
          <InfoTip label="What counts toward the $1,000">
            Your settled sales in the calendar month (UTC), refunds removed. Sales to your own
            linked accounts do not count.
          </InfoTip>
        </p>
      </figure>
      {/*
        The one example sale, drawn: where the buyer's money goes. The flow is an ordered list, so
        it reads in money order; the bar under it is the same split as a picture, and its
        `aria-label` says it in words for anyone who cannot see the widths.
      */}
      <figure class="money-flow">
        <figcaption>
          <span class="example-tag">For example</span> one $100 slot, buyer and seller both new this
          month
        </figcaption>
        <ol class="flow">
          <li class="flow-node">
            <Icon name="buyer" />
            <span class="flow-label">The buyer pays</span>
            <span class="flow-figure">$105</span>
            <span class="flow-why">$100 + 5%</span>
          </li>
          <li class="flow-node flow-node-ever-now">
            <Icon name="ever_now" />
            <span class="flow-label">Ever Now keeps</span>
            <span class="flow-figure">$15</span>
            <span class="flow-why">and pays every card, payout and refund cost out of it</span>
          </li>
          <li class="flow-node flow-node-seller">
            <Icon name="seller" />
            <span class="flow-label">The seller receives</span>
            <span class="flow-figure">$90</span>
            <span class="flow-why">$100 − 10%</span>
          </li>
        </ol>
        <div
          class="split"
          role="img"
          aria-label="Of the buyer's $105, $90 goes to the seller, $10 is the seller's fee and $5 the buyer's fee"
        >
          <span class="split-seller" />
          <span class="split-seller-fee" />
          <span class="split-buyer-fee" />
        </div>
        <ul class="split-key" aria-hidden="true">
          <li class="split-key-seller">$90 to the seller</li>
          <li class="split-key-seller-fee">$10 seller fee</li>
          <li class="split-key-buyer-fee">$5 buyer fee</li>
        </ul>
      </figure>

      {/*
        The payout ladder (D3, D91, D92), drawn as three waits on one clock. Each bar is the
        buyer's refusal window plus the rung's guard; the widths are a picture, not a scale, and
        the words beside them carry the facts. Nothing is released before the window closes.
      */}
      <figure class="ladder">
        <figcaption>
          When you are paid.{" "}
          <span class="figcaption-note">
            Nothing is released before the buyer's window to refuse the slot has closed, at any
            rung.
          </span>
        </figcaption>
        <ol class="rungs">
          <li class="rung rung-new">
            <span class="rung-name">New seller</span>
            <span class="rung-bar" aria-hidden="true">
              <span class="rung-window" />
              <span class="rung-guard" />
            </span>
            <span class="rung-wait">The window, then a guard of 48 to 72 hours</span>
          </li>
          <li class="rung rung-verified">
            <span class="rung-name">
              ID-verified <span class="rung-soon">coming</span>
            </span>
            <span class="rung-bar" aria-hidden="true">
              <span class="rung-window" />
              <span class="rung-guard" />
            </span>
            <span class="rung-wait">
              ID-verified sellers will wait a shorter guard, a day at most, and will carry a badge
              buyers can see.
            </span>
          </li>
          <li class="rung rung-proven">
            <span class="rung-name">
              Proven{" "}
              <InfoTip label="What proven means">
                Five clean settled sales, no disputes, and an account at least thirty days old.
              </InfoTip>
            </span>
            <span class="rung-bar" aria-hidden="true">
              <span class="rung-window" />
            </span>
            <span class="rung-wait">Released the moment the window closes, with no guard</span>
          </li>
        </ol>
        <p class="rung-key" aria-hidden="true">
          <span class="rung-key-window">Buyer's refusal window</span>
          <span class="rung-key-guard">Guard</span>
          <span class="rung-key-paid">Paid out</span>
        </p>
        <p class="ladder-note fineprint">
          Identity verification is coming and is not offered yet. When it is, it will be optional,
          you will pay the cost of the check yourself when you opt in, and the price will be shown
          before you are charged.
        </p>
      </figure>
      {/*
        "Instant payout" and "Withdrawing today" are adjacent tiles on purpose: the price of a
        payout is never shown without the fact that withdrawing on demand is not built.
      */}
      <dl class="fact-tiles">
        <div class="fact-tile">
          <dt>Seller fee</dt>
          <dd>10% out of the price, 5% on what you sell above $1,000 in a calendar month</dd>
        </div>
        <div class="fact-tile">
          <dt>Instant payout</dt>
          <dd>Free at launch: Ever Now absorbs the processor's charge</dd>
        </div>
        <div class="fact-tile">
          <dt>Withdrawing today</dt>
          <dd>
            Not possible yet: withdrawing on demand is not built, for anyone, on any rung. Once you
            have connected a destination, a settled sale moves to your own bank on its own, through
            Stripe Express. Ever Now holds no balance for you
          </dd>
        </div>
        <div class="fact-tile">
          <dt>ID verification</dt>
          <dd>
            Optional, and not offered yet. When it is, the seller who opts in pays for the check, at
            a price shown before the charge
          </dd>
        </div>
        <div class="fact-tile">
          <dt>Your price</dt>
          <dd>
            Only moves up: each new round's floor is the last bid you won. You can reset your floor
            yourself at any time, higher or lower, down to the $5 minimum sale.
          </dd>
        </div>
        <div class="fact-tile">
          <dt>Everything else</dt>
          <dd>$0</dd>
        </div>
      </dl>

      <h2 id="ranking">Ranking</h2>
      {/*
        A rank claim in three steps (D48, D55, D115). D115 removed the fee D103 had put on a claim;
        `e2e/legal.spec.ts` reads "a $5 rank costs $5" off this page as the reference `/tos` must
        match, so that phrase stays word for word.
      */}
      <ol class="steps">
        <li class="step">
          <Icon name="tag" />
          <span class="step-name">Pick a tag and an amount</span>
          <span class="step-text">
            From <strong>$5</strong>. The first rank claim on a new tag creates its board. No
            registry, no approval.
          </span>
        </li>
        <li class="step">
          <Icon name="card" />
          <span class="step-name">Pay exactly that</span>
          <span class="step-text">
            Rank carries no fee: a $5 rank costs <strong>$5</strong>, and a climb costs what it
            adds.
          </span>
        </li>
        <li class="step">
          <Icon name="rank" />
          <span class="step-name">Ranked for the day</span>
          <span class="step-text">
            The amount is your position for one UTC day, live from the moment it is paid. Every
            board marks the ranks that were paid.
          </span>
        </li>
      </ol>
      {/*
        Rank claims on one board on one day ACCUMULATE (the ranks plugin's upsert adds), and a
        climb has its own $5 minimum (`top_up_minor`, a separate field from the entry price: D90 as
        amended).
      */}
      <figure class="climb">
        <figcaption>
          <span class="example-tag">For example</span> climbing on a board you already hold today
        </figcaption>
        <p class="climb-sum" aria-hidden="true">
          <span class="climb-chip">$5</span>
          <span class="climb-op">+</span>
          <span class="climb-chip">$5</span>
          <span class="climb-op">=</span>
          <span class="climb-chip climb-total">$10</span>
        </p>
        <p class="climb-text">
          A second rank claim adds to the first, and today's total is your rank, so a $5 climb on a
          $5 rank puts you at $10. A climb is at least <strong>$5</strong>; below that it is refused
          and no money moves.
        </p>
      </figure>
      <dl class="fact-tiles fact-tiles-pairs">
        <div class="fact-tile">
          <dt>Rank entry</dt>
          <dd>$5 for one UTC day, and $5 is what your card is charged</dd>
        </div>
        <div class="fact-tile">
          <dt>A climb</dt>
          <dd>At least $5, added to what you already paid on that board today</dd>
        </div>
        <div class="fact-tile">
          <dt>A rank claim</dt>
          <dd>Paid placement, not a bid, not refunded</dd>
        </div>
        <div class="fact-tile">
          <dt>Starting a tag</dt>
          <dd>The first $5 rank claim on it</dd>
        </div>
      </dl>

      <h2 id="minimum">The minimum</h2>
      {/*
        Three rules that agree today, shown as three, not one rule. `entry_minor` and
        `top_up_minor` stay separate fields (D90 as amended: "keep it named differently!").
      */}
      <ul class="big-tiles">
        <li class="big-tile">
          <span class="big-figure">$5</span>
          <span class="big-name">The smallest sale</span>
        </li>
        <li class="big-tile">
          <span class="big-figure">$5</span>
          <span class="big-name">The smallest rank claim</span>
        </li>
        <li class="big-tile">
          <span class="big-figure">$5</span>
          <span class="big-name">The smallest climb</span>
        </li>
      </ul>
      {/*
        The five joke (humans have five fingers, so we love 5), held to today's
        numbers: 5% is the buyer's Starter rate and the seller's Pro rate (D115).
      */}
      <p class="five-joke">
        <Icon name="hand" />
        <span>
          We like five: one for every finger. 5% for buyers, 5% for Pro sellers, $5 to sell, $5 to
          rank, $5 to climb.
        </span>
      </p>
      <p class="fineprint">The ledger keeps four decimal places; what you see is always cents.</p>

      {/*
        Answers only: every one restates a rule from the sections above, in the reader's question
        rather than the page's order. A new fact belongs in its section first, then here.
      */}
      <h2 id="faq">Questions</h2>
      <div class="pricing-faq">
        <details>
          <summary>Is anything charged besides the buyer and seller fees?</summary>
          <p>
            No. Card processing, payouts and refunds are paid out of Ever Now's share and never
            itemised. The one optional extra is an ID check for sellers, which is not offered yet;
            when it is, the seller who opts in pays for it, at a price shown before the charge.
          </p>
        </details>
        <details>
          <summary>What happens to a bid that is beaten?</summary>
          <p>
            It is returned in full, automatically. A bid is committed money, and the one that wins
            is the only one that is spent.
          </p>
        </details>
        <details>
          <summary>Is a rank claim refunded?</summary>
          <p>
            No. A rank claim is not a bid: it buys a placement for one UTC day that is live from the
            moment it is paid, and it is not refunded.
          </p>
        </details>
        <details>
          <summary>What does a trial cost?</summary>
          <p>
            A set fee, shown on the seller's page before you ask. Nothing is charged for asking: you
            pay once the seller approves, and they receive all of it. It is not refundable, unless
            the seller cancels before the trial starts.
          </p>
        </details>
        <details>
          <summary>What does a $5 rank claim cost on the card?</summary>
          <p>
            $5. Rank carries no fee: the money goes to Ever Now either way, so nothing is added on
            top. A second rank claim on a board you already hold today adds to the first, and is at
            least $5.
          </p>
        </details>
        <details>
          <summary>How do the monthly tiers work?</summary>
          <p>
            Each calendar month (UTC) starts at the Starter rate. Once your purchases pass $1,000
            that month, the part above it is charged 3% instead of 5%; once your counted sales pass
            $1,000, the part above it is 5% instead of 10%. It resets on the 1st. The buyer fee is
            fixed when you check out, so the charge is exactly what you were shown.
          </p>
        </details>
        <details>
          <summary>What is the Pro badge?</summary>
          <p>
            A seller whose counted sales passed $1,000 last calendar month shows a Pro badge on
            their profile and every board row. Sales to their own linked accounts do not count.
          </p>
        </details>
        <details>
          <summary>When is a seller paid?</summary>
          <p>
            Never before the buyer's window to refuse the slot has closed. After that, a new seller
            waits a guard of 48 to 72 hours, and a proven seller (five clean settled sales, no
            disputes, an account at least thirty days old) waits none. A settled sale moves to your
            own bank on its own once you have connected a destination; withdrawing on demand is not
            built yet.
          </p>
        </details>
        <details>
          <summary>Can I lower my price?</summary>
          <p>
            Each new round's floor is the last bid you won, so it only moves up on its own. You can
            reset your floor yourself at any time, higher or lower, down to the $5 minimum sale.
          </p>
        </details>
        <details>
          <summary>What does paid after work protect?</summary>
          <p>
            One thing: that the time was given. Your money is held until the slot has happened and
            released when it has. It is not a judgement about the work: we guarantee your money and
            nothing about the person.
          </p>
        </details>
        <details>
          <summary>Can anyone start a new tag?</summary>
          <p>
            Yes. The first $5 rank claim on a tag that does not exist creates its board. There is no
            registry and no approval.
          </p>
        </details>
      </div>

      <p class="blocks-more">
        <a class="chip" href="/sell">
          How selling works
        </a>{" "}
        <a class="chip" href="/docs/how-it-works">
          The mechanics, in full
        </a>{" "}
        <a class="chip" href="/tos">
          The terms
        </a>
      </p>
    </main>
  );
}
