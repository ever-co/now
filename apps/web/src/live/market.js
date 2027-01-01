// SPDX-License-Identifier: Apache-2.0
/**
 * The seller market client — the market page's half of "every page is live" (D64), plus the one
 * control that page owns: the bid form.
 *
 * Like the board's patcher, this is deliberately not a framework and not hydration. The server
 * rendered the page complete; this file writes new values into nodes that already exist, and it
 * drives one form. It ships as a plain minified file (`public/market.js`) with its own gzip
 * budget, enforced by `tools/build-market.mjs`.
 *
 * ## The patching rules (same law as the board patcher)
 *
 * - **Values patch in place.** Leader amount, minimum bid, close time, slot datetimes — each goes
 *   into the node that already reserves its space. Nothing is inserted, nothing reflows.
 * - **Structure never patches.** A mode change (slot won, auction lapsed or opened on a page not
 *   showing one) needs server markup. That becomes a *notice with a button*, never an automatic
 *   reload: an auto-reload eats the amount a buyer is mid-typing, and on this page the thing being
 *   typed is money.
 * - **Stale is labelled, never presented as current.** Stream down ⇒ "as of {time}", exactly the
 *   board's degradation.
 *
 * ## The money rule
 *
 * **Bids never ride the stream.** The form POSTs `/v1/sellers/{seller}/bids` over HTTPS; what
 * arrives on the stream afterwards is the committed consequence. Every submission attempt carries
 * a client-generated idempotency key, and the key's whole purpose is the failure case: when the
 * network gives no answer, the SAME key is reused on retry, so "retry" re-asks about the same bid
 * instead of placing a second one. A definitive server answer — won, leading, rejected, any
 * parsed 4xx — ends the attempt; only then does the next submission mint a new key.
 */
(() => {
  const root = document.querySelector("[data-market]");
  if (!root) return;

  // ── Formatting ─────────────────────────────────────────────────────────────
  // Digit math, never division: the integer stays an integer (same rule as the board patcher).
  // Non-USD renders as "12.34 EUR" — explicit beats a wrong symbol.
  const money = (minor, currency) => {
    const negative = minor < 0;
    let digits = String(Math.abs(minor));
    while (digits.length < 3) digits = "0" + digits;
    const whole = digits.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
    const amount = whole + "." + digits.slice(-2);
    if (currency === "USD") return (negative ? "-$" : "$") + amount;
    return (negative ? "-" : "") + amount + " " + currency;
  };

  // RFC3339 → "YYYY-MM-DD HH:MM UTC" by slicing — the identical rule the server renderer uses, so
  // a patched value is indistinguishable from a rendered one. The API sends UTC.
  const stamp = (iso) =>
    /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(iso)
      ? iso.slice(0, 10) + " " + iso.slice(11, 16) + " UTC"
      : iso;
  const range = (start, end) =>
    start.slice(0, 10) === end.slice(0, 10)
      ? start.slice(0, 10) + " " + start.slice(11, 16) + "–" + end.slice(11, 16) + " UTC"
      : stamp(start).replace(" UTC", "") + " → " + stamp(end);

  // ── Patch primitives — write into what exists, insert nothing ──────────────
  const setMoney = (selector, minor, currency) => {
    const el = root.querySelector(selector);
    if (!el || typeof minor !== "number") return;
    el.setAttribute("data-minor", String(minor));
    el.textContent = money(minor, currency || el.getAttribute("data-currency") || "USD");
  };
  const setTime = (selector, iso) => {
    const el = root.querySelector(selector);
    if (!el || typeof iso !== "string") return;
    el.setAttribute("data-at", iso);
    el.textContent = stamp(iso);
  };
  const setSlot = (slot) => {
    const el = root.querySelector("[data-slot-range]");
    if (!el || !slot || typeof slot.start !== "string" || typeof slot.end !== "string") return;
    el.setAttribute("data-start", slot.start);
    el.setAttribute("data-end", slot.end);
    el.textContent = range(slot.start, slot.end);
  };

  // ── Staleness — the board's exact degradation ──────────────────────────────
  const markLive = () => {
    root.removeAttribute("data-stale-since");
    // A POSITIVE connected marker, not just the absence of the stale one: "not stale" is also
    // what a page looks like before the stream ever connected, and a test (or a human
    // debugging) needs to tell those apart — the worker-close e2e flaked on exactly that
    // ambiguity, rewinding the auction clock before the EventSource was listening.
    root.setAttribute("data-live-connected", "");
  };
  const markStale = () => {
    if (root.hasAttribute("data-stale-since")) return;
    const at = new Date();
    root.setAttribute("data-stale-since", at.toISOString());
    const note = document.createElement("p");
    note.className = "stale-note";
    note.setAttribute("role", "status");
    note.textContent =
      // UTC, 24-hour, like every other stamp on the site (D36). The stale note printed the
      // reader's local 12-hour clock ("as of 09:26 PM") on a page whose kicker, boards and
      // slot windows are all UTC — two clocks in one viewport, and the one that moved was
      // the one saying how old the numbers are.
      "Live updates paused, showing values as of " + at.toISOString().slice(11, 16) + " UTC";
    root.insertBefore(note, root.firstChild);
  };

  // ── The structural-change notice ───────────────────────────────────────────
  // A button, not an automatic reload: reloading under a buyer mid-typing eats a money amount.
  let refresh = null;
  const showRefresh = (text) => {
    if (refresh) {
      refresh.textContent = text + ": refresh to see it";
      return;
    }
    refresh = document.createElement("button");
    refresh.type = "button";
    refresh.className = "refresh-notice";
    refresh.textContent = text + ": refresh to see it";
    refresh.addEventListener("click", () => location.reload());
    root.insertBefore(refresh, root.firstChild);
  };

  // ── Patching ───────────────────────────────────────────────────────────────
  // The standard price is stated only while it is above what a buyer has to bid (spec 049 FR-004).
  const setMinimumBid = (minor, currency) => {
    setMoney("[data-min-bid]", minor, currency);
    const standard = root.querySelector("[data-standard-price]");
    if (!standard || typeof minor !== "number") return;
    standard.closest(".fact").hidden = Number(standard.getAttribute("data-minor")) <= minor;
  };
  const patch = (type, payload) => {
    if (type === "auction.bid_leading") {
      setMoney("[data-leader]", payload.amount_minor, payload.currency);
      if (typeof payload.minimum_next_bid_minor === "number") {
        setMinimumBid(payload.minimum_next_bid_minor, payload.currency);
        const form = root.querySelector("[data-bid-form]");
        if (form) form.setAttribute("data-min-minor", String(payload.minimum_next_bid_minor));
      }
      if (payload.scheduled_close) setTime("[data-close]", payload.scheduled_close);
      if (payload.slot) setSlot(payload.slot); // a soft-close extension slides the slot (D36)
      return true;
    }
    if (type === "auction.opened") {
      // On a page already showing an auction, the new numbers patch in. On a buy-now or paused
      // page the markup for an auction does not exist — structure comes from the server.
      if (root.getAttribute("data-mode") === "auction") {
        setMinimumBid(payload.minimum_next_bid_minor, payload.currency);
        if (payload.scheduled_close) setTime("[data-close]", payload.scheduled_close);
        if (payload.slot) setSlot(payload.slot);
      } else {
        showRefresh("A live auction just opened");
      }
      return true;
    }
    if (type === "time.slot_won") {
      // A trial is sold beside the page's own slot, which stays for sale: only the starts behind it
      // may have moved.
      const trial = payload?.sale_type === "trial";
      showRefresh(trial ? "Some of this seller's time was just taken" : "This slot was just sold");
      // A fixed price's printed starts may now be taken: no offer is bought at a start this page
      // no longer knows. A reload prints the next ones.
      root.setAttribute("data-offers-stale", "");
      // An offer still holding a key is left alone: its answer was lost, and a retry under the
      // same key re-asks about that purchase (perhaps this very sale), never buys again.
      for (const held of root.querySelectorAll("[data-purchase-form]:not([data-key-held])")) {
        const button = held.querySelector("[data-purchase-submit]");
        if (button) button.setAttribute("disabled", "");
      }
      return true;
    }
    if (type === "auction.lapsed") {
      showRefresh("This auction closed");
      return true;
    }
    return false;
  };

  // ── The buyer fee (D115) ───────────────────────────────────────────────────
  // The same integer rule as `src/money-input.ts::marginalFeeMinor` and `ever_now_core::FeeBand`:
  // the part of the price under the month's threshold at the Starter rate, the rest at Pro,
  // rounded up once. `basis` is what this buyer already bought this month: 0 (a new buyer, the
  // server's own figure) until a signed-in visitor's `GET /v1/my/fees` says otherwise. -1 when
  // the node carries no schedule, which leaves the server's figure alone.
  let basis = 0;
  let reprice = () => {};
  const feeOf = (node, minor) => {
    const starter = Number(node && node.getAttribute("data-fee-bps"));
    if (!(starter > 0)) return -1;
    const pro = Number(node.getAttribute("data-fee-pro-bps") || starter);
    const room = Math.max(Number(node.getAttribute("data-fee-threshold") || 0) - basis, 0);
    const low = Math.min(room, minor);
    const n = low * starter + (minor - low) * pro;
    return Number.isSafeInteger(n) ? Math.floor(n / 10000) + (n % 10000 > 0 ? 1 : 0) : -1;
  };
  const repriceFixed = () => {
    const fixed = root.querySelector("dd[data-charged][data-price-minor]");
    const price = fixed && Number(fixed.getAttribute("data-price-minor"));
    const fee = feeOf(fixed, price);
    if (fee < 0) return;
    fixed.setAttribute("data-minor", String(price + fee));
    fixed.textContent = money(price + fee, fixed.getAttribute("data-currency") || "USD");
  };
  if (root.hasAttribute("data-signed-in")) {
    fetch("/v1/my/fees", { credentials: "same-origin" })
      .then((r) => (r.ok ? r.json() : null))
      .then((mine) => {
        const v = mine && mine.buyer && mine.buyer.month_to_date_minor;
        if (!(v > 0)) return;
        basis = v;
        repriceFixed();
        reprice();
      })
      .catch(() => {});
  }

  // ULID-ish: a sortable millisecond-time prefix plus 16 random Crockford-base32 characters.
  // Uniqueness per attempt is what matters; lexicographic time-ordering is a debugging courtesy.
  // `getRandomValues`, not `randomUUID`: the latter exists only on HTTPS and localhost, and a
  // self-host reached over plain HTTP still has to buy.
  const ALPHABET = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
  const newKey = () => {
    let t = Date.now();
    let head = "";
    for (let i = 0; i < 10; i++) {
      head = ALPHABET[t % 32] + head;
      t = Math.floor(t / 32);
    }
    const bytes = new Uint8Array(16);
    crypto.getRandomValues(bytes);
    let tail = "";
    for (let i = 0; i < 16; i++) tail += ALPHABET[bytes[i] % 32];
    return head + tail;
  };

  // ── The bid form ───────────────────────────────────────────────────────────
  const form = root.querySelector("[data-bid-form]");
  let pendingKey = null;
  // The amount the unresolved attempt under `pendingKey` was sent with.
  let pendingMinor = null;
  if (form) {
    const button = form.querySelector("[data-bid-submit]");
    const status = form.querySelector("[data-bid-status]");
    const input = form.querySelector("[name=amount]");
    // The button ships disabled and is enabled here: a form that cannot attach its idempotency
    // key must not be submittable at all.
    if (button) button.removeAttribute("disabled");

    const say = (text) => {
      if (status) status.textContent = text;
    };

    /**
     * What a bidder is told when the API refuses without an outcome in the body.
     *
     * This branch does not print the status code and nothing else — "Bid not accepted (status
     * 401)." — on the highest-stakes form in the product. 401 is not an exotic case here: a
     * signed-out visitor gets the bid form like anybody else, and since login is mandatory for
     * every money action that IS what their first bid returns. A number alone tells them nothing.
     *
     * These four are the statuses the bid route can actually answer with (`crates/api/src/
     * market.rs`): 401 with no or an expired credential, 404 for a seller who is not listed, 422
     * for an amount, currency or key the server would not parse, and 409 for everything the money
     * path itself refuses. There is deliberately no 5xx arm: a 5xx is thrown a few lines above
     * and handled by the catch, because it is not an answer about the bid at all — the server may
     * have taken it. A branch here for 500 would be one that can never run.
     *
     * Every one says the same two things, because they are the two a bidder needs and the status
     * code says neither: whether money moved, and what to do next. The number stays in the
     * sentence for the ones where there is nothing better to say — it makes a support
     * conversation shorter, and hiding it helps nobody.
     */
    const refusal = (status) => {
      if (status === 401)
        return (
          "You need to be signed in to bid. Nothing has been charged. Sign in and place the " +
          "bid again."
        );
      if (status === 404) return "This seller is not selling right now. Nothing has been charged.";
      if (status === 422)
        return (
          "That amount was not accepted. Check the figure and bid again. Nothing has been " +
          "charged."
        );
      return (
        "That bid was not accepted (error " +
        status +
        "). Nothing has been charged. Reload the page and try again, and tell us if it keeps " +
        "happening."
      );
    };

    // A per-browser guest identity, until auth lands. Without it every anonymous bid shares one
    // empty bidder string and their holds collapse into a single ledger account. Kept in
    // localStorage so a retry, a refresh and an outbid-release all name the same buyer; a fresh
    // value per page load would strand the release. The API refuses an empty bidder outright.
    const guestId = () => {
      try {
        const stored = localStorage.getItem("ever-now-guest");
        if (stored) return stored;
        const minted = `guest-${newKey().toLowerCase()}`;
        localStorage.setItem("ever-now-guest", minted);
        return minted;
      } catch (_) {
        return `guest-${newKey().toLowerCase()}`;
      }
    };

    // "25" / "25.5" / "25.50" → minor units, by integer math. Anything else is refused here as a
    // courtesy; the server is the validator.
    const minorFrom = (text) => {
      const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(text.trim());
      if (!match) return null;
      return (
        parseInt(match[1], 10) * 100 + (match[2] ? parseInt((match[2] + "0").slice(0, 2), 10) : 0)
      );
    };

    let inFlight = false;
    const done = () => {
      inFlight = false;
      if (button) button.removeAttribute("disabled");
    };

    // The one-tap rebid. The dashboard's bids panel links here carrying the
    // amount the API said would retake the lead, so a displaced bidder arrives with the figure
    // already in the field and one control left to press.
    //
    // It is a SUGGESTION, not an instruction: it fills the input and nothing else. Nothing is
    // submitted, no money moves, and the same validation below still runs on it — a link is a
    // thing a stranger can send, and the only safe reading of one is "somebody typed this".
    // Shapes that the form would refuse are dropped rather than shown, exactly as `claimPrefill`
    // treats the claim lane's `?amount=`.
    if (input) {
      const suggested = new URLSearchParams(location.search).get("bid");
      if (suggested && /^\d{1,9}(\.\d{1,2})?$/.test(suggested)) {
        input.value = suggested;
        input.focus();
      }
    }

    // ── The total, following the amount box ──────────────────────────────────
    //
    // The panel disclosed the buyer fee as a percentage and showed the buyer no number until AFTER
    // they pressed Place bid — while the idle lane, rendered by the same component, printed
    // "Price $20.00 · You'll be charged $21.00" before the click. The server rendered the total
    // for the MINIMUM bid into this node; this keeps it true for whatever gets typed.
    //
    // The rounding rule is D72 §2.6's round-up in exact integer arithmetic, mirrored from
    // `src/money-input.ts::buyerFeeMinor` — necessarily, because this file is a plain script with
    // no module system and a gzipped budget. `market-view.test.ts` pins the pair against the
    // API's own `charged_minor`, which is the only thing that stops them drifting.
    //
    // `Math.ceil(minor * bps / 10000)` is the version that looks right and is not: the quotient
    // can land a hair under a whole number in IEEE 754 and the ceiling then gives the cent BELOW
    // what the server charges. Quotient plus "was there a remainder" keeps every step an integer.
    const preview = form.querySelector("[data-charge-preview]");
    const chargedOut = preview && preview.querySelector("[data-charged]");
    const showCharge = () => {
      if (!chargedOut || !input || !(feeOf(preview, 100) >= 0)) return;
      const currency = form.getAttribute("data-currency") || "USD";
      const minor = minorFrom(input.value);
      // Mid-keystroke is not an amount. The previous total stays put rather than being replaced by
      // a dash: a buyer who has just deleted a digit has not asked a new question yet, and the
      // number they are working from should not flicker out from under them.
      if (minor === null || minor <= 0) return;
      const fee = feeOf(preview, minor);
      if (fee < 0) return;
      chargedOut.setAttribute("data-minor", String(minor + fee));
      chargedOut.textContent = money(minor + fee, currency);
    };
    reprice = showCharge;
    if (input && preview) {
      input.addEventListener("input", showCharge);
      // Once at start-up too: the one-tap rebid ABOVE fills the box from `?bid=`, and a total
      // still showing the minimum beside a pre-filled higher amount is the exact defect this
      // whole control exists to remove.
      showCharge();
    }

    form.addEventListener("submit", (event) => {
      event.preventDefault();
      if (inFlight) return;

      const currency = form.getAttribute("data-currency") || "USD";
      const minor = minorFrom(input ? input.value : "");
      if (minor === null || minor <= 0) {
        say("Enter an amount like 25 or 25.50.");
        return;
      }
      // The minimum is a courtesy for a NEW bid, never a verdict on one already sent. Re-asking
      // about an unanswered attempt — same key, same amount — is not a bid below the market: when
      // that attempt reached the server it is very likely what raised the minimum, the live feed
      // having patched in the page's own lead before the retry. Refusing it here would strand the
      // buyer on "we don't know" with the one safe action blocked.
      const minimum = Number(form.getAttribute("data-min-minor")) || 0;
      const retry = pendingKey !== null && minor === pendingMinor;
      if (minor < minimum && !retry) {
        say("The minimum here is " + money(minimum, currency) + ".");
        return;
      }

      // ── Element mode: the bid is paid for, not posted ──────────────────────
      // Under a real rail this form's POST would book a hold with no payment behind it, and the
      // API answers 402. So the form's job ends here: it hands the amount to the checkout client,
      // which puts Stripe's card box in front of the buyer. The idempotency key deliberately does
      // NOT come from this file — the checkout owns one key for one prepared payment, and two
      // owners of one key lifecycle is how a buyer ends up authorised twice.
      if (form.getAttribute("data-checkout-mode") === "element") {
        if (!window.__everNowCheckout) {
          say(
            "The payment sheet did not load. Reload the page and try again. Nothing has been charged.",
          );
          return;
        }
        window.__everNowCheckout.start({
          kind: "bid",
          seller: form.getAttribute("data-seller") || "",
          amount_minor: minor,
          currency: currency,
        });
        return;
      }

      // One attempt, one key — and an unanswered attempt is still the SAME attempt. After a network
      // failure the retry of that attempt (the same amount) re-sends the identical key, so the
      // server can answer "that bid" instead of taking a second one. That is the entire point of
      // the key. A CHANGED amount is a different bid and gets a key of its own: the old key re-sent
      // with a new amount is a key spent on a different bid, which the server refuses (409).
      const key = retry ? pendingKey : newKey();
      pendingKey = key;
      pendingMinor = minor;
      inFlight = true;
      if (button) button.setAttribute("disabled", "");

      fetch("/v1/sellers/" + encodeURIComponent(form.getAttribute("data-seller") || "") + "/bids", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          bidder: form.getAttribute("data-bidder") || guestId(),
          amount_minor: minor,
          currency: currency,
          idempotency_key: key,
        }),
      })
        .then(async (response) => {
          // A 5xx is not an answer about the bid — the server may or may not have taken it.
          // Treated exactly like no response at all: the attempt stays open, the key survives.
          if (response.status >= 500) throw new Error("upstream " + response.status);
          let body = null;
          try {
            body = await response.json();
          } catch (_) {
            body = null;
          }
          // Anything below here is a definitive answer: the attempt is over, the next submit is
          // a new attempt with a new key.
          pendingKey = null;
          if (body && body.outcome === "won") {
            // D36 all the way to the receipt: the confirmation carries the exact datetimes.
            if (body.slot) setSlot(body.slot);
            say(
              "You won this slot" +
                (body.slot ? ": " + range(body.slot.start, body.slot.end) : "") +
                ". Charged " +
                money(body.charged_minor, currency) +
                ".",
            );
          } else if (body && body.outcome === "leading") {
            setMoney("[data-leader]", minor, currency);
            say(
              "You lead with " +
                money(body.charged_minor, currency) +
                " committed. Closes " +
                stamp(body.scheduled_close) +
                ", no later than " +
                stamp(body.hard_cap) +
                ".",
            );
          } else if (body && body.outcome === "rejected") {
            // The engine's reasons are written for a bidder and read as sentences — "the seller is
            // not selling right now", "the auction has closed". So the reason IS the copy when
            // there is one. When there is not, "Bid not accepted: rejected." would tell a reader
            // the word they just read and nothing else; what they need is that no money moved and
            // what to do next.
            say(
              body.reason
                ? "Bid not accepted: " + body.reason + "."
                : "That bid was not accepted, and nothing has been charged. The market may have " +
                    "moved since this page loaded. Reload to see where it stands.",
            );
          } else if (response.status === 402) {
            // The lane closed under a page that was rendered while it was open — a deployment
            // moved to checkout payments between this page load and this click. Nothing was
            // taken (402 refuses before reading the body), and a reload renders the card sheet.
            say(
              "Bids on this deployment are paid for with a card here on the page. Reload and bid " +
                "again. Nothing has been charged.",
            );
          } else {
            say(refusal(response.status));
          }
          done();
        })
        .catch(() => {
          say(
            "We don't know whether that bid went through. Check your bids before retrying. " +
              "Retrying here is safe: it re-asks about the same bid, it does not place a second one.",
          );
          done();
        });
    });
  }

  // ── Fixed-price offers (spec 037) ──────────────────────────────────────────
  // One form per offer: through the payment sheet when the page has one, else the direct purchase
  // route under a retry-safe key, bounded by the total this page showed (`max_total_minor`): a
  // price raised since the page loaded is refused, never charged.
  for (const offerForm of root.querySelectorAll("[data-purchase-form]")) {
    const submit = offerForm.querySelector("[data-purchase-submit]");
    const note = offerForm.querySelector("[data-purchase-status]");
    const tell = (text) => {
      if (note) note.textContent = text;
    };
    let key = null;
    // A held key is always retryable; a fresh purchase waits for a page whose starts are current.
    const ready = () =>
      submit &&
      (key !== null || !root.hasAttribute("data-offers-stale")) &&
      submit.removeAttribute("disabled");
    const hold = (value) => {
      key = value;
      if (key) offerForm.setAttribute("data-key-held", "");
      else offerForm.removeAttribute("data-key-held");
    };
    ready();
    offerForm.addEventListener("submit", (event) => {
      event.preventDefault();
      if (submit && submit.hasAttribute("disabled")) return;
      const seller = offerForm.getAttribute("data-seller") || "";
      const offer = offerForm.getAttribute("data-offer") || "";
      const currency = offerForm.getAttribute("data-currency") || "USD";
      if (offerForm.getAttribute("data-checkout-mode") === "element") {
        if (window.__everNowCheckout)
          window.__everNowCheckout.start({ kind: "purchase", seller, offer, currency });
        else
          tell(
            "The payment sheet did not load. Reload the page and try again. Nothing has been charged.",
          );
        return;
      }
      hold(key || newKey());
      if (submit) submit.setAttribute("disabled", "");
      fetch("/v1/sellers/" + encodeURIComponent(seller) + "/purchases", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          offer,
          idempotency_key: key,
          max_total_minor: Number(offerForm.getAttribute("data-total-minor")) || undefined,
        }),
      })
        .then(async (response) => {
          if (response.status >= 500) throw new Error("upstream " + response.status);
          const text = await response.text();
          let body = null;
          try {
            body = JSON.parse(text);
          } catch (_) {}
          if (body && body.outcome === "won") {
            // Bought: the button stays disabled, so a second press cannot be a second purchase.
            tell(
              "You took this offer" +
                (body.slot ? ": " + range(body.slot.start, body.slot.end) : "") +
                ". Charged " +
                money(body.charged_minor, currency) +
                ".",
            );
            return;
          }
          // Any answer that is not a sale spends the key: the next press is a new request.
          hold(null);
          tell(
            response.status === 401
              ? "You need to be signed in to buy. Nothing has been charged. Sign in and take the offer again."
              : response.status === 402
                ? "Purchases on this deployment are paid for with a card here on the page. Reload " +
                  "and take the offer again. Nothing has been charged."
                : text.indexOf("price_changed") === 0
                  ? "The price changed since this page loaded. Nothing was bought. Reload to see " +
                    "the new price."
                  : body && body.reason
                    ? "Not bought: " + body.reason + ". Nothing has been charged."
                    : "That purchase was not accepted (error " +
                      response.status +
                      "). Nothing has been charged. Reload the page and try again.",
          );
          ready();
        })
        .catch(() => {
          tell(
            "We don't know whether that purchase went through. Retrying here is safe: it re-asks " +
              "about the same purchase, it does not buy twice.",
          );
          ready();
        });
    });
  }

  // ── Connection ─────────────────────────────────────────────────────────────
  // Money never rides this stream; everything on it is the committed consequence of money that
  // moved over HTTPS.
  const topics = root.getAttribute("data-live-topics");
  if (topics && typeof EventSource !== "undefined") {
    const source = new EventSource("/rt/sse?topics=" + encodeURIComponent(topics));
    source.addEventListener("open", markLive);
    for (const type of [
      "auction.bid_leading",
      "auction.opened",
      "time.slot_won",
      "auction.lapsed",
    ]) {
      source.addEventListener(type, (message) => {
        try {
          patch(type, JSON.parse(message.data));
          markLive();
        } catch (_) {
          /* A malformed frame is dropped, never rendered. */
        }
      });
    }
    // The board reloads on resync; this page must not — a reload eats a bid mid-typing. The page
    // is labelled stale and the reload is offered, not performed.
    source.addEventListener("sys.resync", () => {
      markStale();
      showRefresh("The live feed fell behind");
    });
    source.addEventListener("error", markStale);
    // The server cannot vouch for this stream yet: labelled, and nothing reloads.
    source.addEventListener("sys.stale", markStale);
  }

  // Exposed for tests, which drive real DOM through the real code path. Nothing in the app reads
  // this.
  window.__everNowMarket = {
    patch: patch,
    formatMoney: money,
    stamp: stamp,
    range: range,
    isStale: () => root.hasAttribute("data-stale-since"),
    pendingKey: () => pendingKey,
  };
})();
