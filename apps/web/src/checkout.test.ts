// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the checkout client (`src/live/checkout.js`, shipped minified as `public/checkout.js`).
 *
 * Same discipline as `market.test.ts`: the script's job is a DOM effect plus a fetch protocol, so
 * these drive a real DOM built by the REAL renderer — `checkout/view.ts`, the markup that ships —
 * and substitute only the transports. Two of them here: `fetch`, with bodies in the shape
 * `crates/api/src/checkout.rs` actually returns, and `window.Stripe`, which the script picks up
 * instead of fetching `js.stripe.com` precisely so this seam exists.
 *
 * Substituting the sockets is fair. Substituting the DOM, the markup or the state machine would
 * not be — every assertion below goes through the same code a buyer's browser runs.
 *
 * ## What these tests are really guarding
 *
 * One rule, mostly: **the browser never states a money fact.** A card accepted by Stripe is not a
 * bid, and the gap between those two is where a page can lie to somebody about their own money.
 * So the central test is a pair — the sentence after `confirmPayment` succeeds, and the sentence
 * after the server says `booked` — with each one asserting that the OTHER's words are absent.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  type CheckoutPanel,
  renderActivationCheckout,
  renderCheckout,
  renderClaimCheckout,
  renderReturn,
  renderTrialCheckout,
} from "./checkout/view";

const SCRIPT = readFileSync(join(import.meta.dirname, "live", "checkout.js"), "utf8");

const PANEL: CheckoutPanel = {
  kind: "bid",
  tos: "2026-09-01",
  privacy: "2026-09-01",
  signedIn: false,
  hidden: true,
};

/** `POST /v1/checkout/intents`, in the shape `prepared_body` returns. */
function prepared() {
  return {
    checkout_id: "01JCHECKOUT",
    public_token: "tok-abc",
    state: "pending",
    kind: "bid",
    surface: "element",
    rail: "stripe",
    mode: "test",
    client_secret: "pi_1_secret_2",
    publishable_key: "pk_test_123",
    amount_minor: 6_500,
    fee_minor: 325,
    charged_minor: 6_825,
    currency: "USD",
    lane: "hold",
    minimum_next_bid_minor: 6_500,
    disclosures: {
      version: "2026-09-05",
      contact:
        "If you win, your email address is shared with maria so they can deliver the time you bought. It is used for this booking only.",
      refusal_window: {
        hours: 2,
        text: "After the slot ends you have 2 hours to tell us the time was not given. Silence releases the payment to the seller.",
      },
      block_is_the_unit: "You are buying the whole 1-hour block. Unused time is not refunded.",
      // D35, as `crates/checkout/src/disclosures.rs::no_quality_warranty` sends it. Present on
      // the fixture because it is present on every bid: a fixture that omitted it would let the
      // page silently stop rendering the field and stay green — which is precisely how this
      // reached CI as a `toHaveCount(6)` failure in `element-bid.spec.ts` instead of here.
      quality:
        "You're buying 1 hour of maria's time, not a result. Ever Now doesn't vet sellers or guarantee the quality of their work. If they don't show up, you get your money back; if you're disappointed, that's between you and them. Only buy time from people you've checked out.",
      authorisation:
        "Your card is authorised for $68.25 now. You are charged only if you win; if you are outbid the authorisation is released.",
      mandate:
        "Your card is saved with our payment provider and you authorise Ever Now to charge it when you are not present: an off-session mandate.",
      refundability:
        "Tell us inside that window that the time was not given and the seller is not paid: the full charge, the fee included, is owed back to you and returned when the refusal is settled.",
    },
    terms: { tos: "2026-09-01", privacy: "2026-09-01" },
    return_url: "https://now.ever.co/pay/return?checkout=01JCHECKOUT&token=tok-abc",
    replayed: false,
  };
}

/** `GET /v1/checkout/intents/{id}`, in the shape `state_body` returns. */
function checkoutState(state: string, extra: Record<string, unknown> = {}) {
  return {
    checkout_id: "01JCHECKOUT",
    state,
    kind: "bid",
    surface: "element",
    mode: "test",
    amount_minor: 6_500,
    fee_minor: 325,
    charged_minor: 6_825,
    currency: "USD",
    lane: "hold",
    domain_ref: "01JAUCTION",
    refusal_reason: null,
    last_failure: null,
    account_created: false,
    signin_link_sent: false,
    ...extra,
  };
}

// ── The fake rail's browser half ─────────────────────────────────────────────

type Handler = (event?: unknown) => void;

/** Stripe's Element, reduced to the four things the script actually uses. */
class FakeElement {
  readonly handlers = new Map<string, Handler>();
  mountedAt: string | null = null;
  on(name: string, handler: Handler): void {
    this.handlers.set(name, handler);
  }
  mount(selector: string): void {
    this.mountedAt = selector;
  }
  fire(name: string, event?: unknown): void {
    this.handlers.get(name)?.(event);
  }
}

type ConfirmResult = { error?: Record<string, unknown>; paymentIntent?: Record<string, unknown> };

class FakeStripe {
  static last: FakeStripe | null = null;
  readonly confirmCalls: Record<string, unknown>[] = [];
  element: FakeElement | null = null;
  createdWith: unknown = null;
  elementsWith: unknown = null;
  /** What `confirmPayment` resolves to; a test that wants a rejection sets `confirmThrows`. */
  confirmResult: ConfirmResult = { paymentIntent: { id: "pi_1", status: "requires_capture" } };
  confirmThrows = false;

  constructor(readonly publishableKey: string) {
    FakeStripe.last = this;
  }

  elements(options: unknown) {
    this.elementsWith = options;
    return {
      create: (type: string, config: unknown) => {
        this.createdWith = { type, config };
        this.element = new FakeElement();
        return this.element;
      },
    };
  }

  confirmPayment(options: Record<string, unknown>) {
    this.confirmCalls.push(options);
    return this.confirmThrows
      ? Promise.reject(new Error("network"))
      : Promise.resolve(this.confirmResult);
  }
}

/** Installs the fake so the script never reaches for `js.stripe.com`. */
function installStripe(): void {
  (window as unknown as { Stripe?: unknown }).Stripe = (key: string) => new FakeStripe(key);
}

/** Removes it, so the loader takes the real `<script>` path — which fails, as it must, offline. */
function removeStripe(): void {
  (window as unknown as { Stripe?: unknown }).Stripe = undefined;
}

// ── Harness ──────────────────────────────────────────────────────────────────

type Client = {
  start: (request: Record<string, unknown>) => void;
  phase: () => string;
  key: () => string | null;
  intent: () => Record<string, unknown> | null;
};

let fetchMock: ReturnType<typeof vi.fn>;

/** Lets the script's promise chains settle. */
const flush = async () => {
  for (let i = 0; i < 6; i++) await Promise.resolve();
  await new Promise((resolve) => setTimeout(resolve, 0));
};

/**
 * The script's timers, kept to the test that mounted it. The script polls the intent
 * (`setTimeout(ask, 2000)`), and a poll still running when its test ended fired in a later
 * test: it called THAT test's `fetch` mock, got `undefined`, and the `TypeError` it threw outside
 * any test failed the whole run. Each mount gets its own `setTimeout`, and
 * `afterEach` retires the mount: its pending timers are cleared, and a callback that still
 * arrives schedules nothing. The real (or fake) `setTimeout` is looked up on every call, so
 * `vi.useFakeTimers()` still drives the script.
 */
let mountGeneration = 0;
const mountTimers = new Set<ReturnType<typeof setTimeout>>();

function timersOf(generation: number) {
  return (handler: (...args: unknown[]) => void, ms?: number, ...args: unknown[]) => {
    if (generation !== mountGeneration) return undefined;
    const id = setTimeout(() => {
      mountTimers.delete(id);
      if (generation === mountGeneration) handler(...args);
    }, ms);
    mountTimers.add(id);
    return id;
  };
}

function mount(markup: string): Client {
  document.body.innerHTML = markup;
  // The real source, not a copy: a test that passed against a drifted copy would be worthless.
  new Function("setTimeout", SCRIPT)(timersOf(mountGeneration));
  return (window as unknown as { __everNowCheckout: Client }).__everNowCheckout;
}

const status = () => document.querySelector("[data-checkout-status]")?.textContent ?? "";
const hostedButton = () => document.querySelector<HTMLElement>("[data-checkout-hosted]");
const payButton = () => document.querySelector<HTMLButtonElement>("[data-checkout-pay]");
const acceptBox = () => document.querySelector<HTMLInputElement>("[data-checkout-accept]");

const setEmail = (value: string) => {
  const field = document.querySelector<HTMLInputElement>("[data-checkout-email]");
  if (field) field.value = value;
};

/** A JSON response, as `fetch` gives one. */
const ok = (body: unknown, status = 201) =>
  Promise.resolve({
    ok: status < 400,
    status,
    json: () => Promise.resolve(body),
    text: () => Promise.resolve(JSON.stringify(body)),
  } as unknown as Response);

/** A refusal, whose body is plain text — which is what axum's `(StatusCode, String)` returns. */
const refusal = (status: number, message: string) =>
  Promise.resolve({
    ok: false,
    status,
    json: () => Promise.reject(new Error("not json")),
    text: () => Promise.resolve(message),
  } as unknown as Response);

/** The bodies `fetch` was called with, parsed, for POSTs only. */
function posted(): Record<string, unknown>[] {
  return fetchMock.mock.calls
    .filter((call) => (call[1] as RequestInit | undefined)?.method === "POST")
    .map((call) => JSON.parse((call[1] as RequestInit).body as string));
}

/** Every URL `fetch` was asked for. */
const urls = () => fetchMock.mock.calls.map((call) => String(call[0]));

beforeEach(() => {
  fetchMock = vi.fn();
  vi.stubGlobal("fetch", fetchMock);
  installStripe();
  FakeStripe.last = null;
});

afterEach(() => {
  // Before the timers go back to real ones: a fake timer is cleared by the fake `clearTimeout`.
  mountGeneration += 1;
  for (const id of mountTimers) clearTimeout(id);
  mountTimers.clear();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  document.body.innerHTML = "";
  // The loader appends Stripe's tag to <head>, which `body.innerHTML` does not clear — and a tag
  // left behind by one test made the next one's "this page loads no Stripe script" assertion fail
  // for a reason that had nothing to do with the page under test.
  for (const tag of document.querySelectorAll('script[src^="https://js.stripe.com"]')) tag.remove();
  (window as unknown as { __everNowCheckout?: unknown }).__everNowCheckout = undefined;
});

// ── Opening the sheet ────────────────────────────────────────────────────────

describe("opening the sheet", () => {
  it("refuses to prepare a payment with no address, and says which one it wants", async () => {
    const client = mount(renderCheckout(PANEL));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(fetchMock).not.toHaveBeenCalled();
    expect(status()).toContain("email address");
    // The sheet still OPENS — the buyer has to be able to see the field they are being asked for.
    expect(document.querySelector<HTMLElement>("[data-checkout]")?.hidden).toBe(false);

    // The control: the same call with an address does reach the API. Without this, "did not
    // fetch" would pass just as well if the script were broken outright.
    fetchMock.mockReturnValueOnce(ok(prepared()));
    setEmail("buyer@example.test");
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    expect(posted()).toHaveLength(1);
  });

  it("sends no address at all when a session is already signed in", async () => {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    // No field is rendered, and no `email` key is sent: the session's address wins, and offering
    // the server a second opinion about who is paying is how money lands on the wrong account.
    expect(document.querySelector("[data-checkout-email]")).toBeNull();
    expect(posted()[0] ?? {}).not.toHaveProperty("email");
  });

  it("echoes the legal versions the page displayed", async () => {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(posted()[0]?.accept).toEqual({ tos: "2026-09-01", privacy: "2026-09-01" });
  });
});

// ── The idempotency key ──────────────────────────────────────────────────────

describe("the idempotency key", () => {
  it("survives an unanswered attempt and is reused on retry", async () => {
    fetchMock.mockReturnValueOnce(Promise.reject(new Error("offline")));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(status()).toContain("don't know");
    expect(status()).toContain("same key");
    const first = client.key();
    expect(first).toBeTruthy();

    fetchMock.mockReturnValueOnce(ok(prepared()));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    const attempts = posted();
    expect(attempts).toHaveLength(2);
    expect(attempts[1]?.idempotency_key).toBe(attempts[0]?.idempotency_key);
    expect(attempts[1]?.idempotency_key).toBe(first);
  });

  it("treats a 5xx exactly like no answer at all", async () => {
    fetchMock.mockReturnValueOnce(ok({ oops: true }, 503));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(status()).toContain("don't know");
    expect(client.key()).toBeTruthy();
  });

  it("retires the key on a definitive refusal, and shows the API's words", async () => {
    fetchMock.mockReturnValueOnce(
      refusal(422, "the minimum next bid here is $105.00 (D80: standing plus 5%)"),
    );
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 100, currency: "USD" });
    await flush();

    expect(status()).toBe("the minimum next bid here is $105.00 (D80: standing plus 5%)");
    // Spent: this request will not be accepted as it stands, so the next attempt is a new one.
    expect(client.key()).toBeNull();
  });

  it("prepares once for one purchase, and again for a different one", async () => {
    fetchMock.mockReturnValue(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));

    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    // Pressing the button twice for the same amount must not authorise the card twice.
    expect(posted()).toHaveLength(1);

    // A changed amount IS a different purchase: a new key, because one key over two bodies is
    // exactly what the API answers 409 to.
    const firstKey = posted()[0]?.idempotency_key;
    client.start({ kind: "bid", seller: "maria", amount_minor: 9_000, currency: "USD" });
    await flush();
    expect(posted()).toHaveLength(2);
    expect(posted()[1]?.idempotency_key).not.toBe(firstKey);
    expect(posted()[1]?.amount_minor).toBe(9_000);
  });
});

// ── What the prepared sheet shows ────────────────────────────────────────────

describe("the prepared sheet", () => {
  /**
   * Opens the sheet against the standard prepared payment, or one patched at the top level.
   *
   * The override exists for the SKUs that carry no `quality` line: the shape a rank claim and an
   * activation put on the wire is the standard one with that field null, and asserting the
   * renderer's behaviour on it needs a payload, not a second mount helper.
   */
  async function open(patch: Record<string, unknown> = {}) {
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), ...patch }));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    return client;
  }

  it("renders the server's figures, not its own arithmetic", async () => {
    await open();
    expect(document.querySelector("[data-checkout-amount]")?.textContent).toBe("$65.00");
    expect(document.querySelector("[data-checkout-fee]")?.textContent).toBe("$3.25");
    expect(document.querySelector("[data-checkout-charged]")?.textContent).toBe("$68.25");
    expect(document.querySelector("[data-checkout-pay-amount]")?.textContent).toBe("$68.25");
  });

  it("shows a purchase's frozen quote and its block-sale terms before the card", async () => {
    fetchMock.mockReturnValueOnce(
      ok({
        ...prepared(),
        quote: {
          offer: "hours:10",
          list_price_minor: 2_900,
          hours: 10,
          block_minutes: 600,
          discount_bps: 1_000,
          price_minor: 26_100,
          buyer_fee_minor: 1_305,
          total_minor: 27_405,
          currency: "USD",
          starts_at: "2026-11-09T09:00:00Z",
          block_is_what_you_bought: "No refunds for unused time; the block is what you bought.",
          billing: {
            mode: "team_rate",
            badge: "Billed as a team",
            sentence: "One team rate per hour of the team's time you book.",
          },
        },
      }),
    );
    const client = mount(renderCheckout({ ...PANEL, kind: "purchase", signedIn: true }));
    client.start({ kind: "purchase", seller: "atlas", offer: "hours:10", currency: "USD" });
    await flush();
    expect(posted()[0]?.offer).toBe("hours:10");
    const quote = document.querySelector<HTMLElement>("[data-checkout-quote]");
    expect(quote?.hidden).toBe(false);
    expect(quote?.textContent).toContain("$29.00/h");
    expect(quote?.textContent).toContain("10 hours");
    expect(quote?.textContent).toContain("10%");
    expect(quote?.textContent).toContain("2026-11-09 09:00 UTC");
    expect(quote?.textContent).toContain("Billed as a team");
    expect(quote?.textContent).toContain("One team rate per hour of the team's time you book.");
    const note = document.querySelector<HTMLElement>("[data-checkout-block-note]");
    expect(note?.hidden).toBe(false);
    expect(note?.textContent).toBe("No refunds for unused time; the block is what you bought.");
  });

  it("keeps the quote and the block-sale terms hidden for a bid, which has no quote", async () => {
    await open();
    expect(document.querySelector<HTMLElement>("[data-checkout-quote]")?.hidden).toBe(true);
    expect(document.querySelector<HTMLElement>("[data-checkout-block-note]")?.hidden).toBe(true);
  });

  it("renders every disclosure the server authored, verbatim", async () => {
    await open();
    const lines = [...document.querySelectorAll("[data-checkout-disclosures] li")].map(
      (item) => item.textContent ?? "",
    );
    const source = prepared().disclosures;
    // D86 (the seller learns the address), D79 (the window, with its number), D89 (the block is
    // the unit), and the lane's own sentence. Each compared to the string the API sent — an
    // assertion on a paraphrase would pass while the page said something else.
    expect(lines).toContain(source.contact);
    expect(lines).toContain(source.refusal_window.text);
    expect(lines).toContain(source.block_is_the_unit);
    expect(lines).toContain(source.authorisation);
    expect(lines).toContain(source.refundability);
    // D93 / AUP 7.3: every checkout saves the card under an off-session mandate, and the page
    // must say so — every one of the three SKUs.
    expect(lines).toContain(source.mandate);
    // D35, the no-quality-warranty line, and it reads FIRST because it frames everything
    // under it. Its position is asserted, not just its presence: this is the sentence the
    // buyer must meet before the money sentences, and a list that appended it last would
    // still "contain" it.
    expect(lines).toContain(source.quality);
    expect(lines[0]).toBe(source.quality);
    // Every line the server sent, and nothing invented: the count is what catches a page
    // that starts rendering a field the API did not author, or drops one it did.
    expect(lines).toHaveLength(7);
  });

  /**
   * The absence case for D35, with the same control discipline the rest of this suite uses.
   *
   * A rank claim and an activation buy no working time, so `quality` is `null` on the wire —
   * and a renderer that printed "null" or an empty `<li>` would put a blank warning where
   * the ruling says a real one belongs on the OTHER SKU. The control is the line that IS
   * rendered: the list demonstrably has content, so the missing quality line is a fact about
   * the payload rather than about an empty list.
   */
  it("renders no quality line when the purchase buys nobody's time", async () => {
    await open({ disclosures: { ...prepared().disclosures, quality: null } });
    const lines = [...document.querySelectorAll("[data-checkout-disclosures] li")].map(
      (item) => item.textContent ?? "",
    );
    expect(lines).toContain(prepared().disclosures.authorisation);
    expect(lines).not.toContain("null");
    expect(lines.every((line) => line.trim() !== "")).toBe(true);
    // The phrase is the SHIPPED wording — D35 §B uses contractions, and
    // asserting the absence of a phrase the copy never says would pass for the wrong reason.
    expect(lines.some((line) => line.includes("doesn't vet sellers"))).toBe(false);
    // Six, not seven: exactly one fewer than the bid above. That is what makes this a control
    // on the missing line rather than an assertion about an empty list.
    expect(lines).toHaveLength(6);
  });

  it("shows the test-mode banner only when the rail says test", async () => {
    await open();
    const banner = document.querySelector<HTMLElement>("[data-checkout-mode]");
    expect(banner?.hidden).toBe(false);
    expect(banner?.textContent).toContain("no real money");

    // The control: a live-mode preparation leaves it hidden. Without this the assertion above
    // would pass on a banner that is simply always shown.
    document.body.innerHTML = "";
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), mode: "live" }));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    expect(document.querySelector<HTMLElement>("[data-checkout-mode]")?.hidden).toBe(true);
  });

  it("mounts a card-only Payment Element in test mode, with the client secret it was given", async () => {
    await open();
    expect(FakeStripe.last?.publishableKey).toBe("pk_test_123");
    expect(FakeStripe.last?.elementsWith).toEqual({ clientSecret: "pi_1_secret_2" });
    // The Element collects NO billing address: Stripe's `auto` default began rendering a required
    // postal-code field the card-only sheet has no use for, so `address: "never"` turns it off. The
    // postal Stripe still demands is supplied at confirm time (see the paying tests).
    expect(FakeStripe.last?.createdWith).toEqual({
      type: "payment",
      config: { layout: "tabs", fields: { billingDetails: { address: "never" } } },
    });
    expect(FakeStripe.last?.element?.mountedAt).toBe("[data-payment-element]");
  });

  it("LIVE mode leaves the Element collecting the billing address (the seam counsel gates)", async () => {
    // The control for the test above: in live mode the address is NOT turned off, because removing
    // it there would silently send a fabricated postal to a real buyer's bank for AVS. A real postal
    // is a counsel-gated decision, so live keeps collecting it in the Element as it does today.
    fetchMock.mockReturnValueOnce(
      ok({ ...prepared(), mode: "live", publishable_key: "pk_live_9" }),
    );
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    expect(FakeStripe.last?.publishableKey).toBe("pk_live_9");
    expect(FakeStripe.last?.createdWith).toEqual({ type: "payment", config: { layout: "tabs" } });
  });
});

// ── Paying ───────────────────────────────────────────────────────────────────

describe("paying", () => {
  async function ready() {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    return client;
  }

  it("will not confirm until the Terms and the Privacy Policy are accepted", async () => {
    await ready();
    payButton()?.click();
    await flush();

    expect(FakeStripe.last?.confirmCalls).toHaveLength(0);
    expect(status()).toContain("agree to the Terms");

    // The control: ticking the box is what unblocks it, so the refusal was the checkbox and not
    // a dead button.
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();
    expect(FakeStripe.last?.confirmCalls).toHaveLength(1);
  });

  it("confirms in place, with the server's return URL", async () => {
    await ready();
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();

    const call = FakeStripe.last?.confirmCalls[0] as Record<string, unknown>;
    expect(call.redirect).toBe("if_required");
    // The return URL is the SERVER's — it carries the read token, which the browser has no way to
    // mint and no business inventing.
    expect((call.confirmParams as Record<string, unknown>).return_url).toBe(prepared().return_url);
    // Card-only Element in test mode collected no address, so every billing field Stripe was told to
    // never render is supplied here — a field set to "never" must be passed at confirm, and Stripe
    // requires the whole address (it names line1/city/state/postal_code/country one at a time). The
    // placeholder is honest: test cards do no real AVS.
    expect((call.confirmParams as Record<string, unknown>).payment_method_data).toEqual({
      billing_details: {
        address: {
          line1: "1 Market Street",
          city: "San Francisco",
          state: "CA",
          postal_code: "94103",
          country: "US",
        },
      },
    });
  });

  it("LIVE mode supplies no fabricated postal at confirm (the Element collected the real one)", async () => {
    // The control for the assertion above. In live mode the Element collects the buyer's real
    // address, so the confirm call must NOT carry a made-up postal — doing so would overwrite a real
    // AVS value with a placeholder.
    fetchMock.mockReturnValueOnce(
      ok({ ...prepared(), mode: "live", publishable_key: "pk_live_9" }),
    );
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();
    const call = FakeStripe.last?.confirmCalls[0] as Record<string, unknown>;
    expect((call.confirmParams as Record<string, unknown>).payment_method_data).toBeUndefined();
  });

  /**
   * 🔴 The central pair. A card accepted by Stripe is not a bid: the account is minted and the
   * bid booked by a verified webhook, and this page only learns about it by asking the server.
   * Each half asserts the other half's words are ABSENT, so neither can pass by saying both.
   */
  it("says AUTHORISED after Stripe accepts, and only says PLACED when the server does", async () => {
    await ready();
    const box = acceptBox();
    if (box) box.checked = true;

    // The server's answer is held open, which is exactly the interval the rule is about: Stripe
    // has taken the card and the webhook has not yet booked anything. Whatever the page says HERE
    // is a claim it is making on its own authority.
    let answer: (response: Response) => void = () => {};
    fetchMock.mockReturnValueOnce(
      new Promise<Response>((resolve) => {
        answer = resolve;
      }),
    );
    payButton()?.click();
    await flush();

    expect(status()).toBe("Payment authorised. Placing your bid.");
    expect(status()).not.toContain("Bid placed");

    // Now the webhook has done its work and the server says so — and only now does the page.
    answer({
      ok: true,
      status: 200,
      json: () => Promise.resolve(checkoutState("booked")),
      text: () => Promise.resolve(""),
    } as unknown as Response);
    await flush();

    expect(status()).toBe("Bid placed.");
  });

  it("shows Stripe's own error text when a card is declined, and offers no fallback for it", async () => {
    const client = await ready();
    if (FakeStripe.last) {
      FakeStripe.last.confirmResult = {
        error: { type: "card_error", code: "card_declined", message: "Your card was declined." },
      };
    }
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();

    expect(status()).toBe("Your card was declined.");
    // A declined card is not a broken Element: sending the buyer to Stripe's page would not help
    // and would imply this page is at fault.
    expect(status()).not.toContain("Stripe's page");
    // Still payable — a second card is the obvious next move.
    expect(client.phase()).toBe("ready");
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
  });

  it("offers the hosted page for the defined unsupported-method errors", async () => {
    await ready();
    if (FakeStripe.last) {
      FakeStripe.last.confirmResult = {
        error: {
          type: "invalid_request_error",
          code: "payment_method_unsupported",
          message: "That payment method cannot be used here.",
        },
      };
    }
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();

    expect(status()).toContain("That payment method cannot be used here.");
    expect(status()).toContain("Stripe's page");
  });

  it("does not claim a payment failed when it simply got no answer", async () => {
    await ready();
    if (FakeStripe.last) FakeStripe.last.confirmThrows = true;
    const box = acceptBox();
    if (box) box.checked = true;
    payButton()?.click();
    await flush();

    expect(status()).toContain("don't know");
    expect(status()).toContain("Do not pay again");
  });
});

// ── The hosted fallback (D83 §2), one test per defined trigger ───────────────

describe("the hosted fallback", () => {
  it("is offered when Stripe's script cannot be loaded", async () => {
    removeStripe();
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    // Before anything is prepared there is nothing to fall back FROM, so the button is hidden —
    // this is the control for every reveal below.
    expect(hostedButton()?.hidden).toBe(true);

    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();
    // The loader appends a <script> that never fires `onload` here; fire its error by hand, which
    // is what a blocked or offline `js.stripe.com` produces.
    const tag = document.querySelector<HTMLScriptElement>('script[src^="https://js.stripe.com"]');
    expect(tag).not.toBeNull();
    tag?.dispatchEvent(new Event("error"));
    await flush();

    expect(hostedButton()?.hidden).toBe(false);
    expect(status()).toContain("could not load");
  });

  /**
   * A publishable key the SDK refuses. `Stripe(key)` THROWS rather than returning null, and an
   * exception from inside the loader's `onload` escapes the promise: it would settle never, and
   * the sheet would sit on "your payment is ready" over an empty box with nothing offered.
   */
  it("is offered when Stripe refuses the publishable key", async () => {
    (window as unknown as { Stripe?: unknown }).Stripe = () => {
      throw new Error("Invalid API Key provided: pk_fake");
    };
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(hostedButton()?.hidden).toBe(false);
    expect(status()).toContain("could not load");
    // And NOT the prepare lane's sentence: the checkout was created, so telling the buyer we do
    // not know whether it was would be a false statement about their money.
    expect(status()).not.toContain("don't know");
    // The pay button stays disabled — there is nothing to pay with.
    expect(payButton()?.hasAttribute("disabled")).toBe(true);
  });

  it("is offered when the Element reports a load error", async () => {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    FakeStripe.last?.element?.fire("loaderror", { error: { message: "Element failed to load." } });
    await flush();
    expect(hostedButton()?.hidden).toBe(false);
    expect(status()).toContain("Element failed to load.");
  });

  it("is offered when the Element never becomes ready", async () => {
    vi.useFakeTimers();
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await vi.advanceTimersByTimeAsync(0);

    vi.advanceTimersByTime(8_000);
    expect(status()).toContain("taking too long");

    // The control: an Element that DOES report ready cancels the timer, so the message above is
    // the timeout firing rather than a message that is always shown.
    document.body.innerHTML = "";
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const second = mount(renderCheckout({ ...PANEL, signedIn: true }));
    second.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await vi.advanceTimersByTimeAsync(0);
    FakeStripe.last?.element?.fire("ready");
    vi.advanceTimersByTime(8_000);
    expect(status()).not.toContain("taking too long");
  });

  it("moves the purchase to Stripe's page when the recovery button is pressed", async () => {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    // Simply available while a payment is pending — no failure required (D83 §2's third trigger).
    expect(hostedButton()?.hidden).toBe(false);

    fetchMock.mockReturnValueOnce(
      ok({ url: "https://checkout.stripe.com/c/pay/cs_test_1", session: "cs_test_1" }, 200),
    );
    hostedButton()?.click();
    await flush();

    const body = posted().at(-1);
    // The SAME checkout row and its read token — the fallback is a replacement under one
    // checkout, not a second purchase.
    expect(body).toEqual({ checkout_id: "01JCHECKOUT", token: "tok-abc" });
    expect(urls().at(-1)).toBe("/v1/checkout/sessions");
  });

  it("does not pretend the fallback happened when the request got no answer", async () => {
    fetchMock.mockReturnValueOnce(ok(prepared()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    fetchMock.mockReturnValueOnce(Promise.reject(new Error("offline")));
    hostedButton()?.click();
    await flush();

    expect(status()).toContain("don't know");
    expect(status()).toContain("one payment either way");
    // Pressable again: the buyer is not stranded on a disabled button.
    expect(hostedButton()?.hasAttribute("disabled")).toBe(false);
  });
});

// ── Ever Pay's rail: the card is taken on its own page ───────────────────────

/**
 * The same preparation from Ever Pay's rail, as its `prepare_intent` fills the two browser
 * fields: its card page's address and its public origin, neither of them anything Stripe's
 * script could use.
 */
function preparedOnEverPay() {
  return {
    ...prepared(),
    rail: "ever-pay",
    client_secret: "https://pay.example.test/p/save-method/cs_01JSESSION",
    publishable_key: "https://pay.example.test",
  };
}

describe("on Ever Pay's rail", () => {
  it("loads no Stripe script and says no card form failed, because Pay goes to Ever Pay's page", async () => {
    removeStripe();
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(document.querySelector('script[src^="https://js.stripe.com"]')).toBeNull();
    expect(status()).not.toContain("could not load");
    expect(status()).toContain("Ever Pay's page");
    expect(document.querySelector<HTMLElement>("[data-payment-element]")?.hidden).toBe(true);
    // Pay is the move, so the recovery button would only be a second copy of it.
    expect(hostedButton()?.hidden).toBe(true);
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
    expect(document.querySelector("[data-checkout-mode]")?.textContent).toContain(
      "on Ever Pay's page",
    );
  });

  it("moves the same checkout to Ever Pay's page when Pay is pressed with the terms agreed", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    // Not agreed yet: nothing moves.
    payButton()?.click();
    await flush();
    expect(urls()).not.toContain("/v1/checkout/sessions");
    expect(status()).toContain("agree to the Terms");

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(
      ok({ url: "https://pay.example.test/p/save-method/cs_02", session: "cs_02" }, 200),
    );
    payButton()?.click();
    await flush();

    expect(urls().at(-1)).toBe("/v1/checkout/sessions");
    // The SAME checkout row and its read token, exactly as the recovery button sends them.
    expect(posted().at(-1)).toEqual({ checkout_id: "01JCHECKOUT", token: "tok-abc" });
    // No Stripe object was ever made: there was no card box to make one for.
    expect(FakeStripe.last).toBeNull();
  });

  it("names Ever Pay's page, not Stripe's, when the move gets no answer", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(Promise.reject(new Error("offline")));
    payButton()?.click();
    await flush();

    expect(status()).toContain("moved to Ever Pay's page");
    expect(status()).not.toContain("Stripe");
    // Pressable again: the buyer is not stranded on a disabled button.
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
  });

  // No card was entered on this page, so a refused move has no payment to wait for. Polling
  // here overwrote the refusal with "Waiting for your bank" and, a minute later, left a dead Pay.
  it("does not wait for a bank when the move is refused, and says how to start again", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(refusal(409, "checkout is `pending` on the `hosted` surface"));
    payButton()?.click();
    await flush();

    expect(status()).toContain("on the `hosted` surface");
    expect(status()).toContain("Reload this page");
    expect(urls().some((url) => url.startsWith("/v1/checkout/intents/"))).toBe(false);
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
  });

  it("says where the purchase is when the browser brings the page back from Ever Pay's", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(
      ok({ url: "https://pay.example.test/p/save-method/cs_02", session: "cs_02" }, 200),
    );
    payButton()?.click();
    await flush();
    expect(status()).toContain("Moving this purchase to Ever Pay's page");

    // The back/forward cache restores the page as it was left.
    const restored = new Event("pageshow");
    Object.defineProperty(restored, "persisted", { value: true });
    window.dispatchEvent(restored);

    expect(status()).toContain("moved to Ever Pay's page");
    expect(status()).toContain("reload this page to start again");
  });

  it("says Pay goes to Ever Pay's page, not that a box is below, when the sheet is opened again", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedOnEverPay()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    const request = { kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" };
    client.start(request);
    await flush();
    client.start(request);
    await flush();

    expect(status()).toContain("Pay takes you to Ever Pay's page");
    expect(status()).not.toContain("box below");
  });
});

// ── A card saved before: no card page ─────────────────────────────────────────

/** Ever Pay's preparation when the signed-in payer already holds an active card. */
function preparedWithSavedCard() {
  return { ...preparedOnEverPay(), client_secret: "saved:visa:4242" };
}

describe("with a card saved before, on Ever Pay's rail", () => {
  it("names the saved card, offers another, and loads no card page or script", async () => {
    removeStripe();
    fetchMock.mockReturnValueOnce(ok(preparedWithSavedCard()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    expect(status()).toContain("Pay uses your saved Visa ending 4242");
    expect(document.querySelector('script[src^="https://js.stripe.com"]')).toBeNull();
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
    expect(hostedButton()?.hidden).toBe(false);
    expect(hostedButton()?.textContent).toBe("Use another card");
  });

  // A returning buyer typed the card again on every purchase, and Ever Pay refused a fourth new
  // card a day: a buyer could buy three times a day. Pay now confirms with the saved card.
  it("pays with the saved card in one request when Pay is pressed with the terms agreed", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedWithSavedCard()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    payButton()?.click();
    await flush();
    expect(urls().some((url) => url.endsWith("/confirm"))).toBe(false);
    expect(status()).toContain("agree to the Terms");

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(ok(checkoutState("booked"), 200));
    fetchMock.mockReturnValue(ok(checkoutState("booked"), 200));
    payButton()?.click();
    await flush();

    const confirm = fetchMock.mock.calls.find((call) => String(call[0]).endsWith("/confirm"));
    expect(String(confirm?.[0])).toBe("/v1/checkout/intents/01JCHECKOUT/confirm");
    const sent = (confirm?.[1] as RequestInit | undefined)?.body;
    expect(JSON.parse(String(sent))).toEqual({ token: "tok-abc" });
    // Never the card page: no hosted move was asked for.
    expect(urls()).not.toContain("/v1/checkout/sessions");
  });

  it("moves to the card page when the buyer chooses another card", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedWithSavedCard()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    fetchMock.mockReturnValueOnce(
      ok({ url: "https://pay.example.test/p/save-method/cs_02", session: "cs_02" }, 200),
    );
    hostedButton()?.click();
    await flush();

    expect(urls().at(-1)).toBe("/v1/checkout/sessions");
    expect(posted().at(-1)).toEqual({ checkout_id: "01JCHECKOUT", token: "tok-abc" });
  });

  it("says the server's refusal and leaves both ways open when the confirm is refused", async () => {
    fetchMock.mockReturnValueOnce(ok(preparedWithSavedCard()));
    const client = mount(renderCheckout({ ...PANEL, signedIn: true }));
    client.start({ kind: "bid", seller: "maria", amount_minor: 6_500, currency: "USD" });
    await flush();

    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(refusal(401, "no live session"));
    payButton()?.click();
    await flush();

    expect(status()).toContain("no live session");
    expect(payButton()?.hasAttribute("disabled")).toBe(false);
    expect(hostedButton()?.hasAttribute("disabled")).toBe(false);
  });
});

// ── /pay/return: the page that knows nothing until it asks ───────────────────

describe("the payment return page", () => {
  function land(query: string): void {
    window.history.replaceState({}, "", `/pay/return${query}`);
  }

  it("polls the server and never trusts the redirect status", async () => {
    land("?checkout=01JCHECKOUT&token=tok-abc&redirect_status=succeeded");
    fetchMock.mockReturnValueOnce(ok(checkoutState("pending"), 200));
    mount(renderReturn());
    await flush();

    // It asked, with the token from the URL, and nothing else.
    expect(urls()).toEqual(["/v1/checkout/intents/01JCHECKOUT?token=tok-abc"]);
    // `redirect_status=succeeded` chose the first sentence; the SERVER's `pending` replaced it.
    expect(status()).toContain("Waiting for your bank");
    expect(status()).not.toContain("Bid placed");
    // And no card code ran: this page loads no Stripe script at all.
    expect(document.querySelector('script[src^="https://js.stripe.com"]')).toBeNull();
  });

  it("says a bid is placed once the server says booked, and names the sign-in link", async () => {
    land("?checkout=01JCHECKOUT&token=tok-abc");
    fetchMock.mockReturnValueOnce(
      ok(checkoutState("booked", { account_created: true, signin_link_sent: true }), 200),
    );
    mount(renderReturn());
    await flush();

    expect(status()).toBe("Bid placed.");
    expect(document.querySelector("[data-checkout-return-note]")?.textContent).toContain(
      "sign-in link",
    );
  });

  it("never puts the domain reference on the page", async () => {
    land("?checkout=01JCHECKOUT&token=tok-abc");
    fetchMock.mockReturnValueOnce(
      ok(checkoutState("booked", { kind: "activation", domain_ref: "01JACCOUNTULID" }), 200),
    );
    mount(renderReturn());
    await flush();

    expect(status()).toBe("Account activated.");
    // D86: the raw account ULID must never be user-visible, and for an activation the domain
    // reference IS the account id. The control is the assertion above — the page did render the
    // booked state, so this absence is not "the page rendered nothing".
    expect(document.body.textContent).not.toContain("01JACCOUNTULID");
  });

  it("states each refusal as the fact it is, and never as money that moved", async () => {
    const cases: [string, Record<string, unknown>, string][] = [
      ["refused", { refusal_reason: "outbid" }, "being released"],
      ["voided", { refusal_reason: "outbid" }, "has been released"],
      ["refunding", {}, "refund has been started"],
      ["refunded", {}, "refunded in full"],
      ["canceled", {}, "Nothing was charged"],
      ["expired", {}, "Nothing was charged"],
    ];
    for (const [state, extra, expected] of cases) {
      document.body.innerHTML = "";
      fetchMock.mockReset();
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(ok(checkoutState(state, extra), 200));
      mount(renderReturn());
      await flush();
      expect(status(), `state ${state}`).toContain(expected);
    }
  });

  it("says nothing at all about a link that names no payment", async () => {
    land("?redirect_status=succeeded");
    mount(renderReturn());
    await flush();

    expect(fetchMock).not.toHaveBeenCalled();
    expect(status()).toContain("does not say which payment");
  });
});

// ── The claim and activation entry forms ─────────────────────────────────────

describe("the entry forms", () => {
  const submit = () =>
    document
      .querySelector("[data-checkout-form]")
      ?.dispatchEvent(new Event("submit", { cancelable: true, bubbles: true }));

  it("sends a claim's tag, board, handle and amount, in minor units", async () => {
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "claim" }));
    mount(
      renderClaimCheckout(
        { tag: "rust", amount: "25.50", market: "agent" },
        { ...PANEL, kind: "claim", signedIn: true, hidden: false },
        true,
      ),
    );
    const handleField = document.querySelector<HTMLInputElement>("[data-checkout-handle]");
    if (handleField) handleField.value = "maria";
    submit();
    await flush();

    expect(posted()[0] ?? {}).toMatchObject({
      kind: "claim",
      tag: "rust",
      market: "agent",
      handle: "maria",
      amount_minor: 2_550,
      currency: "USD",
    });
  });

  it("refuses an amount it cannot read, rather than sending a guess", async () => {
    mount(
      renderClaimCheckout(
        { tag: "rust", amount: "", market: "human" },
        { ...PANEL, kind: "claim", signedIn: true, hidden: false },
        false,
      ),
    );
    const amountField = document.querySelector<HTMLInputElement>("[data-checkout-amount-input]");
    if (amountField) amountField.value = "twenty";
    submit();
    await flush();

    expect(fetchMock).not.toHaveBeenCalled();
    expect(status()).toContain("like 25 or 25.50");
  });

  it("sends an activation with no amount, because the price is not the browser's to choose", async () => {
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "activation" }));
    mount(
      renderActivationCheckout({ ...PANEL, kind: "activation", signedIn: true, hidden: false }),
    );
    submit();
    await flush();

    expect(posted()[0] ?? {}).toMatchObject({ kind: "activation" });
    expect(posted()[0] ?? {}).not.toHaveProperty("amount_minor");
    // No amount field exists to type one into, either.
    expect(document.querySelector("[data-checkout-amount-input]")).toBeNull();
  });
});

describe("an approved trial's entry form (spec 040)", () => {
  it("sends the application and no amount, because the approval froze the price", async () => {
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "trial" }));
    mount(
      renderTrialCheckout({ ...PANEL, kind: "trial", signedIn: true, hidden: false }, "01JTR1A1"),
    );
    document
      .querySelector("[data-checkout-form]")
      ?.dispatchEvent(new Event("submit", { cancelable: true, bubbles: true }));
    await flush();

    expect(posted()[0]).toMatchObject({ kind: "trial", trial_application_id: "01JTR1A1" });
    expect(posted()[0]).not.toHaveProperty("amount_minor");
    expect(document.querySelector("[data-checkout-amount-input]")).toBeNull();
  });
});

// ── The hand-off from a seller's own front (spec 043) ────────────────────────

/**
 * A seller's own front links to the seller's page with `ref` and
 * `return_to`. What is held here is the browser's half, and the same one rule as the rest of this
 * file: the address bar is a claim. The pair is SENT to the API, which validates it; the way back
 * a buyer is offered is built from what the API reports for the checkout, and from nothing else.
 */
describe("the hand-off from a seller's own front", () => {
  const BACK = "https://app.ever.tech/hires/01JDQ3X8F2";
  const LINK = `?ref=etr-01jdq3x8f2-k7m4&return_to=${encodeURIComponent(BACK)}`;
  const PURCHASE: CheckoutPanel = { ...PANEL, kind: "purchase", signedIn: true };
  const buy = (seller = "maria") => ({ kind: "purchase", seller, offer: "hours:10" });

  function at(path: string): void {
    window.history.replaceState({}, "", path);
  }
  const backLink = () => document.querySelector<HTMLAnchorElement>("[data-checkout-back]");
  const backShown = () =>
    document.querySelector<HTMLElement>("[data-checkout-back-wrap]")?.hidden === false;
  /** Where the page was sent, if anywhere. */
  let went: ReturnType<typeof vi.spyOn>;
  let assigned: ReturnType<typeof vi.spyOn>;

  /**
   * The seller's page as the script finds it: the payment sheet, and the market block that says
   * whose page this is (`market/view.ts` renders `data-market` with `data-seller` on every
   * seller's page that can take a payment).
   */
  const sellerPage = (seller = "maria") =>
    `<div data-market data-seller="${seller}"></div>${renderCheckout(PURCHASE)}`;

  beforeEach(() => {
    window.sessionStorage.clear();
    // `replace`, never `assign`: the return page must not stay behind the Back button.
    went = vi.spyOn(window.location, "replace").mockImplementation(() => {});
    assigned = vi.spyOn(window.location, "assign").mockImplementation(() => {});
  });
  afterEach(() => {
    expect(assigned, "the page is never sent on with `assign`").not.toHaveBeenCalled();
    went.mockRestore();
    assigned.mockRestore();
    at("/");
  });

  describe("on the seller's page", () => {
    it("sends the link's reference and return address with a purchase on that seller", async () => {
      at(`/maria${LINK}`);
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();

      expect(posted()[0]).toMatchObject({
        kind: "purchase",
        seller: "maria",
        offer: "hours:10",
        ref: "etr-01jdq3x8f2-k7m4",
        return_to: BACK,
      });
    });

    it("sends neither with a rank claim, which has no seller to go back to", async () => {
      // The control for the test above: the same address, another kind of purchase.
      at(`/claim${LINK}`);
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "claim" }));
      mount(
        renderClaimCheckout(
          { tag: "rust", amount: "25", market: "human" },
          { ...PANEL, kind: "claim", signedIn: true, hidden: false },
          true,
        ),
      );
      document
        .querySelector("[data-checkout-form]")
        ?.dispatchEvent(new Event("submit", { cancelable: true, bubbles: true }));
      await flush();

      expect(posted()[0]).toMatchObject({ kind: "claim", tag: "rust" });
      expect(posted()[0]).not.toHaveProperty("ref");
      expect(posted()[0]).not.toHaveProperty("return_to");
    });

    it("reads `return` as the same thing, and leaves out a reference the API would refuse", async () => {
      at(`/maria?ref=${encodeURIComponent("not a ref!")}&return=${encodeURIComponent(BACK)}`);
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();

      expect(posted()[0]).toMatchObject({ seller: "maria", return_to: BACK });
      // A mistyped link must not stop a purchase: the API answers 422 to a malformed `ref`.
      expect(posted()[0]).not.toHaveProperty("ref");
    });

    it("sends nothing extra from a plain address", async () => {
      at("/maria");
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();

      expect(posted()[0]).not.toHaveProperty("ref");
      expect(posted()[0]).not.toHaveProperty("return_to");
    });

    it("keeps the pair for that seller while the buyer reads on, for an hour, and for no other seller", async () => {
      at(`/maria${LINK}`);
      fetchMock.mockReturnValue(ok({ ...prepared(), kind: "purchase" }));
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();

      // Another page of the same profile, with a plain address: the pair is still sent.
      at("/maria");
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();
      expect(posted()[1]).toMatchObject({ ref: "etr-01jdq3x8f2-k7m4", return_to: BACK });

      // Another seller's page: it is not theirs.
      at("/omar");
      mount(renderCheckout(PURCHASE)).start(buy("omar"));
      await flush();
      expect(posted()[2]).toMatchObject({ seller: "omar" });
      expect(posted()[2]).not.toHaveProperty("ref");
      expect(posted()[2]).not.toHaveProperty("return_to");

      // And after an hour it is nobody's.
      const slot = "ever-now-handoff:maria";
      const kept = JSON.parse(window.sessionStorage.getItem(slot) ?? "{}");
      window.sessionStorage.setItem(
        slot,
        JSON.stringify({ ...kept, at: Date.now() - 61 * 60 * 1000 }),
      );
      at("/maria");
      mount(renderCheckout(PURCHASE)).start(buy());
      await flush();
      expect(posted()[3]).toMatchObject({ seller: "maria" });
      expect(posted()[3]).not.toHaveProperty("return_to");
    });

    it("puts the pair by when the buyer arrives, so one who reads on and comes back still buys with it", async () => {
      // Lands from the seller's own site. Nothing is bought on this page view.
      at(`/maria${LINK}`);
      mount(sellerPage());
      expect(posted()).toHaveLength(0);

      // Reads another page of this site, then comes back to the seller's by a plain link.
      at("/manifesto");
      document.body.innerHTML = "";
      at("/maria");
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      mount(sellerPage()).start(buy());
      await flush();

      expect(posted()[0]).toMatchObject({
        seller: "maria",
        ref: "etr-01jdq3x8f2-k7m4",
        return_to: BACK,
      });
    });

    it("puts nothing by for a seller the buyer did not land on", async () => {
      // The control for the test above: the pair arrived on maria's page, and is not omar's.
      at(`/maria${LINK}`);
      mount(sellerPage());
      at("/omar");
      fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      mount(sellerPage("omar")).start(buy("omar"));
      await flush();

      expect(posted()[0]).toMatchObject({ seller: "omar" });
      expect(posted()[0]).not.toHaveProperty("ref");
      expect(posted()[0]).not.toHaveProperty("return_to");
      // And a page that is nobody's market puts nothing by at all.
      window.sessionStorage.clear();
      at(`/claim${LINK}`);
      mount(renderCheckout(PURCHASE));
      expect(window.sessionStorage.length).toBe(0);
    });

    it("prepares the same purchase without the return address when the API refuses it", async () => {
      at(`/maria?ref=etr-1&return_to=${encodeURIComponent("https://evil.example/")}`);
      fetchMock
        .mockReturnValueOnce(
          refusal(422, "return_not_allowed: the return address is refused: its origin is not one"),
        )
        .mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
      const client = mount(renderCheckout(PURCHASE));
      client.start(buy());
      await flush();
      await flush();

      // Asked twice: once as the link said, once without the address the API would not honour.
      expect(posted()).toHaveLength(2);
      expect(posted()[0]).toMatchObject({ ref: "etr-1", return_to: "https://evil.example/" });
      expect(posted()[1]).toMatchObject({ kind: "purchase", seller: "maria", ref: "etr-1" });
      expect(posted()[1]).not.toHaveProperty("return_to");
      // A new key: the first one answered for a different request.
      expect(posted()[1]?.idempotency_key).not.toBe(posted()[0]?.idempotency_key);
      // The buyer is at the card fields, not reading a refusal about somebody else's link.
      expect(client.phase()).toBe("ready");
      expect(status()).not.toContain("return_not_allowed");
    });

    it("still shows every other refusal, and does not ask twice", async () => {
      at(`/maria${LINK}`);
      fetchMock.mockReturnValueOnce(refusal(422, "the seller is not selling right now"));
      const client = mount(renderCheckout(PURCHASE));
      client.start(buy());
      await flush();

      expect(posted()).toHaveLength(1);
      expect(status()).toBe("the seller is not selling right now");
      expect(client.key()).toBeNull();
    });
  });

  describe("after the payment", () => {
    const HANDED = { return_to: `${BACK}?tab=mine`, return_label: "app.ever.tech" };
    function land(query: string): void {
      at(`/pay/return${query}`);
    }

    it("sends a buyer who had an account back to the front, with the one hint, once the server says booked", async () => {
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(ok(checkoutState("booked", HANDED), 200));
      mount(renderReturn());
      await flush();

      const expected = `${BACK}?tab=mine&ever_now_checkout=booked`;
      expect(went).toHaveBeenCalledTimes(1);
      expect(went).toHaveBeenCalledWith(expected);
      // The link is there too, for a browser that does not follow, and the receipt was offered
      // before the page left.
      expect(backShown()).toBe(true);
      expect(backLink()?.getAttribute("href")).toBe(expected);
      expect(backLink()?.textContent).toBe("Back to app.ever.tech");
      expect(document.querySelector("[data-checkout-receipt]")?.getAttribute("href")).toBe(
        "/receipts/01JCHECKOUT?token=tok-abc",
      );
    });

    it("offers the link and stays when the purchase created the account", async () => {
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(
        ok(
          checkoutState("booked", { ...HANDED, account_created: true, signin_link_sent: true }),
          200,
        ),
      );
      mount(renderReturn());
      await flush();

      // Their next step is the sign-in link in the note: navigating away would hide it.
      expect(went).not.toHaveBeenCalled();
      expect(document.querySelector("[data-checkout-return-note]")?.textContent).toContain(
        "sign-in link",
      );
      expect(backShown()).toBe(true);
      expect(backLink()?.getAttribute("href")).toBe(`${BACK}?tab=mine&ever_now_checkout=booked`);
    });

    it("offers the way back with not_booked when the checkout ended any other way, and goes nowhere", async () => {
      for (const state of ["voided", "refunded", "canceled", "expired"]) {
        document.body.innerHTML = "";
        fetchMock.mockReset();
        went.mockClear();
        land("?checkout=01JCHECKOUT&token=tok-abc&cancelled=1");
        fetchMock.mockReturnValueOnce(ok(checkoutState(state, HANDED), 200));
        mount(renderReturn());
        await flush();

        expect(went, state).not.toHaveBeenCalled();
        expect(backShown(), state).toBe(true);
        expect(backLink()?.getAttribute("href"), state).toBe(
          `${BACK}?tab=mine&ever_now_checkout=not_booked`,
        );
      }
    });

    it("says pending, not booked, when it stops asking about a payment that has not settled", async () => {
      vi.useFakeTimers();
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockImplementation(() => ok(checkoutState("pending", HANDED), 200));
      mount(renderReturn());
      // Nothing is offered while the answer may still change …
      await vi.advanceTimersByTimeAsync(2_000);
      expect(backShown()).toBe(false);
      // … and once the page gives up, the hint is what is true: it does not know.
      await vi.advanceTimersByTimeAsync(2_000 * 31);
      expect(went).not.toHaveBeenCalled();
      expect(backShown()).toBe(true);
      expect(backLink()?.getAttribute("href")).toBe(`${BACK}?tab=mine&ever_now_checkout=pending`);
    });

    it("replaces a hint the address already carried, and adds nothing else", async () => {
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(
        ok(
          checkoutState("expired", {
            // Twice, and once with its name percent-encoded: the front must never read two.
            return_to: `${BACK}?ever_now_checkout=booked&x=1&ever%5Fnow%5Fcheckout=booked#top`,
            return_label: "app.ever.tech",
          }),
          200,
        ),
      );
      mount(renderReturn());
      await flush();

      const href = backLink()?.getAttribute("href") ?? "";
      expect(href).toBe(`${BACK}?x=1&ever_now_checkout=not_booked#top`);
      expect(new URL(href).searchParams.getAll("ever_now_checkout")).toEqual(["not_booked"]);
      // No checkout id, no token, no buyer data rides back with the buyer.
      expect(href).not.toContain("01JCHECKOUT");
      expect(href).not.toContain("tok-abc");
    });

    it("leaves the rest of the front's address exactly as the front wrote it", async () => {
      // Reading a query into pairs and writing it back re-encodes it: `/` becomes `%2F`, `%20`
      // becomes `+`, and a bare `flag` grows an `=`. The front gets back the address it sent.
      for (const [sent, expected] of [
        [
          `${BACK}?next=/a/b&flag&q=a%20b&plus=1+1&e=%C3%A9`,
          `${BACK}?next=/a/b&flag&q=a%20b&plus=1+1&e=%C3%A9&ever_now_checkout=booked`,
        ],
        [`${BACK}`, `${BACK}?ever_now_checkout=booked`],
        [`${BACK}?`, `${BACK}?ever_now_checkout=booked`],
        [`${BACK}#/route?x=1`, `${BACK}?ever_now_checkout=booked#/route?x=1`],
        [`${BACK}?a=1&&b=%zz`, `${BACK}?a=1&&b=%zz&ever_now_checkout=booked`],
        ["https://app.ever.tech", "https://app.ever.tech/?ever_now_checkout=booked"],
      ] as const) {
        document.body.innerHTML = "";
        fetchMock.mockReset();
        went.mockClear();
        window.sessionStorage.clear();
        land("?checkout=01JCHECKOUT&token=tok-abc");
        fetchMock.mockReturnValueOnce(
          ok(checkoutState("booked", { return_to: sent, return_label: "app.ever.tech" }), 200),
        );
        mount(renderReturn());
        await flush();

        expect(backLink()?.getAttribute("href"), sent).toBe(expected);
        expect(went, sent).toHaveBeenCalledWith(expected);
      }
    });

    it("goes back once: the same checkout opened again stays, with the receipt and the link", async () => {
      const booked = () => ok(checkoutState("booked", HANDED), 200);
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(booked());
      mount(renderReturn());
      await flush();
      expect(went).toHaveBeenCalledTimes(1);

      // The buyer comes back to this address: a reload, or the page opened again in the tab.
      document.body.innerHTML = "";
      went.mockClear();
      fetchMock.mockReturnValueOnce(booked());
      mount(renderReturn());
      await flush();

      expect(went).not.toHaveBeenCalled();
      expect(status()).toBe("Bid placed.");
      expect(backShown()).toBe(true);
      expect(backLink()?.getAttribute("href")).toBe(`${BACK}?tab=mine&ever_now_checkout=booked`);
      expect(document.querySelector("[data-checkout-receipt]")?.getAttribute("href")).toBe(
        "/receipts/01JCHECKOUT?token=tok-abc",
      );
      expect(document.querySelector<HTMLElement>("[data-checkout-receipt-wrap]")?.hidden).toBe(
        false,
      );

      // The control: another checkout is its own first time.
      document.body.innerHTML = "";
      land("?checkout=01JANOTHER&token=tok-def");
      fetchMock.mockReturnValueOnce(booked());
      mount(renderReturn());
      await flush();
      expect(went).toHaveBeenCalledTimes(1);
    });

    it("shows the link and does not send a browser that cannot remember having gone", async () => {
      // Storage that refuses, as a browser with site data blocked does. Lifted again by the
      // suite's own `unstubAllGlobals`.
      const refuse = () => {
        throw new Error("storage is blocked");
      };
      vi.stubGlobal("sessionStorage", { getItem: refuse, setItem: refuse });
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(ok(checkoutState("booked", HANDED), 200));
      mount(renderReturn());
      await flush();

      expect(went).not.toHaveBeenCalled();
      expect(status()).toBe("Bid placed.");
      expect(backShown()).toBe(true);
      expect(backLink()?.getAttribute("href")).toBe(`${BACK}?tab=mine&ever_now_checkout=booked`);
    });

    it("offers nothing the server did not report, whatever the address bar says", async () => {
      // An edited return address: the page's own query is not where the way back comes from.
      land(
        `?checkout=01JCHECKOUT&token=tok-abc&return_to=${encodeURIComponent("https://evil.example/")}` +
          `&return=${encodeURIComponent("https://evil.example/")}`,
      );
      fetchMock.mockReturnValueOnce(
        ok(checkoutState("booked", { return_to: null, return_label: null }), 200),
      );
      mount(renderReturn());
      await flush();

      expect(status()).toBe("Bid placed.");
      expect(went).not.toHaveBeenCalled();
      expect(backShown()).toBe(false);
      expect(backLink()?.getAttribute("href")).toBe("");
      expect(document.body.innerHTML).not.toContain("evil.example");
    });

    it("follows and links nothing but https, whatever the state read carried", async () => {
      // The API validates the address when it is stored and again when it is read. This is the
      // page's own floor under that: a value of another scheme is neither linked nor followed.
      for (const address of [
        "javascript:alert(1)",
        "http://app.ever.tech/hires/1",
        "data:text/html,x",
      ]) {
        document.body.innerHTML = "";
        fetchMock.mockReset();
        went.mockClear();
        land("?checkout=01JCHECKOUT&token=tok-abc");
        fetchMock.mockReturnValueOnce(
          ok(checkoutState("booked", { return_to: address, return_label: "app.ever.tech" }), 200),
        );
        mount(renderReturn());
        await flush();

        expect(status(), address).toBe("Bid placed.");
        expect(went, address).not.toHaveBeenCalled();
        expect(backShown(), address).toBe(false);
        expect(backLink()?.getAttribute("href"), address).toBe("");
      }
    });

    it("names the front as text, never as markup", async () => {
      land("?checkout=01JCHECKOUT&token=tok-abc");
      fetchMock.mockReturnValueOnce(
        ok(
          checkoutState("expired", {
            return_to: BACK,
            return_label: '<img src=x onerror="alert(1)">',
          }),
          200,
        ),
      );
      mount(renderReturn());
      await flush();

      expect(backLink()?.querySelector("img")).toBeNull();
      expect(backLink()?.textContent).toBe('Back to <img src=x onerror="alert(1)">');
    });
  });

  it("goes back from the seller's page too, once the server says booked", async () => {
    // The in-page sheet: the same poll, the same rule.
    at(`/maria${LINK}`);
    fetchMock.mockReturnValueOnce(ok({ ...prepared(), kind: "purchase" }));
    mount(renderCheckout(PURCHASE)).start(buy());
    await flush();
    const box = acceptBox();
    if (box) box.checked = true;
    fetchMock.mockReturnValueOnce(
      ok(
        checkoutState("booked", {
          kind: "purchase",
          return_to: BACK,
          return_label: "app.ever.tech",
        }),
        200,
      ),
    );
    payButton()?.click();
    await flush();

    expect(status()).toBe("Time booked.");
    expect(went).toHaveBeenCalledWith(`${BACK}?ever_now_checkout=booked`);
    expect(backLink()?.textContent).toBe("Back to app.ever.tech");
  });
});
