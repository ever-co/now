// SPDX-License-Identifier: Apache-2.0
/**
 * The checkout client — the browser half of D83's payment flow.
 *
 * Ships as a plain minified file (`public/checkout.js`) with its own gzip budget, enforced by
 * `tools/build-checkout.mjs`. It is loaded `defer` on exactly five pages (the seller market, the
 * claim page, the activation page, `/pay/trial` and `/pay/return`) and nowhere else — Stripe's own script is
 * loaded later still, on the first `start()`, so a visitor who never opens a payment sheet
 * downloads neither.
 *
 * ## The three rules this file is written to obey
 *
 * 1. **The browser never states a money fact.** Nothing here decides that a payment happened.
 *    `confirmPayment` succeeding means Stripe accepted a card, not that a bid exists — the
 *    account and the booking are minted by a verified webhook (D83 §3), and this file learns
 *    about them by polling `GET /v1/checkout/intents/{id}`, which reads what the webhook wrote.
 *    So the success callback says "authorised — placing your bid", never "bid placed".
 * 2. **One PaymentIntent per checkout.** Every unanswered attempt keeps its idempotency key, so a
 *    retry re-asks about the same payment instead of starting a second one. A key is retired only
 *    by a definitive answer, and a changed amount is a different purchase — a new key, deliberately.
 * 3. **All copy about money and law comes from the server.** The fee figures and every disclosure
 *    sentence (D79's refusal window, D86's contact reveal, D89's block, D93's non-refundable line)
 *    are written by the API and rendered here verbatim, as text. This file authors only the
 *    sentences about what the *page* is doing, and those are written to be honest about not
 *    knowing: "we don't know whether…" is a state this flow really has, so it is a state it says.
 *
 * ## The hosted fallback (D83 §2)
 *
 * Stripe Checkout cannot be pointed at an existing PaymentIntent, so the fallback is a
 * replacement under one checkout row: the server voids this page's intent and puts a Session's in
 * its place. Three defined triggers reach it — the script failing to load, the Element failing to
 * become ready within {@link ELEMENT_READY_MS}, and a `confirmPayment` error naming a method the
 * Element cannot take — plus the recovery button, which is simply visible the whole time a
 * payment is pending. An undefined trigger is an untestable one.
 *
 * Ever Pay's rail has no card box for this page at all: its card form is on its own page, so its
 * Pay button makes that same move to the hosted page, and there is nothing to fall back from.
 */
(() => {
  const root = document.querySelector("[data-checkout]");
  // Direct mode renders no payment block at all; this script is not even loaded there. The guard
  // exists so a page that ships it by mistake does nothing rather than something half-wired.
  if (!root || root.getAttribute("data-checkout") !== "element") return;

  /** How long the Payment Element may take to report `ready` before the fallback is offered. */
  const ELEMENT_READY_MS = 8000;
  /** Poll cadence and how long the page keeps asking before it stops and says so. */
  const POLL_MS = 2000;
  const POLL_TICKS = 30;

  /**
   * `confirmPayment` errors that mean "this payment cannot complete in an Element" rather than
   * "fix your card details". These, and only these, add the fallback sentence.
   */
  const FALLBACK_CODES = [
    "payment_method_unsupported",
    "payment_intent_unexpected_state",
    "intent_unsupported",
  ];

  const pick = (selector) => root.querySelector(selector);
  const status = pick("[data-checkout-status]");
  const payment = pick("[data-checkout-payment]");
  const hosted = pick("[data-checkout-hosted]");
  const emailField = pick("[data-checkout-email]");
  const accept = pick("[data-checkout-accept]");
  const payButton = pick("[data-checkout-pay]");
  const kind = root.getAttribute("data-checkout-kind") || "bid";

  const say = (text) => {
    if (status) status.textContent = text;
  };
  const note = (text) => {
    const el = pick("[data-checkout-return-note]");
    if (el) el.textContent = text;
  };

  // ── Formatting ─────────────────────────────────────────────────────────────
  // Digit math, never division — the same rule as the board patcher and the market client, so a
  // figure rendered here is indistinguishable from one the server rendered.
  const money = (minor, currency) => {
    let digits = String(Math.abs(minor));
    while (digits.length < 3) digits = "0" + digits;
    const amount =
      digits.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ",") + "." + digits.slice(-2);
    const sign = minor < 0 ? "-" : "";
    return currency === "USD" ? sign + "$" + amount : sign + amount + " " + currency;
  };

  // ULID-ish, as in the market client: a millisecond prefix for debuggability plus 16 random
  // Crockford characters for the uniqueness that actually matters.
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

  const minorFrom = (text) => {
    const match = /^(\d+)(?:\.(\d{1,2}))?$/.exec(String(text || "").trim());
    if (!match) return null;
    return (
      parseInt(match[1], 10) * 100 + (match[2] ? parseInt((match[2] + "0").slice(0, 2), 10) : 0)
    );
  };

  // ── State ──────────────────────────────────────────────────────────────────
  // `phase` is the whole state machine, and it is deliberately one string: every guard in this
  // file is "what may happen next", and a boolean per concern drifts out of agreement with itself.
  let phase = "idle"; // idle | preparing | ready | confirming | polling | settled
  let key = null; // survives an unanswered attempt — rule 2
  let signature = null; // what that key was minted for; a change means a new purchase
  let intent = null; // the prepared checkout, as the API returned it
  let stripe = null;
  let elements = null;

  // ── The hand-off (spec 043) ────────────────────────────────────────────────
  // A seller's own front links to the seller's page here with two things on the address: `ref`,
  // its own id for the request, and `return_to` (or `return`), where the buyer should be offered
  // the way back afterwards. Both are read HERE and nowhere else — no page renders either — and
  // both are only ever claims: the API validates the address against the deployment's return
  // origins and stores what it accepted, and the link a buyer is finally shown is built from the
  // API's answer, never from this address bar.
  //
  // Kept per seller for an hour in the tab's own storage, from the moment the buyer arrives (see
  // the wiring at the foot of this file), so reading another page and coming back does not lose
  // them; never carried to another seller.
  let noReturn = false; // the API refused the return address: buy without one
  const handoff = (seller) => {
    const query = new URLSearchParams(location.search);
    let pair = {
      ref: query.get("ref") || "",
      back: query.get("return_to") || query.get("return") || "",
      at: Date.now(),
    };
    const slot = "ever-now-handoff:" + seller;
    try {
      if (pair.ref || pair.back) sessionStorage.setItem(slot, JSON.stringify(pair));
      else {
        const kept = JSON.parse(sessionStorage.getItem(slot) || "null");
        if (kept && Date.now() - kept.at < 36e5) pair = kept;
      }
    } catch (_) {
      // No storage (a private window, a blocked one): the address is all there is.
    }
    return {
      // A reference the API would refuse is not sent: a mistyped link must not stop a purchase.
      ref: /^[A-Za-z0-9-]{1,64}$/.test(pair.ref) ? pair.ref : "",
      back: noReturn ? "" : pair.back,
    };
  };
  /** Which sentence the seller's front should show first. Never a fact about money (D83 §3). */
  const hintOf = (state) =>
    state.state === "booked"
      ? "booked"
      : state.state === "pending" || state.state === "superseding"
        ? "pending"
        : "not_booked";
  /**
   * Offers the way back the SERVER reported for this checkout, and returns its address — or null
   * when there is none (no hand-off, or its origin is no longer one the deployment honours).
   */
  const offerBack = (state) => {
    const link = pick("[data-checkout-back]");
    const wrap = pick("[data-checkout-back-wrap]");
    if (!state.return_to || !state.return_label || !link || !wrap) return null;
    let address;
    try {
      address = new URL(state.return_to);
    } catch (_) {
      return null;
    }
    // The API only ever reports an https address it validated. Held here too, because this value
    // becomes a link and a navigation: nothing but https leaves this page, whatever was served.
    if (address.protocol !== "https:") return null;
    const back = withHint(address.href, hintOf(state));
    link.setAttribute("href", back);
    link.textContent = "Back to " + state.return_label;
    wrap.hidden = false;
    return back;
  };
  /**
   * `address` with the one hint on it, and nothing else about it changed.
   *
   * Appended as text. The front's query is the front's: reading it into pairs and writing it back
   * would re-encode every one of them (`/` to `%2F`, `%20` to `+`, `flag` to `flag=`), and an
   * address that comes back different from the one that was sent is one the front may not
   * recognise. A hint the address already carried is dropped first, by its decoded name, so the
   * front never reads two.
   */
  const withHint = (address, hint) => {
    const cut = address.indexOf("#");
    const main = cut === -1 ? address : address.slice(0, cut);
    const mark = main.indexOf("?");
    const kept = (mark === -1 ? "" : main.slice(mark + 1))
      .split("&")
      .filter((pair) => {
        let name = pair.split("=")[0];
        try {
          name = decodeURIComponent(name.replace(/\+/g, " "));
        } catch (_) {
          // Not decodable, so not our parameter: it stays exactly as the front wrote it.
        }
        return name !== "ever_now_checkout";
      })
      .join("&");
    return (
      (mark === -1 ? main : main.slice(0, mark)) +
      "?" +
      (kept ? kept + "&" : "") +
      "ever_now_checkout=" +
      hint +
      (cut === -1 ? "" : address.slice(cut))
    );
  };
  /**
   * Whether this tab has not been sent back for checkout `id` yet — and, by asking, that it now
   * has been.
   *
   * The page goes back with `replace`, which takes it out of the Back button's way. This covers
   * the other ways of landing here again in the same tab (a reload, the address opened once
   * more): sent away every time, the buyer could never reach the receipt link. A browser that
   * cannot remember (no storage) is shown the link and never sent, for the same reason.
   */
  const firstReturn = (id) => {
    try {
      const slot = "ever-now-returned:" + id;
      if (sessionStorage.getItem(slot)) return false;
      sessionStorage.setItem(slot, "1");
      return true;
    } catch (_) {
      return false;
    }
  };

  /** What is being bought, for copy. Never derived from anything the browser decided. */
  const NOUN = {
    bid: "bid",
    claim: "rank claim",
    activation: "activation",
    purchase: "purchase",
    trial: "trial",
  };
  const PLACING = {
    bid: "Payment authorised. Placing your bid.",
    claim: "Payment authorised. Claiming your rank.",
    activation: "Payment authorised. Activating your account.",
    purchase: "Payment authorised. Booking your time.",
    trial: "Payment authorised. Booking your trial.",
  };
  const BOOKED = {
    bid: "Bid placed.",
    claim: "Rank claimed.",
    activation: "Account activated.",
    purchase: "Time booked.",
    trial: "Trial booked.",
  };

  // ── The hosted page ────────────────────────────────────────────────────────
  /**
   * Whether this checkout's rail takes the card on its own page only. Ever Pay's does: what it
   * prepares is its card page's address, not a secret for a card box, so this page mounts no box
   * and its Pay button is the move to that page.
   */
  const railTakesCardOnItsPage = () => Boolean(intent && intent.rail === "ever-pay");
  /** The page a hosted move goes to, by name, for the sentences about it. */
  const hostedPage = () => (railTakesCardOnItsPage() ? "Ever Pay's page" : "Stripe's page");
  /**
   * The card the signed-in buyer saved before, when it is what pays: Ever Pay prepares such a
   * checkout with no page and the credential `saved:<brand>:<last4>`. Its name for the sentences
   * ("Visa ending 4242"), or `null` when a card page is what pays.
   */
  const savedCard = () => {
    const credential = intent && railTakesCardOnItsPage() ? String(intent.client_secret || "") : "";
    if (credential.indexOf("saved:") !== 0) return null;
    const parts = credential.split(":");
    const brand = parts[1] && parts[1] !== "card" ? parts[1] : "card";
    const named = brand.charAt(0).toUpperCase() + brand.slice(1);
    return parts[2] ? named + " ending " + parts[2] : named;
  };
  const readySentence = () => {
    const card = savedCard();
    return card
      ? "Your payment is ready. Pay uses your saved " +
          card +
          ". To pay with a different card, choose Use another card."
      : "Your payment is ready. Pay takes you to Ever Pay's page for your card, then back here.";
  };

  const offerHosted = (why) => {
    if (hosted) hosted.hidden = false;
    if (why)
      say(
        why +
          " You can pay on " +
          hostedPage() +
          " instead: the button below moves this same purchase there.",
      );
  };

  /** Moves this checkout to the rail's own page; `control` is the button that asked. */
  function moveToHostedPage(control) {
    if (!intent) return;
    control.setAttribute("disabled", "");
    say("Moving this purchase to " + hostedPage() + "…");
    fetch("/v1/checkout/sessions", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ checkout_id: intent.checkout_id, token: intent.public_token }),
    })
      .then(async (response) => {
        if (response.status >= 500) throw new Error("upstream " + response.status);
        if (!response.ok) {
          control.removeAttribute("disabled");
          if (railTakesCardOnItsPage()) {
            // No card was entered on this page, so there is no payment here to wait for: a
            // refusal is the move itself refused (most often, an earlier press already moved
            // it and its answer was lost). The server's words, and the way to a fresh start.
            say((await response.text()) + " Reload this page to see where this purchase stands.");
            return;
          }
          // A 409 here is usually the good news: the Element's payment already went through
          // while this button was being pressed. The poll below is what will say so.
          say(await response.text());
          if (phase === "ready") pollIntent();
          return;
        }
        const body = await response.json();
        if (body && body.url) location.href = body.url;
        else {
          control.removeAttribute("disabled");
          say(hostedPage() + " could not be opened. Your card has not been charged.");
        }
      })
      .catch(() => {
        control.removeAttribute("disabled");
        say(
          "We don't know whether that moved to " +
            hostedPage() +
            ". Nothing has been charged twice: " +
            "this purchase has one payment either way. Reload to see where it stands.",
        );
      });
  }

  if (hosted) hosted.addEventListener("click", () => moveToHostedPage(hosted));

  // Back from Ever Pay's page through the browser's back/forward cache: this page comes back as
  // it was left, mid-move. The purchase now lives on that page, so pressing Pay again would only
  // be refused; the sentence says where it is and how to start again instead.
  window.addEventListener("pageshow", (event) => {
    if (!event.persisted || !railTakesCardOnItsPage()) return;
    // The control that moved it is the one left disabled: Pay, or Use another card.
    if (!payButton?.hasAttribute("disabled") && !hosted?.hasAttribute("disabled")) return;
    say(
      "This purchase moved to Ever Pay's page. Go forward to finish it there, or reload this " +
        "page to start again.",
    );
  });

  // ── Preparing the payment ──────────────────────────────────────────────────
  /**
   * The money-bearing shape of a request, as one string.
   *
   * Two `start()` calls that agree here are the same purchase and must reuse the same key; two
   * that disagree are different purchases and must not — the API answers `409` for one key over
   * two bodies, which is exactly the protection this keeps on the correct side of.
   */
  const signatureOf = (request) =>
    [
      request.kind,
      request.seller,
      request.tag,
      request.market,
      request.handle,
      request.amount_minor,
      request.currency,
      request.offer,
      request.trial_application_id,
    ].join(" ");

  const emailValue = () => (emailField ? String(emailField.value || "").trim() : "");

  function prepare(request) {
    phase = "preparing";
    say("Preparing your payment…");
    const body = {
      kind: request.kind,
      idempotency_key: key,
      accept: {
        tos: root.getAttribute("data-checkout-tos") || "",
        privacy: root.getAttribute("data-checkout-privacy") || "",
      },
    };
    if (request.currency) body.currency = request.currency;
    if (typeof request.amount_minor === "number") body.amount_minor = request.amount_minor;
    if (request.seller) body.seller = request.seller;
    if (request.tag) body.tag = request.tag;
    if (request.market) body.market = request.market;
    if (request.handle) body.handle = request.handle;
    if (request.trial_application_id) body.trial_application_id = request.trial_application_id;
    // A purchase names its offer (spec 037 FR-011); the price comes from the server's quote.
    if (request.offer) body.offer = request.offer;
    // The hand-off's pair, on a purchase or a bid on this page's seller and on nothing else.
    if (request.seller && (request.kind === "purchase" || request.kind === "bid")) {
      const pair = handoff(request.seller);
      if (pair.ref) body.ref = pair.ref;
      if (pair.back) body.return_to = pair.back;
    }
    // Signed in, the session's address wins and the field does not exist — sending one would be
    // offering the server a second opinion about who is paying.
    if (!root.hasAttribute("data-checkout-signed-in")) body.email = emailValue();

    return fetch("/v1/checkout/intents", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    })
      .then(async (response) => {
        // A 5xx is not an answer about the checkout — the server may or may not have created it.
        // Treated exactly like no response at all: the key survives, the retry re-asks.
        if (response.status >= 500) throw new Error("upstream " + response.status);
        if (!response.ok) {
          // Any parsed 4xx is definitive: this request will not be accepted as it stands, so the
          // key is spent and the next attempt is a new one. The API writes these refusals for
          // people (a stale legal version, a bid under the minimum, an address that already has
          // an account) — they are rendered verbatim rather than re-worded into something vaguer.
          const why = await response.text();
          if (body.return_to && why.indexOf("return_not_allowed") !== -1) {
            // The return address is a courtesy to the seller's front; the purchase is the
            // buyer's. Refused, it is dropped and the same purchase is prepared without it,
            // under a new key because this one answered for a different request.
            noReturn = true;
            key = newKey();
            return prepare(request);
          }
          key = null;
          signature = null;
          phase = "idle";
          say(why);
          return;
        }
        ready(await response.json());
      })
      .catch(() => {
        phase = "idle";
        say(
          "We don't know whether that checkout was created. Retrying here is safe: it re-asks " +
            "with the same key, so it cannot start a second payment.",
        );
      });
  }

  /** Renders what the server prepared, then hands the card fields to Stripe. */
  function ready(prepared) {
    intent = prepared;
    phase = "ready";

    const currency = prepared.currency || "USD";
    const put = (selector, text) => {
      const el = pick(selector);
      if (el) el.textContent = text;
    };
    put("[data-checkout-amount]", money(prepared.amount_minor, currency));
    put("[data-checkout-fee]", money(prepared.fee_minor, currency));
    // A rank claim carries no fee (D115): its sheet shows the amount alone, not a $0.00 line.
    const feeLine = pick("[data-checkout-fee]");
    // An inline style, not `hidden`: the figure row's own `display` outranks the attribute.
    if (feeLine) feeLine.parentElement.style.display = prepared.fee_minor > 0 ? "" : "none";
    put("[data-checkout-charged]", money(prepared.charged_minor, currency));
    put("[data-checkout-pay-amount]", money(prepared.charged_minor, currency));

    // A purchase's frozen quote (spec 037 FR-010): what the price is made of and when the time
    // starts, before the card fields — text nodes from the server's own numbers, never computed.
    const quoteList = pick("[data-checkout-quote]");
    const q = prepared.quote;
    if (quoteList && q) {
      quoteList.textContent = "";
      const row = (term, value) => {
        const wrap = document.createElement("div");
        wrap.className = "checkout-figure";
        const dt = document.createElement("dt");
        dt.textContent = term;
        const dd = document.createElement("dd");
        dd.textContent = value;
        wrap.append(dt, dd);
        quoteList.appendChild(wrap);
      };
      if (typeof q.list_price_minor === "number")
        row("List price", money(q.list_price_minor, currency) + "/h");
      row(
        "Time",
        q.hours ? q.hours + (q.hours === 1 ? " hour" : " hours") : q.block_minutes + " minutes",
      );
      if (q.discount_bps > 0) row("Discount", q.discount_bps / 100 + "%");
      if (typeof q.starts_at === "string")
        row("Starts:", q.starts_at.slice(0, 10) + " " + q.starts_at.slice(11, 16) + " UTC");
      // How a team's price is meant, in the words the seller page used.
      if (q.billing && q.billing.badge) row(q.billing.badge, q.billing.sentence || "");
      quoteList.hidden = false;
      // A block sale's terms, in the server's words, on the quote itself.
      const note = pick("[data-checkout-block-note]");
      if (note && typeof q.block_is_what_you_bought === "string") {
        note.textContent = q.block_is_what_you_bought;
        note.hidden = false;
      }
    }

    // Every disclosure the server authored, in the order it sent them, as text nodes.
    const list = pick("[data-checkout-disclosures]");
    if (list) {
      list.textContent = "";
      const d = prepared.disclosures || {};
      for (const line of [
        // D35 first, because it frames everything under it: you are buying time, not a
        // result. D35 §B is the sentence, and it is server-authored for
        // the same reason every other line here is — a disclosure a client can word
        // differently is one it can word away. The position is part of the instruction and
        // not a layout taste: a warning printed after the terms it qualifies is a footnote.
        // It is absent on the kinds that buy nobody's time.
        d.quality,
        d.authorisation,
        d.mandate,
        d.contact,
        d.refusal_window && d.refusal_window.text,
        d.block_is_the_unit,
        d.refundability,
      ]) {
        if (!line) continue;
        const item = document.createElement("li");
        item.textContent = line;
        list.appendChild(item);
      }
    }

    const banner = pick("[data-checkout-mode]");
    if (banner && prepared.mode === "test") {
      banner.textContent =
        "Test mode: this takes no real money and no real card. Stripe's test card 4242 4242 4242 4242 works " +
        (railTakesCardOnItsPage() ? "on Ever Pay's page." : "here.");
      banner.hidden = false;
    }

    if (payment) payment.hidden = false;
    if (railTakesCardOnItsPage()) {
      // No box to load, so nothing to fall back from: the box and the recovery button stay
      // hidden, and Pay makes the same move the recovery button would.
      const box = pick("[data-payment-element]");
      if (box) box.hidden = true;
      if (payButton) payButton.removeAttribute("disabled");
      if (hosted) {
        // With a saved card paying, the recovery button is the way to another card: the same
        // move to the card page. Without one, Pay is that move and the button stays hidden.
        hosted.hidden = !savedCard();
        if (savedCard()) hosted.textContent = "Use another card";
      }
      say(readySentence());
      return;
    }
    // The recovery trigger is simply available the whole time a payment is pending (D83 §2) —
    // a buyer who cannot make the card box work should not have to guess that another way exists.
    if (hosted) hosted.hidden = false;
    say("Your payment is ready. Card details go in the box below.");

    loadStripe(prepared.publishable_key)
      .then((sdk) => mount(sdk, prepared.client_secret))
      .catch(() => {
        offerHosted(
          "The card form could not load. A browser extension or network filter can block it.",
        );
      });
  }

  /**
   * Stripe's script, fetched on first use and never on page load.
   *
   * An existing `window.Stripe` is used as-is, which is also the seam the unit tests drive: they
   * install a fake before the script runs, so the whole state machine is exercised without a
   * network, and the real path is the same code.
   *
   * **This function never throws and never hangs.** Every way it can fail resolves to a rejection,
   * because the caller's only failure handling is a `.catch` that offers the fallback — and a
   * promise that neither settles nor rejects leaves the sheet saying "ready" over an empty box
   * with nothing offered, which is the single worst state this flow has.
   */
  function loadStripe(publishableKey) {
    // `Stripe(key)` THROWS on a key the SDK refuses rather than returning null — a misconfigured
    // deployment, or the fake rail's `pk_fake`. Thrown from inside the script's `onload`, that
    // exception escapes the promise entirely and it settles never.
    const construct = () => {
      try {
        return window.Stripe(publishableKey) || null;
      } catch (_) {
        return null;
      }
    };
    if (window.Stripe) {
      const existing = construct();
      return existing ? Promise.resolve(existing) : Promise.reject(new Error("key refused"));
    }
    return new Promise((resolve, reject) => {
      const tag = document.createElement("script");
      tag.src = "https://js.stripe.com/v3/";
      tag.async = true;
      tag.onload = () => {
        const sdk = window.Stripe ? construct() : null;
        if (sdk) resolve(sdk);
        else reject(new Error("no usable Stripe"));
      };
      tag.onerror = () => reject(new Error("blocked"));
      // Appending can THROW rather than fire `onerror` — a Content-Security-Policy that does not
      // list `js.stripe.com` refuses at insertion time. Without this catch the rejection escapes
      // the promise entirely and the buyer is left with a sheet that says "ready" over an empty
      // box, which is the one outcome the fallback exists to prevent.
      try {
        document.head.appendChild(tag);
      } catch (_) {
        reject(new Error("refused"));
      }
    });
  }

  /**
   * Whether the Payment Element collects a billing address.
   *
   * Ever Now's checkout is card-only by design (card.ts, and the minimal sheet): the buyer is identified
   * by the email on the sheet and the account the webhook mints, not by an address, so the Element
   * has no need of one. Stripe's `auto` default has begun rendering a REQUIRED postal-code field,
   * which is the field this turns off. In TEST the Element collects no address and the postal Stripe
   * still demands is supplied at confirm time (below) — test cards do no real AVS, so a placeholder
   * is correct there. LIVE is deliberately left collecting it as it does today: a real AVS/Radar
   * postal is a counsel-gated decision, and this must not silently send a fabricated postal to a real
   * buyer's bank. To make LIVE card-only too, return false unconditionally here and wire real AVS
   * handling into the confirm call — that is the documented seam.
   */
  const collectsBillingAddress = () => (intent && intent.mode) !== "test";

  function mount(sdk, clientSecret) {
    stripe = sdk;
    elements = sdk.elements({ clientSecret: clientSecret });
    const options = { layout: "tabs" };
    if (!collectsBillingAddress()) {
      // Card-only: render no billing-address / postal field. The postal Stripe still requires is
      // passed at confirm time, because a field set to "never" must be supplied there.
      options.fields = { billingDetails: { address: "never" } };
    }
    const element = elements.create("payment", options);
    let mounted = false;
    // An Element that never becomes ready is indistinguishable from one that is still loading,
    // and a buyer staring at an empty box has no way to tell. The timer turns that silence into
    // an offer.
    const timer = setTimeout(() => {
      if (!mounted) offerHosted("The card form is taking too long to load.");
    }, ELEMENT_READY_MS);
    element.on("ready", () => {
      mounted = true;
      clearTimeout(timer);
    });
    element.on("loaderror", (event) => {
      clearTimeout(timer);
      offerHosted((event && event.error && event.error.message) || "The card form could not load.");
    });
    element.mount("[data-payment-element]");
    // The button ships DISABLED from the server, like the bid form's, and this is the only place
    // that enables it: a pay control that is pressable before there is anything to pay with is a
    // control whose failure mode is silence. If the script or the Element never arrived, it stays
    // disabled and the fallback is what is offered instead.
    if (payButton) payButton.removeAttribute("disabled");
  }

  // ── Paying ─────────────────────────────────────────────────────────────────
  /**
   * Pay with the card the buyer saved before: one request, which the server answers after the
   * rail has said whether the card can pay. As after a card is accepted elsewhere, the sentence
   * says only what happened and the poll learns the booking.
   */
  function payWithSavedCard() {
    phase = "confirming";
    if (payButton) payButton.setAttribute("disabled", "");
    if (hosted) hosted.setAttribute("disabled", "");
    say("Paying with your saved " + savedCard() + "…");
    const release = () => {
      phase = "ready";
      if (payButton) payButton.removeAttribute("disabled");
      if (hosted) hosted.removeAttribute("disabled");
    };
    fetch("/v1/checkout/intents/" + encodeURIComponent(intent.checkout_id) + "/confirm", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ token: intent.public_token }),
    })
      .then(async (response) => {
        if (response.status >= 500) throw new Error("upstream " + response.status);
        if (!response.ok) {
          // The server's words: a session that ended, or a checkout that is paid on the card
          // page after all. Use another card stays offered.
          release();
          say(await response.text());
          return;
        }
        // The checkout as it stands after the press. Booked or still being decided: the card
        // paid, and the poll learns the rest. Anything else (closed, moved to the card page in
        // another tab) is said as the poll would say it, and nothing claims a payment.
        const state = await response.json().catch(() => ({}));
        if (state.state !== "booked" && state.state !== "pending") {
          release();
          say(sentence(state));
          return;
        }
        phase = "polling";
        say(PLACING[kind] || "Payment authorised. Finishing up.");
        pollIntent();
      })
      .catch(() => {
        release();
        say(
          "We don't know whether that payment went through. Nothing is charged twice: this " +
            "purchase has one payment either way. Reload to see where it stands.",
        );
      });
  }

  /** Whether the Terms box is ticked; when it is not, says so and puts the focus on it. */
  const agreed = () => {
    if (!accept || accept.checked) return true;
    say("Please agree to the Terms and the Privacy Policy first. They are linked beside the box.");
    accept.focus();
    return false;
  };

  if (payButton) {
    payButton.addEventListener("click", () => {
      // A second press while the first is in flight, or after it settled, is not an instruction —
      // it is impatience, and answering it with a second confirm is how a card gets charged twice.
      if (phase !== "ready") return;
      if (railTakesCardOnItsPage()) {
        if (!agreed()) return;
        if (savedCard()) payWithSavedCard();
        else moveToHostedPage(payButton);
        return;
      }
      if (!stripe || !elements || !intent) {
        say("The card form is not ready yet. Give it a moment, or use the link below.");
        return;
      }
      if (!agreed()) return;
      phase = "confirming";
      payButton.setAttribute("disabled", "");
      say("Talking to your bank…");
      const params = { return_url: intent.return_url };
      const email = emailValue();
      if (email) params.receipt_email = email;
      if (!collectsBillingAddress()) {
        // The card-only Element collected no address, and Stripe requires EVERY billing field it was
        // told to never render to be supplied here — it names them one at a time (line1, city, state,
        // postal_code, country), so all are passed. TEST cards perform no real AVS, so a fixed
        // placeholder is honest and correct; the LIVE seam is collectsBillingAddress, which keeps
        // LIVE collecting a real address in the Element instead of fabricating one here.
        params.payment_method_data = {
          billing_details: {
            address: {
              line1: "1 Market Street",
              city: "San Francisco",
              state: "CA",
              postal_code: "94103",
              country: "US",
            },
          },
        };
      }
      stripe
        .confirmPayment({ elements: elements, confirmParams: params, redirect: "if_required" })
        .then((result) => {
          const error = result && result.error;
          if (error) {
            phase = "ready";
            payButton.removeAttribute("disabled");
            // Stripe writes these for people; re-wording them loses the one detail the buyer
            // needs. The fallback sentence is added only for the defined triggers.
            const message = error.message || "That payment was not accepted.";
            if (error.type === "validation_error" || FALLBACK_CODES.indexOf(error.code) !== -1) {
              offerHosted(message);
            } else {
              say(message);
            }
            return;
          }
          // Stripe accepted the card. That is NOT the purchase — the webhook is what mints the
          // account and books the bid — so the sentence says what actually happened and the poll
          // below is what learns the rest.
          phase = "polling";
          say(PLACING[kind] || "Payment authorised. Finishing up.");
          pollIntent();
        })
        .catch(() => {
          phase = "ready";
          payButton.removeAttribute("disabled");
          say(
            "We don't know whether that payment went through. Do not pay again. Reload this page " +
              "to see where it stands, and check your email.",
          );
        });
    });
  }

  // ── Reading the outcome ────────────────────────────────────────────────────
  /** States after which nothing more will change, so the poll stops. */
  const TERMINAL = ["booked", "voided", "refunded", "canceled", "expired"];

  /** The sentence for a state the server reported. Every one names a fact, never a hope. */
  function sentence(state) {
    const why = state.refusal_reason ? " " + state.refusal_reason + "." : "";
    switch (state.state) {
      case "pending":
        return state.last_failure
          ? "That attempt was declined: " + state.last_failure + " You can try another card."
          : "Waiting for your bank. This usually takes a few seconds.";
      case "superseding":
        return "Moving this purchase to " + (intent ? hostedPage() : "the payment page") + "…";
      case "booked":
        return BOOKED[state.kind] || "Done.";
      case "refused":
        return "Not accepted." + why + " The authorisation on your card is being released.";
      case "voiding":
        return "Not accepted." + why + " Releasing the authorisation on your card.";
      case "voided":
        return "Not accepted." + why + " The authorisation on your card has been released.";
      case "refunding":
        return (
          "Not accepted." +
          why +
          " Your refund has been started; it can take a few days to reach your card."
        );
      case "refunded":
        return "Not accepted." + why + " You have been refunded in full, including the fee.";
      case "canceled":
      case "expired":
        return "This checkout ended before it was paid. Nothing was charged.";
      default:
        // The state the server reported is one this page has never been taught to name. It said
        // so in the first person plural — "a state we do not have words for yet" — which is an
        // engineer's aside about their own code, printed for a buyer mid-payment. What a buyer
        // needs from an unknown state is the two things that are true of ALL of them: nothing
        // was lost, and there is a record they can act on.
        return "We can't tell you where this payment stands right now. Nothing is lost: your receipt email is the record, and support can look it up from it.";
    }
  }

  function pollIntent(id, token) {
    const checkoutId = id || (intent && intent.checkout_id);
    const readToken = token || (intent && intent.public_token);
    if (!checkoutId || !readToken) return;
    let ticks = 0;
    const ask = () => {
      ticks += 1;
      fetch(
        "/v1/checkout/intents/" +
          encodeURIComponent(checkoutId) +
          "?token=" +
          encodeURIComponent(readToken),
      )
        .then(async (response) => {
          if (!response.ok) throw new Error("state " + response.status);
          const state = await response.json();
          say(sentence(state));
          if (state.state === "booked") {
            note(
              state.account_created
                ? state.signin_link_sent
                  ? "We created your Ever Now account and emailed you a sign-in link. Follow it to see this on your dashboard."
                  : "We created your Ever Now account. Use Sign in to get a link to it."
                : "Your dashboard has the details.",
            );
            // The receipt, on the one `booked` the server reported. Revealed here and nowhere
            // else: a link offered on a browser's opinion of a redirect would 404 at the API
            // anyway (the route refuses a checkout that never completed), but offering it would
            // still tell a forged return that its payment existed.
            //
            // Set BEFORE the redirect below, so a buyer whose purchase navigates away has still
            // been given it, and one who stays for their sign-in link can follow it now.
            const receiptLink = pick("[data-checkout-receipt]");
            const receiptWrap = pick("[data-checkout-receipt-wrap]");
            if (receiptLink && receiptWrap) {
              receiptLink.setAttribute(
                "href",
                "/receipts/" +
                  encodeURIComponent(checkoutId) +
                  "?token=" +
                  encodeURIComponent(readToken),
              );
              receiptWrap.hidden = false;
            }
            // Show them what they just bought. "Rank claimed." was the end of the road: the buyer
            // paid and stayed on the payment block, left to find the rank themselves. The URL is
            // rendered by the surface that knows what was bought, and it is followed only here —
            // on a `booked` the SERVER reported, never on a browser's opinion of a redirect.
            // A buyer whose account was just created is NOT sent away: their next step is the
            // sign-in link in the note above, and navigating would hide it.
            const doneUrl = root.getAttribute("data-checkout-done-url");
            if (doneUrl && !state.account_created) {
              phase = "settled";
              location.href = doneUrl;
              return;
            }
            // A buyer who came from the seller's own front goes back to it (spec 043 FR-009), by
            // the same rule: on the server's `booked` only, and never when the account was just
            // created — then the link below is offered and the sign-in note stays in view. Once
            // per checkout: opened again, this page stays, with the receipt and the link.
            const back = offerBack(state);
            if (back && !state.account_created && firstReturn(checkoutId)) {
              phase = "settled";
              location.replace(back);
              return;
            }
          }
          if (TERMINAL.indexOf(state.state) !== -1) {
            phase = "settled";
            offerBack(state);
            return;
          }
          if (ticks >= POLL_TICKS) {
            phase = "settled";
            offerBack(state);
            if (state.state === "pending" || state.state === "superseding") {
              say(
                "Still waiting on this payment. Nothing is lost and nothing was charged twice. " +
                  "We will email you when it settles.",
              );
            }
            return;
          }
          setTimeout(ask, POLL_MS);
        })
        .catch(() => {
          if (ticks >= POLL_TICKS) {
            phase = "settled";
            say(
              "We don't know yet whether this went through. Check your email, or reload this page.",
            );
            return;
          }
          setTimeout(ask, POLL_MS);
        });
    };
    ask();
  }

  // ── The entry point the owning control calls ───────────────────────────────
  /**
   * Open the payment sheet for `request`, preparing a payment if one is not prepared already.
   *
   * Idempotent by design: pressing "Place bid" twice with the same amount opens the same
   * checkout rather than starting a second one, while changing the amount deliberately starts a
   * new one — a different amount is a different purchase, and reusing the key for it is the case
   * the API answers `409` to.
   */
  function start(request) {
    root.hidden = false;
    if (phase === "preparing" || phase === "confirming") return;
    if (phase === "polling" || phase === "settled") {
      say("This purchase is already being settled. Reload the page to start another.");
      return;
    }

    const next = signatureOf(request);
    if (signature !== null && next !== signature) {
      // A different purchase: the prepared one is abandoned here and swept at the rail (it was
      // never confirmed, so no money is on it). A fresh key, because reusing this one would be
      // asking the API to accept two bodies under one idempotency key.
      key = null;
      intent = null;
      stripe = null;
      elements = null;
      const box = pick("[data-payment-element]");
      if (box) box.textContent = "";
      if (payment) payment.hidden = true;
      if (hosted) hosted.hidden = true;
    }
    signature = next;

    if (!root.hasAttribute("data-checkout-signed-in") && !/.@./.test(emailValue())) {
      say("Enter the email address this purchase belongs to, then continue.");
      if (emailField) emailField.focus();
      return;
    }
    if (intent) {
      say(
        railTakesCardOnItsPage()
          ? readySentence()
          : "Your payment is ready. Card details go in the box below.",
      );
      return;
    }
    key = key || newKey();
    prepare(request);
  }

  // ── Wiring ─────────────────────────────────────────────────────────────────
  // `/pay/return`: no card, no form, no Stripe script. The query string is read ONLY to choose
  // the first sentence — the state comes from the server, which is reading what the webhook
  // wrote. A browser saying "redirect_status=succeeded" is a browser's opinion.
  if (root.hasAttribute("data-checkout-return")) {
    const query = new URLSearchParams(location.search);
    const id = query.get("checkout");
    const token = query.get("token");
    if (!id || !token) {
      say("This link does not say which payment it is about. Your receipt email has the details.");
    } else {
      if (query.get("cancelled"))
        say("You left Stripe's page without paying. Nothing was charged.");
      else if (query.get("redirect_status") === "succeeded")
        // 🛑 The sentence must not ASSERT the authorisation, only report who said so. This branch
        // is chosen by `?redirect_status=succeeded`, which is a string in the address bar: anybody
        // can type it, and the page cannot tell a genuine return from a typed one. It said
        // "Payment authorised — finishing up.", so a crafted URL made this page state an
        // authorisation that no rail had given — the exact thing D83 §3 says the browser's return
        // may never be treated as. Attributing the claim keeps a real return reassuring and leaves
        // a forged one saying nothing that is not true of it. `e2e/pay-return.spec.ts` holds it.
        say("The payment page sent you back. Checking our own record, which is what decides it…");
      phase = "polling";
      pollIntent(id, token);
    }
  } else {
    // A seller's page: the hand-off's pair is put by when the buyer ARRIVES, not when they first
    // buy. One who lands with it on the address, reads another page and comes back has a plain
    // address by then, and the purchase would go out with no reference and no way back.
    const market = document.querySelector("[data-market]");
    const landedOn = market && market.getAttribute("data-seller");
    if (landedOn) handoff(landedOn);

    // `/claim`, `/activate` and `/pay/trial` own their own entry form; the seller market's bid form calls
    // `start()` from the market client instead, because that form already owns the amount.
    const form = document.querySelector("[data-checkout-form]");
    if (form) {
      form.addEventListener("submit", (event) => {
        event.preventDefault();
        const field = (selector) => {
          const el = form.querySelector(selector);
          return el ? String(el.value || "").trim() : "";
        };
        if (kind === "activation") {
          start({ kind: "activation" });
          return;
        }
        if (kind === "trial") {
          start({ kind: "trial", trial_application_id: form.getAttribute("data-checkout-trial") });
          return;
        }
        const amount = minorFrom(field("[data-checkout-amount-input]"));
        if (amount === null || amount <= 0) {
          say("Enter an amount like 25 or 25.50.");
          return;
        }
        start({
          kind: "claim",
          tag: field("[data-checkout-tag]").toLowerCase(),
          market: field("[data-checkout-market]") || "human",
          handle: field("[data-checkout-handle]").toLowerCase(),
          amount_minor: amount,
          currency: "USD",
        });
      });
    }
  }

  // Exposed for the market client, which owns the bid form, and for the tests, which drive the
  // real code path through a real DOM. Nothing else in the app reads this.
  window.__everNowCheckout = {
    start: start,
    kind: kind,
    phase: () => phase,
    key: () => key,
    intent: () => intent,
    noun: NOUN[kind] || "purchase",
  };
})();
