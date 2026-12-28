// SPDX-License-Identifier: Apache-2.0
/**
 * The claim widget's live rank preview — the one control the home board owns.
 *
 * Doc 06 §8.1 block 3: "$120 puts you at #3 in *marketing* right now". The server renders the
 * entry-price quote into the HTML; this file keeps it following the amount box and the board
 * select as they change.
 *
 * ## Why this is a separate file from the patcher
 *
 * The patcher is about a stream; this is about a form. They answer to different budgets and only
 * one of them opens a connection — and this one must not, because a quote is a request/response
 * question ("what would $X buy right now?") that a broadcast channel cannot answer. Same shape as
 * `market.js`, which drives the bid form on the seller page for the same reason.
 *
 * ## The rules it inherits
 *
 * - **It writes into nodes that already exist.** Every value it changes was rendered by the
 *   server with its space reserved. Nothing is inserted; the layout-shift budget is zero.
 * - **It never shows an answer for a question nobody asked.** When the amount box holds something
 *   that is not a dollar amount, the rank reads "—" rather than the previous number: a stale
 *   answer beside a changed question is worse than no answer.
 * - **No money moves here.** A quote reserves nothing and needs no identity; the board can move
 *   between the quote and the claim, which is exactly why the claim itself is a separate,
 *   idempotent, authenticated act elsewhere.
 */
(() => {
  const widget = document.querySelector("[data-claim-widget]");
  if (!widget || typeof fetch === "undefined") return;

  const amountBox = widget.querySelector("[data-claim-amount]");
  const marketBox = widget.querySelector("[data-claim-market]");
  if (!amountBox) return;

  const find = (name) => widget.querySelector("[" + name + "]");
  const rankOut = find("data-quote-rank");
  const amountOut = find("data-quote-amount");
  const marketOut = find("data-quote-market");
  const sellersOut = find("data-quote-sellers");
  const topOut = find("data-quote-top");
  // The two halves of the quote line: the rank sentence, and the refusal that replaces it below
  // the floor. Both are in the server HTML; exactly one is shown, and only the AMOUNT inside the
  // refusal is written from here — the sentence around it is the server's, because the wording is
  // a fact about the deployment's minima and prose has no business in a 1 KB client budget.
  const quoteLine = find("data-quote-line");
  const refusalOut = find("data-quote-refusal");
  const refusalAmount = find("data-refusal-amount");

  // The two minima, from the server, as integers. `NaN` when the attribute is missing, which
  // `below()` reads as "no floor was stated" — a widget that invented one would refuse amounts
  // this deployment sells.
  const entryMinor = Number(widget.getAttribute("data-entry-minor"));
  const topUpMinor = Number(widget.getAttribute("data-top-up-minor"));

  /** How each market is named to a reader — the same three words the server renders (D54). */
  const MARKET_LABEL = { human: "Humans", agent: "Agents", team: "Teams" };

  // Digit math, never division — `70.35 * 100` is `7034.999…` in IEEE 754, and a cent lost at
  // this boundary is a cent nobody can explain later. The accepted shapes are exactly the
  // server-side parser's (`money-input.ts`): optional `$`, comma grouping, at most two decimals.
  const toMinor = (text) => {
    const cleaned = String(text).trim().replace(/^\$/, "").replace(/,/g, "");
    const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(cleaned);
    if (!match) return null;
    const cents = (match[2] || "") + "00";
    const minor = Number(match[1] + cents.slice(0, 2));
    return Number.isSafeInteger(minor) && minor > 0 ? minor : null;
  };

  // Minor units in, string out, by splitting digits — the patcher's rule, for the same reason.
  const money = (minor, cents) => {
    let digits = String(Math.abs(minor));
    while (digits.length < 3) digits = "0" + digits;
    const whole = digits.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    return "$" + whole + (cents ? "." + digits.slice(-2) : "");
  };

  // The board the select names, read through the label table: a value the table does not name is
  // the Humans board, the server's own fall-open stance. (The select only ever holds its three
  // options; the check costs nothing and keeps a renamed option from quoting a board that is not.)
  const market = () => (marketBox && MARKET_LABEL[marketBox.value] ? marketBox.value : "human");

  /**
   * The smallest amount this market will actually sell, or `null` when the server stated no floor.
   *
   * The LOWER of the two minima, deliberately. Which one applies depends on whether the typed
   * handle already holds a claim on that board today, and this control is anonymous — it has no
   * handle to check, which is the same reason it needs no identity and can be re-asked per
   * keystroke. Refusing at the lower of the two means the widget never refuses an amount the
   * product would in fact have taken; the sentence beside it names both numbers, so a reader is
   * told the rule rather than only the verdict.
   */
  const floor = () => {
    const both = [entryMinor, topUpMinor].filter((v) => Number.isFinite(v) && v > 0);
    return both.length ? Math.min.apply(null, both) : null;
  };

  /**
   * Shows the rank sentence or the refusal — never both, never neither.
   *
   * `hidden` rather than a style, because the server rendered the pair with the attribute and a
   * script that switched mechanism would leave one of them visible to anybody whose CSS had not
   * arrived yet. The rank line keeps its content up to date underneath: the rank is still the true
   * answer to "where would this stand", and what the refusal adds is that it cannot be bought.
   */
  const show = (refused) => {
    if (quoteLine) quoteLine.hidden = refused;
    if (refusalOut) refusalOut.hidden = !refused;
  };

  /** The quote the answer must still be about; a slower earlier reply is dropped, not rendered. */
  let asked = 0;

  const render = (quote) => {
    if (rankOut) {
      // The attribute AND the text, together: the server writes both, so a re-quote that moved
      // only the sentence would leave a machine reading the attribute a stale number.
      rankOut.setAttribute("data-rank-value", String(quote.rank));
      rankOut.textContent = "#" + quote.rank;
    }
    if (sellersOut) sellersOut.textContent = Number(quote.sellers).toLocaleString("en-US");
    // A leader of nothing is "—", not "$0.00": an empty board has no leader, and printing a zero
    // where there is no number is the same small lie the boards refuse to tell in their columns.
    if (topOut) topOut.textContent = quote.top_minor > 0 ? money(quote.top_minor, true) : "—";
  };

  const quote = () => {
    const minor = toMinor(amountBox.value);
    // The echoed amount follows the box immediately — it is the question, not the answer, and a
    // question the server has not seen yet is still the one the reader just typed.
    if (amountOut) amountOut.textContent = minor === null ? "—" : money(minor, false);
    if (marketOut) marketOut.textContent = MARKET_LABEL[market()];
    if (minor === null) {
      if (rankOut) rankOut.textContent = "—";
      // Not a dollar amount is not a refusal: the reader is mid-keystroke, and telling them their
      // half-typed number is under the minimum would be a verdict on a question nobody asked.
      show(false);
      return;
    }
    // The refusal is decided HERE, from the amount and the two floors the server stated — before
    // the round trip and independent of it. It is not the server's answer to this quote that is
    // wrong: `/v1/boards/preview` correctly reports where $4 would stand. What was wrong was the
    // page presenting that standing as something $4 could buy, when `POST /v1/checkout/intents`
    // refuses it with `422 the entry price for a daily board is $5.00` several screens later.
    //
    // Deciding it locally also means the verdict does not depend on the round trip landing: an
    // offline or refused preview leaves the previous rank on screen (see the `catch` below), and
    // it must not also leave an amount the market will not sell looking purchasable.
    const min = floor();
    const refused = min !== null && minor < min;
    show(refused);
    // To the CENT here, unlike the rank sentence above it. The board rounds to whole units
    // because a rank column is read as "bigger than the row below"; a refusal is a receipt for
    // what somebody just typed, and rounding it moves the number. Typing 4.99 rendered "$4 is
    // under the $5 minimum", which overstates the gap by 99c and reads as though the box had
    // been misread — the same small lie the activity feed refuses to tell about a price.
    if (refused && refusalAmount) refusalAmount.textContent = money(minor, true);
    const mine = ++asked;
    fetch("/v1/boards/preview?market=" + market() + "&amount_minor=" + minor, {
      headers: { accept: "application/json" },
    })
      .then((response) => (response.ok ? response.json() : null))
      .then((body) => {
        // Out of order or refused: leave what is on screen rather than render an answer to a
        // question that has already changed.
        if (body && mine === asked) render(body);
      })
      .catch(() => {
        /* Offline is not a state this control has anything true to say about. */
      });
  };

  // Debounced, because this fires per keystroke and the answer is a database count. 250 ms is
  // below the ~400 ms at which a person reads a control as laggy and far above a fast typist's
  // inter-key gap, so a five-character amount costs one request rather than five.
  let timer = 0;
  const soon = () => {
    clearTimeout(timer);
    timer = setTimeout(quote, 250);
  };

  amountBox.addEventListener("input", soon);
  if (marketBox) marketBox.addEventListener("change", quote);

  // Exposed for tests, which drive the real control through the real code path.
  window.__everNowClaimQuote = { quote: quote, toMinor: toMinor, money: money, floor: floor };
})();
