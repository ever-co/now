// SPDX-License-Identifier: Apache-2.0
/**
 * The checkout surface — fixture-free markup in, one payment block out.
 *
 * A string renderer rather than Solid components, for the same two reasons `market/view.ts` is
 * one, and here they are load-bearing rather than merely convenient:
 *
 *  1. **Every payment page is runtime-free** (`routes-runtime.ts`). That is not an optimisation
 *     here — it is what lets the Content-Security-Policy on these four pages be written without
 *     `'unsafe-inline'` or a nonce (design §10.4). A framework that emits inline bootstrap
 *     scripts would force one of the two, and both weaken exactly the header that is standing
 *     between a payment page and an injected script.
 *  2. **One markup truth.** The bid sheet embeds this block through `renderMarket`, and `/claim`,
 *     `/activate` and `/pay/return` embed it directly. `live/checkout.js` addresses all four by
 *     the same `data-` selectors, so a renamed hook breaks one test rather than three pages.
 *
 * ## What this file may and may not say
 *
 * **It states no money fact and no legal disclosure of its own.** Every figure and every
 * disclosure sentence is authored by the API (`crates/checkout/src/disclosures.rs`) and written
 * into these nodes verbatim by the script, because copy that exists in two places drifts and this
 * copy is what a buyer is told before they are charged (D79, D86, D89, D93). What lives here is
 * furniture: labels, the empty nodes those strings land in, and the honest no-JavaScript note.
 *
 * Everything interpolated is escaped, including values that came from our own API — "the API is
 * trusted" is the assumption an escaping bug hides behind.
 */

import { type Market, tagBoardHref } from "../board-format";
import { esc } from "../market/view";
import { siteHost } from "../site-origin";

/** What is being paid for. The API's `kind`, verbatim — this is sent back to it. */
/** `purchase`: one offer of a fixed-price listing (spec 037), at the quote frozen when it is prepared. */
/** `trial`: the fee of an approved trial application (spec 040). */
export type CheckoutKind = "bid" | "claim" | "activation" | "purchase" | "trial";

/** How this deployment takes payment, as `GET /v1/checkout/terms` reports it. */
export type CheckoutMode = "element" | "direct";

/** What a payment block needs in order to render before anything has been prepared. */
export type CheckoutPanel = {
  /** What is being bought. */
  readonly kind: CheckoutKind;
  /** The Terms version this page is displaying — echoed back with the payment. */
  readonly tos: string;
  /** The Privacy Policy version, same contract. */
  readonly privacy: string;
  /**
   * Whether a session stands behind this request.
   *
   * Decides the email field, and it is the ONE thing on this page that changes who the money
   * belongs to: signed out, the address typed here is the account the webhook mints
   * (payment creates the account). Signed in, the session's address wins and the
   * field is not rendered at all, so a buyer cannot pay onto an address they are not signed in as.
   */
  readonly signedIn: boolean;
  /**
   * Start hidden, to be opened by the control that owns it.
   *
   * True on the seller market, where the block is the bid sheet and appears when "Place bid" is
   * pressed. False on `/claim` and `/activate`, which exist only to take a payment.
   */
  readonly hidden: boolean;
  /**
   * Where to send the buyer once the purchase is BOOKED — the thing they just bought.
   *
   * "Rank claimed." was the end of the road: the buyer paid and was left on the payment block,
   * with no way to the rank except finding it themselves. The destination is decided by the
   * surface that knows what was bought (`/claim` knows its tag), never by this module and never
   * by the browser, and it is only ever followed on a `booked` state the SERVER reported.
   * Omitted on surfaces where the buyer is already looking at the thing.
   */
  readonly doneUrl?: string;
};

/** The heading each surface gives its payment block. */
const TITLE: Record<CheckoutKind, string> = {
  bid: "Pay for this time",
  claim: "Pay for this rank",
  activation: "Activate your account",
  purchase: "Pay for this offer",
  trial: "Pay the trial fee",
};

/**
 * What the email address is for, said before it is typed.
 *
 * Three true things in one line, because all three are consequences of typing it: the receipt,
 * the sign-in link, and — the one a buyer would not otherwise expect — that this is the address
 * their Ever Now account is created under.
 */
const EMAIL_HINT =
  "Your receipt and your sign-in link go here. Paying creates your Ever Now account under this address.";

/**
 * The block every payment surface shares.
 *
 * Ordering is fixed and load-bearing, and it is the order the rulings require rather than the
 * order that reads best: what it costs (figures), what you are agreeing to (disclosures), the
 * card, the acceptance, the button. A buyer must not be able to reach the pay control without
 * having passed the disclosures in document order.
 */
export function renderCheckout(panel: CheckoutPanel): string {
  return `
  <section class="checkout" data-checkout="element" data-checkout-kind="${esc(panel.kind)}"
    data-checkout-tos="${esc(panel.tos)}" data-checkout-privacy="${esc(panel.privacy)}"${
      panel.signedIn ? " data-checkout-signed-in" : ""
    }${panel.doneUrl ? ` data-checkout-done-url="${esc(panel.doneUrl)}"` : ""}${
      panel.hidden ? " hidden" : ""
    }
    aria-labelledby="checkout-title">
    <h2 class="checkout-title" id="checkout-title">${esc(TITLE[panel.kind])}</h2>

    <p class="checkout-mode" data-checkout-mode role="note" hidden></p>
${panel.signedIn ? "" : emailField()}
    <div class="checkout-payment" data-checkout-payment hidden>
      <!--
        A purchase's frozen quote: list price, hours, discount and when the time starts, filled by
        the script from the server's quote and hidden for every other kind. The start is shown
        before the card fields, as every purchase control shows it first.
      -->
      <dl class="checkout-figures checkout-quote" data-checkout-quote hidden></dl>
      <p class="checkout-block-note fineprint" data-checkout-block-note hidden></p>
      <dl class="checkout-figures">
        <div class="checkout-figure"><dt>Amount</dt>
          <dd class="checkout-amount" data-checkout-amount></dd></div>
        <div class="checkout-figure"><dt>Ever Now's buyer fee</dt>
          <dd class="checkout-amount" data-checkout-fee></dd></div>
        <div class="checkout-figure checkout-total"><dt>Charged to your card</dt>
          <dd class="checkout-amount" data-checkout-charged></dd></div>
      </dl>

      <!--
        Server-authored, every line of it. The script writes these as text nodes, never as markup:
        they are the sentences a buyer is shown before being charged, and the one thing worse than
        drifting copy is copy that can carry a tag.
      -->
      <ul class="checkout-disclosures" data-checkout-disclosures></ul>

      <!--
        The link D35 §C ends on. It is furniture, not copy: the sentence it belongs to arrives in
        the list above from the API, as a text node, and a text node cannot carry an anchor. The
        page owns the destination because the page owns its own routes.
      -->
      <p class="checkout-guarantees">
        <a href="/docs/how-it-works#paid-after-work">What we do and don't guarantee →</a>
      </p>

      <!-- Stripe's iframe lands here. Nothing else may be written into it. -->
      <div class="checkout-element" data-payment-element></div>

      <label class="checkout-accept">
        <input type="checkbox" data-checkout-accept />
        <span>I agree to the <a href="/tos">Terms of Service</a> and the
          <a href="/privacy">Privacy Policy</a>.</span>
      </label>

      <button type="button" class="checkout-pay" data-checkout-pay disabled>
        Pay <span data-checkout-pay-amount></span>
      </button>
    </div>

    <p class="checkout-status" data-checkout-status role="status"></p>
    <!--
      The way back to the seller's own site, for a buyer who was sent here from it. It
      ships empty and hidden: the script sets the address and the name from what the API reports
      for THIS checkout, as text, so nothing here is built from the page's own address.
    -->
    <p class="checkout-back" hidden data-checkout-back-wrap>
      <a href="" rel="noopener" data-checkout-back></a>
    </p>

    <!--
      D83's explicit recovery trigger. A real button rather than a link, because it POSTs: it
      cancels the payment this page prepared and replaces it with one on Stripe's own page. Hidden
      until there is a checkout to move.
    -->
    <p class="checkout-fallback">
      <button type="button" class="checkout-hosted" data-checkout-hosted hidden>
        Having trouble? Pay on Stripe's page
      </button>
    </p>

    <noscript><p class="checkout-noscript">Paying needs JavaScript. The card fields are Stripe's
    own, running in your browser so your card number never reaches Ever Now. There is no version of
    that which works without a script.</p></noscript>
  </section>`;
}

/** The address the account is minted under, shown only when nobody is signed in. */
function emailField(): string {
  return `
    <label class="checkout-field" data-checkout-email-field>
      <span class="checkout-label">Email</span>
      <input class="checkout-input" type="email" name="email" data-checkout-email
        autocomplete="email" inputmode="email" autocapitalize="off" spellcheck="false" />
      <span class="checkout-hint">${esc(EMAIL_HINT)}</span>
    </label>`;
}

/**
 * The direct-mode stand-in: this deployment does not take card payments here.
 *
 * Rendered instead of the payment block — never beside it — so there is exactly one purchase
 * control on any page, and it is the one that works. `where` is the surface that does work,
 * because a dead end with no way forward is the error surface this product does not ship.
 */
export function renderNoCheckout(where: { readonly href: string; readonly label: string }): string {
  // "This deployment does not take card payments on this page" — a true sentence about our
  // infrastructure, shown to somebody who came here to pay for something. A visitor has no idea
  // what a deployment is and no way to get a different one; what they need is the way forward,
  // which is the link below. So the note says what they can do and the link is the answer.
  return `
  <section class="checkout checkout-direct" data-checkout="direct">
    <p class="checkout-status" data-checkout-status role="status">Cards are not accepted on this
      page yet. You can still do this: the link below is the way.</p>
    <p><a href="${esc(where.href)}">${esc(where.label)}</a></p>
  </section>`;
}

/** The tag shape the claim lane accepts, restated here so a prefill cannot fill an invalid field. */
const TAG_SHAPE = /^[a-z0-9][a-z0-9-]{0,63}$/;

/**
 * The handle shape's `pattern` attribute, as a STRING rather than a regex literal's `.source`.
 *
 * The hyphen is escaped (`\-`). This value is emitted verbatim into the field's HTML `pattern`,
 * which the browser compiles with the `v` (unicodeSets) flag — and there a BARE `-` inside a
 * character class is a syntax error wherever it sits, leading or trailing (`v` treats `-` as a set
 * operator, unlike the laxer default mode this file's other regexes run under). An unescaped
 * trailing hyphen made `/claim` throw `… is not a valid regular expression` at load and left the
 * field unvalidated.
 *
 * It is a plain string, not `SOME_REGEX.source`, on purpose: the lint that keeps regex literals
 * tidy strips a "useless" `\-` back to `-` (harmless in a default-mode literal, fatal once it is
 * handed to the browser's `v` compiler), so the escaped form only survives outside a literal. The
 * server (`is_claimable_handle`, crates/core/src/handle.rs) stays the authority regardless — the
 * `pattern` is a courtesy to the browser, never the wall.
 */
const HANDLE_PATTERN = "[a-z][a-z0-9\\-]{2,29}";

/** What arrived in the query string, already narrowed to what the form would accept. */
export type ClaimPrefill = {
  readonly tag: string;
  readonly amount: string;
  /** The board the rank is bought on — any of the three (D54, D118); Humans when unnamed. */
  readonly market: Market;
};

/**
 * A prefill is a suggestion somebody is about to pay on, so it may only ever hold something the
 * form would accept — a mangled shared link costs a keystroke, never an error page.
 *
 * The amount is deliberately allowed through as free text: it meets the same parser a typed one
 * does, and refusing it here would silently drop a number the visitor can see in their own URL.
 */
export function claimPrefill(query: Record<string, string | string[] | undefined>): ClaimPrefill {
  const one = (key: string) => {
    const value = query[key];
    return typeof value === "string" ? value.trim() : "";
  };
  const tag = one("tag").toLowerCase();
  const market = one("market");
  return {
    tag: TAG_SHAPE.test(tag) ? tag : "",
    amount: /^\d{1,9}(\.\d{1,2})?$/.test(one("amount")) ? one("amount") : "",
    market: market === "agent" || market === "team" ? market : "human",
  };
}

/**
 * Where a paid claim lands: the board the rank was bought on — the tag's board in the prefill's
 * market, because the bare tag URL is the Humans board and a team that paid for the Teams board of
 * rust would otherwise land on the one board of rust it is not on (spec 032). Only meaningful with
 * a tag; the page omits the hand-off when it has none.
 */
export function claimDoneUrl(prefill: ClaimPrefill): string {
  return tagBoardHref(prefill.tag, prefill.market);
}

/**
 * The claim entry form plus its payment block.
 *
 * The amount is `inputmode="decimal"` on a text input, never `type="number"` — a spinner rounds,
 * localises the separator and silently discards what it cannot parse, which are three ways to
 * lose a digit of somebody's money (the same reasoning as the home widget's field).
 *
 * `needsHandle` is deliberately its own argument rather than `!panel.signedIn`, because the two
 * questions come apart in a case that is easy to miss and expensive to get wrong: an account that
 * is signed in but has **never claimed a handle**. Rank belongs to a seller, so that claim is
 * refused at the quote (`claim_handle`, crates/checkout/src/prepare.rs) — and deriving this flag
 * from the session would render a page that cannot succeed while showing no field to fix it.
 * Conversely, showing an email box to somebody already signed in would suggest they get to choose
 * which account the money lands on, which they do not: the session's address wins.
 */
export function renderClaimCheckout(
  prefill: ClaimPrefill,
  panel: CheckoutPanel,
  needsHandle: boolean,
): string {
  return `
  <form class="checkout-entry" data-checkout-form>
    <label class="checkout-field">
      <span class="checkout-label">Tag</span>
      <input class="checkout-input" type="text" name="tag" data-checkout-tag required
        autocomplete="off" placeholder="e.g. rust" value="${esc(prefill.tag)}" />
    </label>
    <label class="checkout-field">
      <span class="checkout-label">Amount (USD)</span>
      <input class="checkout-input" type="text" name="amount" data-checkout-amount-input required
        inputmode="decimal" autocomplete="off" placeholder="e.g. 25" value="${esc(prefill.amount)}" />
    </label>
    <label class="checkout-field">
      <span class="checkout-label">Board</span>
      <select class="checkout-input" name="market" data-checkout-market>
        <option value="human"${prefill.market === "human" ? " selected" : ""}>Human</option>
        <option value="agent"${prefill.market === "agent" ? " selected" : ""}>Agent</option>
        <option value="team"${prefill.market === "team" ? " selected" : ""}>Team</option>
      </select>
    </label>
${needsHandle ? handleField() : ""}
    <button type="submit" class="checkout-continue" data-checkout-continue>Continue to payment</button>
  </form>
${renderCheckout(panel)}`;
}

/** The seller the rank is bought for, when the buyer is not signed in as one yet. */
function handleField(): string {
  return `
    <label class="checkout-field">
      <span class="checkout-label">Your handle</span>
      <input class="checkout-input" type="text" name="handle" data-checkout-handle required
        autocomplete="off" pattern="${HANDLE_PATTERN}" placeholder="e.g. maria" />
      <span class="checkout-hint">Rank belongs to a seller, so a claim needs a handle. This one
        becomes yours at ${esc(siteHost())}/@&lt;handle&gt; when the payment goes through.</span>
    </label>`;
}

/**
 * The activation entry (D93): one price, set by the API, and one button.
 *
 * No amount field, deliberately. The activation SKU is a fixed platform charge and a page that
 * let somebody type a number would be offering a purchase the API is going to refuse.
 */
export function renderActivationCheckout(panel: CheckoutPanel): string {
  return renderPricedCheckout(panel, "");
}

/** An approved trial's entry (spec 040 FR-011): the fee its approval froze, and one button. */
export function renderTrialCheckout(panel: CheckoutPanel, application: string): string {
  return renderPricedCheckout(panel, ` data-checkout-trial="${esc(application)}"`);
}

/** A checkout whose price is the API's, so its entry is a button with no amount to type. */
function renderPricedCheckout(panel: CheckoutPanel, attributes: string): string {
  return `
  <form class="checkout-entry" data-checkout-form${attributes}>
    <button type="submit" class="checkout-continue" data-checkout-continue>Continue to payment</button>
  </form>
${renderCheckout(panel)}`;
}

/**
 * `/pay/return` — the page a redirecting payment method comes back to.
 *
 * It carries no card fields, no figures and no form: **the browser's return is not authority**
 * (D83 §3). Everything here is written by the script from what `GET /v1/checkout/intents/{id}`
 * says, and that endpoint reads what the webhook wrote. The initial sentence is the honest state
 * of a page that has not asked yet.
 *
 * The `data-checkout-back` link, here and on the sheet above, is spec 043's way back to a seller's
 * own site (FR-008, FR-009): it ships empty and hidden, and `live/checkout.js` fills it from the
 * API's answer for the checkout, never from this page's address.
 */
export function renderReturn(): string {
  return `
  <section class="checkout checkout-return" data-checkout="element" data-checkout-return>
    <p class="checkout-status" data-checkout-status role="status">Checking your payment…</p>
    <p class="checkout-return-note" data-checkout-return-note></p>
    <!--
      The receipt, revealed only on a \`booked\` the SERVER reported. It ships as a real anchor with
      an empty href rather than being built as markup later: the script sets \`href\` and clears
      \`hidden\`, so nothing on this page is ever assembled from a string, and the route's CSP stays
      writable without 'unsafe-inline'.

      It exists because the checkout sheet promises it — "Your receipt and your sign-in link go
      here" — and until \`/receipts/{id}\` was built there was nothing to promise. The mail carrying
      the same link is the other half and is not built yet, so this is currently the only way a
      buyer reaches their own receipt.
    -->
    <p class="checkout-return-receipt" hidden data-checkout-receipt-wrap>
      <a href="" data-checkout-receipt>View and keep your receipt</a>
    </p>
    <!--
      The way back to the seller's own site, for a buyer who was sent here from it. It
      ships empty and hidden: the script sets the address and the name from what the API reports
      for THIS checkout, as text, so nothing here is built from the page's own address.
    -->
    <p class="checkout-back" hidden data-checkout-back-wrap>
      <a href="" rel="noopener" data-checkout-back></a>
    </p>
    <noscript><p class="checkout-noscript">This page checks your payment with a script. Without
    one it cannot tell you the outcome, but nothing is lost: the payment is settled by Stripe and
    our server between them, and you will get an email either way.</p></noscript>
  </section>`;
}
