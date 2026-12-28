// SPDX-License-Identifier: Apache-2.0
/**
 * The live script's half of a fixed-price purchase (spec 037): "Take it now" on the direct lane.
 *
 * The REAL `live/market.js` runs against the REAL panel markup; only `fetch` and `EventSource` are
 * substituted. What matters is money: one key per purchase, reused on a retry nobody answered and
 * spent on an answer, a sold offer's button that stays disabled, and refusals in a buyer's words
 * that say nothing was charged.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { renderMarket } from "./market/view";
import type { FixedPriceMarket } from "./server/market";

const MARKET = readFileSync(join(import.meta.dirname, "live", "market.js"), "utf8");

class FakeEventSource extends EventTarget {
  static last: FakeEventSource | null = null;
  constructor(readonly url: string) {
    super();
    FakeEventSource.last = this;
  }
  emit(name: string, data: unknown): void {
    const message = new Event(name) as Event & { data: string };
    message.data = JSON.stringify(data);
    this.dispatchEvent(message);
  }
}

const SLOT = { start: "2026-11-09T09:00:00Z", end: "2026-11-09T19:00:00Z" };

const FIXED: FixedPriceMarket = {
  seller: "atlas",
  mode: "fixed_price",
  listing_mode: "fixed_price",
  currency: "USD",
  list_price_minor: 2_900,
  block_nanos: 3_600_000_000_000,
  buyer_fee_bps: 500,
  slot: SLOT,
  offers: [
    {
      offer: "hours:10",
      hours: 10,
      block_minutes: 600,
      discount_bps: 1_000,
      price_minor: 26_100,
      currency: "USD",
      charged_at_price_minor: 27_405,
      available: true,
      reason: null,
      slot: SLOT,
    },
  ],
};

let fetchMock: ReturnType<typeof vi.fn>;

/** A response as `fetch` gives one; the purchase path reads `text()`. */
const answer = (status: number, body: unknown) =>
  Promise.resolve({
    status,
    text: () => Promise.resolve(typeof body === "string" ? body : JSON.stringify(body)),
  } as unknown as Response);

const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

function mount(market: FixedPriceMarket = FIXED) {
  document.body.innerHTML = renderMarket(market);
  new Function(MARKET)();
}

const press = () =>
  document
    .querySelector("[data-purchase-form]")
    ?.dispatchEvent(new Event("submit", { cancelable: true }));
const button = () => document.querySelector<HTMLButtonElement>("[data-purchase-submit]");
const status = () => document.querySelector("[data-purchase-status]")?.textContent ?? "";
const bodies = () =>
  fetchMock.mock.calls.map((call) => JSON.parse((call[1] as RequestInit).body as string));

beforeEach(() => {
  FakeEventSource.last = null;
  (globalThis as unknown as { EventSource: unknown }).EventSource = FakeEventSource;
  fetchMock = vi.fn();
  globalThis.fetch = fetchMock as unknown as typeof fetch;
});

afterEach(() => {
  document.body.innerHTML = "";
  vi.restoreAllMocks();
});

describe("taking an offer on the direct lane", () => {
  it("enables the button, then posts the offer, a key and the total this page showed", async () => {
    mount();
    expect(button()?.hasAttribute("disabled")).toBe(false);
    fetchMock.mockReturnValueOnce(
      answer(201, { outcome: "won", slot: SLOT, charged_minor: 27_405 }),
    );
    press();
    await flush();
    const [url] = fetchMock.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("/v1/sellers/atlas/purchases");
    const [body] = bodies();
    expect(body.offer).toBe("hours:10");
    expect(body.max_total_minor).toBe(27_405);
    expect(String(body.idempotency_key)).toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
    expect(status()).toContain("Charged $274.05");
    // Bought: a second press cannot be a second purchase.
    expect(button()?.hasAttribute("disabled")).toBe(true);
  });

  it("works where randomUUID does not exist (a self-host over plain HTTP)", async () => {
    vi.spyOn(crypto, "randomUUID").mockImplementation(() => {
      throw new TypeError("crypto.randomUUID is not a function");
    });
    mount();
    fetchMock.mockReturnValueOnce(answer(201, { outcome: "won", charged_minor: 27_405 }));
    press();
    await flush();
    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("reuses the key after an unanswered attempt, and spends it on a refusal", async () => {
    mount();
    fetchMock.mockReturnValueOnce(Promise.reject(new Error("offline")));
    press();
    await flush();
    expect(status()).toContain("Retrying here is safe");
    expect(button()?.hasAttribute("disabled")).toBe(false);

    fetchMock.mockReturnValueOnce(answer(503, "busy"));
    press();
    await flush();

    fetchMock.mockReturnValueOnce(
      answer(200, { outcome: "rejected", reason: "the seller is not selling right now" }),
    );
    press();
    await flush();
    expect(status()).toBe(
      "Not bought: the seller is not selling right now. Nothing has been charged.",
    );

    fetchMock.mockReturnValueOnce(answer(201, { outcome: "won", charged_minor: 27_405 }));
    press();
    await flush();

    const keys = bodies().map((body) => body.idempotency_key);
    // The network error and the 5xx re-ask about the same purchase; the refusal spent its key.
    expect(keys[0]).toBe(keys[1]);
    expect(keys[1]).toBe(keys[2]);
    expect(keys[3]).not.toBe(keys[2]);
  });

  it("says a raised price in a buyer's words, never the API's", async () => {
    mount();
    fetchMock.mockReturnValueOnce(
      answer(
        409,
        "price_changed: this purchase now costs 30450 (minor units), more than the max_total_minor 27405 you sent",
      ),
    );
    press();
    await flush();
    expect(status()).toBe(
      "The price changed since this page loaded. Nothing was bought. Reload to see the new price.",
    );
    expect(status()).not.toContain("minor units");
  });

  it("says a 402 and an unknown refusal without the API's text, and that nothing was charged", async () => {
    mount();
    fetchMock.mockReturnValueOnce(answer(402, "Prepare one with POST /v1/checkout/intents"));
    press();
    await flush();
    expect(status()).toContain("paid for with a card here on the page");
    expect(status()).not.toContain("/v1/");

    fetchMock.mockReturnValueOnce(answer(409, "idempotency_mismatch: key spent"));
    press();
    await flush();
    expect(status()).toBe(
      "That purchase was not accepted (error 409). Nothing has been charged. Reload the page and try again.",
    );
  });

  it("keeps a lost answer retryable under its own key, even after the sale arrives on the stream", async () => {
    mount();
    fetchMock.mockReturnValueOnce(Promise.reject(new Error("504 from a proxy")));
    press();
    await flush();
    // The sale went through; the stream says so before the buyer retries.
    FakeEventSource.last?.emit("time.slot_won", { seller: "atlas" });
    expect(button()?.hasAttribute("disabled")).toBe(false);
    fetchMock.mockReturnValueOnce(answer(200, { outcome: "won", charged_minor: 27_405 }));
    press();
    await flush();
    const keys = bodies().map((body) => body.idempotency_key);
    expect(keys).toHaveLength(2);
    expect(keys[1]).toBe(keys[0]);
    expect(status()).toContain("You took this offer");
  });

  it("disables every offer when a sale lands, so no start this page printed is bought stale", async () => {
    mount();
    expect(button()?.hasAttribute("disabled")).toBe(false);
    FakeEventSource.last?.emit("time.slot_won", { seller: "atlas" });
    expect(button()?.hasAttribute("disabled")).toBe(true);
    // A refusal answered later does not re-enable it.
    fetchMock.mockReturnValueOnce(answer(422, "no"));
    press();
    await flush();
    expect(fetchMock).not.toHaveBeenCalled();
  });
});
