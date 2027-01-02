// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the market client (`src/live/market.js`, shipped minified as `public/market.js`).
 *
 * Same discipline as `live.test.ts`: the script's job is a DOM effect plus one fetch, so the
 * tests drive a real DOM built by the REAL view renderer — fixture JSON through
 * `renderMarket()` — and substitute only the transports: `EventSource` (frames in the wire shape
 * the Rust SSE handler emits) and `fetch` (responses in the bid contract's shape). Substituting
 * the sockets is fair; substituting the DOM or the markup would not be.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { renderMarket } from "./market/view";
import type { AuctionMarket } from "./server/market";

const MARKET = readFileSync(join(import.meta.dirname, "live", "market.js"), "utf8");

/** The minimum a real `EventSource` gives the script, and nothing more. */
class FakeEventSource extends EventTarget {
  static last: FakeEventSource | null = null;
  readonly url: string;

  constructor(url: string) {
    super();
    this.url = url;
    FakeEventSource.last = this;
  }

  emit(name: string, data: unknown): void {
    const message = new Event(name) as Event & { data: string };
    message.data = JSON.stringify(data);
    this.dispatchEvent(message);
  }

  fail(): void {
    this.dispatchEvent(new Event("error"));
  }
}

type MarketClient = {
  patch: (type: string, payload: Record<string, unknown>) => boolean;
  formatMoney: (minor: number, currency: string) => string;
  isStale: () => boolean;
  pendingKey: () => string | null;
};

const AUCTION: AuctionMarket = {
  seller: "maria",
  mode: "auction",
  auction: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
  floor_minor: 6_000,
  currency: "USD",
  leader_amount_minor: 7_200,
  minimum_next_bid_minor: 7_560,
  scheduled_close: "2026-09-01T13:45:00Z",
  hard_cap: "2026-09-01T14:00:00Z",
  slot: { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" },
};

function mount(market: AuctionMarket = AUCTION): MarketClient {
  document.body.innerHTML = renderMarket(market);
  // Evaluate the real source rather than a copy, so the test cannot pass against something that
  // has drifted from what ships. The minified artefact is checked by its own build step.
  new Function(MARKET)();
  return (window as unknown as { __everNowMarket: MarketClient }).__everNowMarket;
}

/** Lets the submit handler's fetch promise chain settle. */
const flush = () => new Promise((resolve) => setTimeout(resolve, 0));

const submit = () => {
  document
    .querySelector("[data-bid-form]")
    ?.dispatchEvent(new Event("submit", { cancelable: true }));
};

const setAmount = (value: string) => {
  const input = document.querySelector<HTMLInputElement>("[name=amount]");
  if (input) input.value = value;
};

const statusText = () => document.querySelector("[data-bid-status]")?.textContent ?? "";

/** The bodies fetch was called with, parsed. */
function sentBodies(mock: ReturnType<typeof vi.fn>): Record<string, unknown>[] {
  return mock.mock.calls.map((call) => JSON.parse((call[1] as RequestInit).body as string));
}

const ok = (body: Record<string, unknown>, status = 200) =>
  Promise.resolve({ status, json: () => Promise.resolve(body) });

beforeEach(() => {
  FakeEventSource.last = null;
  (globalThis as unknown as { EventSource: unknown }).EventSource = FakeEventSource;
  vi.restoreAllMocks();
});

describe("the market client, live half", () => {
  it("subscribes to this seller's topic", () => {
    mount();
    expect(FakeEventSource.last?.url).toBe(`/rt/sse?topics=${encodeURIComponent("seller/maria")}`);
  });

  /**
   * 🔴 Patch in place: a leading-bid event writes new values into the nodes that already exist.
   * Node identity and document order are asserted, not inferred — "the number changed" is easy;
   * "and nothing moved" is the invariant.
   */
  it("patches a bid_leading event into the existing nodes without reordering anything", () => {
    mount();
    const leader = document.querySelector("[data-leader]");
    const factsBefore = [...document.querySelectorAll(".market-facts .fact")];

    FakeEventSource.last?.emit("auction.bid_leading", {
      amount_minor: 8_000,
      currency: "USD",
      minimum_next_bid_minor: 8_400,
      scheduled_close: "2026-09-01T13:50:00Z",
    });

    // The same node, holding the new value — not a new node holding it.
    expect(document.querySelector("[data-leader]")).toBe(leader);
    expect(leader?.textContent).toBe("$80.00");
    expect(document.querySelector("[data-min-bid]")?.textContent).toBe("$84.00");
    expect(document.querySelector("[data-close]")?.textContent).toBe("2026-09-01 13:50 UTC");
    // The rows themselves have not moved or been replaced: same nodes, same order, by identity.
    const factsAfter = [...document.querySelectorAll(".market-facts .fact")];
    expect(factsAfter.length).toBe(factsBefore.length);
    expect(factsAfter.every((fact, index) => fact === factsBefore[index])).toBe(true);
    // The form's validation floor follows the auction.
    expect(document.querySelector("[data-bid-form]")?.getAttribute("data-min-minor")).toBe("8400");
  });

  /** A soft-close extension slides the slot; the commitment on screen must slide with it (D36). */
  it("patches a slid slot datetime in place", () => {
    const client = mount();
    client.patch("auction.bid_leading", {
      amount_minor: 8_000,
      slot: { start: "2026-09-01T15:10:00Z", end: "2026-09-01T16:10:00Z" },
    });
    expect(document.querySelector("[data-slot-range]")?.textContent).toBe(
      "2026-09-01 15:10–16:10 UTC",
    );
  });

  it("offers a refresh for a structural change instead of patching structure", () => {
    mount();
    FakeEventSource.last?.emit("time.slot_won", {
      amount_minor: 9_000,
      currency: "USD",
      slot: { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" },
    });

    // The auction markup is still intact — no structural rewrite from the stream…
    expect(document.querySelector("[data-leader]")).not.toBeNull();
    // …and the change is offered as a button, never performed as a reload under the buyer.
    expect(document.querySelector(".refresh-notice")?.textContent).toMatch(/refresh/i);
  });

  it("does not say that the slot on the page was sold when a trial was", () => {
    mount();
    FakeEventSource.last?.emit("time.slot_won", { seller: "atlas", sale_type: "trial" });
    const notice = document.querySelector(".refresh-notice")?.textContent;
    expect(notice).toContain("Some of this seller's time was just taken");
    expect(notice).not.toContain("This slot was just sold");
  });

  it("labels the page stale when the stream drops, exactly like the board", () => {
    const client = mount();
    expect(client.isStale()).toBe(false);

    FakeEventSource.last?.fail();

    expect(client.isStale()).toBe(true);
    const note = document.querySelector(".stale-note");
    expect(note?.textContent).toMatch(/showing values as of/);
    // UTC, 24-hour — the same clock as every other stamp on the site (D36). This printed the
    // reader's local 12-hour time ("as of 09:26 PM") beside UTC kickers and UTC slot windows.
    expect(note?.textContent).toMatch(/as of [0-9]{2}:[0-9]{2} UTC$/);
    expect(note?.getAttribute("role")).toBe("status");
  });

  /**
   * `sys.stale` (the server cannot vouch for the stream yet) labels the page like a dropped
   * stream. Nothing reloads here on any frame — a reload eats a bid mid-typing — and the control
   * is the resync, which offers the refresh rather than doing it.
   */
  it("labels the page on sys.stale and offers nothing to reload", () => {
    const client = mount();
    const reload = vi.spyOn(location, "reload").mockImplementation(() => {});
    try {
      FakeEventSource.last?.emit("sys.stale", { reason: "not_listening" });

      expect(client.isStale()).toBe(true);
      expect(document.querySelector(".stale-note")?.textContent).toMatch(/showing values as of/);
      expect(document.querySelector(".refresh-notice")).toBeNull();

      FakeEventSource.last?.emit("sys.resync", { skipped: null });
      expect(document.querySelector(".refresh-notice")).not.toBeNull();
      expect(reload).not.toHaveBeenCalled();
    } finally {
      reload.mockRestore();
    }
  });

  it("drops a malformed frame instead of rendering it", () => {
    mount();
    const before = document.querySelector("[data-leader]")?.textContent;

    const message = new Event("auction.bid_leading") as Event & { data: string };
    message.data = "{not json";
    FakeEventSource.last?.dispatchEvent(message);

    expect(document.querySelector("[data-leader]")?.textContent).toBe(before);
  });
});

describe("the market client, money half", () => {
  it("enables the shipped-disabled submit button once it can attach the idempotency key", () => {
    mount();
    expect(document.querySelector("[data-bid-submit]")?.hasAttribute("disabled")).toBe(false);
  });

  it("POSTs a bid with integer minor units and a fresh idempotency key", async () => {
    const fetchMock = vi.fn(() =>
      ok({
        outcome: "leading",
        charged_minor: 8_000,
        scheduled_close: "2026-09-01T13:50:00Z",
        hard_cap: "2026-09-01T14:00:00Z",
        slot: AUCTION.slot,
      }),
    );
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    mount();

    setAmount("80");
    submit();
    await flush();

    expect(fetchMock).toHaveBeenCalledTimes(1);
    // The inferred mock signature is zero-arg (the implementation ignores its inputs), so the
    // recorded call is widened before reading the URL out of it.
    const [calledUrl] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(calledUrl).toBe("/v1/sellers/maria/bids");
    const [body] = sentBodies(fetchMock);
    expect(body).toMatchObject({ amount_minor: 8_000, currency: "USD" });
    expect(String(body?.idempotency_key)).toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
    // The outcome names the close and the disclosed cap — the buyer knows when this ends.
    expect(statusText()).toContain("You lead");
    expect(statusText()).toContain("2026-09-01 13:50 UTC");
    expect(statusText()).toContain("no later than 2026-09-01 14:00 UTC");
  });

  it("confirms a won slot with the exact datetimes (D36 reaches the receipt)", async () => {
    globalThis.fetch = vi.fn(() =>
      ok({
        outcome: "won",
        charged_minor: 6_300,
        slot: { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" },
      }),
    ) as unknown as typeof fetch;
    mount();

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toContain("You won this slot");
    expect(statusText()).toContain("2026-09-01 15:00–16:00 UTC");
    expect(statusText()).toContain("$63.00");
  });

  /**
   * 🔴 The idempotency-key lifecycle — the entire reason the key exists. No answer from the
   * network means the server may or may not hold the bid, so the attempt is NOT over: the page
   * says so honestly, and the retry re-sends the SAME key. Only a definitive answer ends the
   * attempt and lets the next submission mint a new key.
   */
  it("reuses the same idempotency key on retry after a network error, and only then rotates", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("network down"))
      .mockImplementationOnce(() =>
        ok({
          outcome: "leading",
          charged_minor: 8_000,
          scheduled_close: "2026-09-01T13:50:00Z",
          hard_cap: "2026-09-01T14:00:00Z",
        }),
      )
      .mockImplementationOnce(() => ok({ outcome: "rejected", reason: "below minimum" }));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const client = mount();

    // Attempt 1: the network gives no answer. Honest message, attempt stays open.
    setAmount("80");
    submit();
    await flush();
    expect(statusText()).toMatch(/check your bids before retrying/i);
    expect(client.pendingKey()).not.toBeNull();

    // Retry: SAME key — this re-asks about the same bid rather than placing a second one.
    submit();
    await flush();
    const bodies = sentBodies(fetchMock);
    expect(bodies).toHaveLength(2);
    expect(bodies[1]?.idempotency_key).toBe(bodies[0]?.idempotency_key);
    // A definitive answer closes the attempt.
    expect(client.pendingKey()).toBeNull();

    // A new submission is a new attempt with a new key.
    setAmount("90");
    submit();
    await flush();
    const after = sentBodies(fetchMock);
    expect(after).toHaveLength(3);
    expect(after[2]?.idempotency_key).not.toBe(after[0]?.idempotency_key);
  });

  /**
   * The answer to a bid that DID reach the server is lost; before the buyer
   * retries, the live feed patches in the bid's own lead, which raises the minimum next bid past
   * the very amount they are retrying. The retry re-asks about that attempt — same key, same
   * amount — so the client-side minimum must not refuse it: refusing would leave the buyer on
   * "we don't know" with the one safe action blocked (the e2e `idempotent-retry` spec, whenever the
   * frame beat the click). The controls: a NEW attempt below the raised minimum, and a changed
   * amount below it on the unresolved attempt — a different bid, not the retry — are still refused
   * without touching the network.
   */
  it("retries an unanswered attempt even after the live feed raised the minimum past it", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("the answer was lost"))
      .mockImplementationOnce(() =>
        ok({
          outcome: "leading",
          charged_minor: 8_400,
          scheduled_close: "2026-09-01T13:50:00Z",
          hard_cap: "2026-09-01T14:00:00Z",
        }),
      );
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const client = mount();

    setAmount("80");
    submit();
    await flush();
    expect(statusText()).toMatch(/check your bids before retrying/i);
    expect(client.pendingKey()).not.toBeNull();

    // The page's own lead arrives on the live feed: the minimum is now $84.00, above $80.
    FakeEventSource.last?.emit("auction.bid_leading", {
      amount_minor: 8_000,
      currency: "USD",
      minimum_next_bid_minor: 8_400,
      scheduled_close: "2026-09-01T13:50:00Z",
    });
    expect(document.querySelector("[data-bid-form]")?.getAttribute("data-min-minor")).toBe("8400");

    // Control: a CHANGED amount on the unresolved attempt is a new bid, and below the minimum.
    setAmount("81");
    submit();
    await flush();
    expect(statusText()).toContain("$84.00");
    expect(fetchMock).toHaveBeenCalledTimes(1);

    // The retry of the attempt itself goes out, under the same key, and is answered.
    setAmount("80");
    submit();
    await flush();
    const bodies = sentBodies(fetchMock);
    expect(bodies).toHaveLength(2);
    expect(bodies[1]?.idempotency_key).toBe(bodies[0]?.idempotency_key);
    expect(bodies[1]?.amount_minor).toBe(8_000);
    expect(statusText()).toContain("You lead");
    expect(client.pendingKey()).toBeNull();

    // Control: with no attempt unresolved, $80 under an $84 minimum is refused as before.
    submit();
    await flush();
    expect(statusText()).toContain("$84.00");
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });

  /**
   * Spec 033: a CHANGED amount on an unanswered attempt is a different bid,
   * and goes out under a key of its own. Re-sending the unanswered attempt's key with the
   * new amount would be refused by the server with a 409 — a key spent on a different bid. The control
   * is the test above: the same amount re-sends the same key.
   */
  it("sends a changed amount on an unanswered attempt under a new key", async () => {
    const fetchMock = vi
      .fn()
      .mockRejectedValueOnce(new TypeError("the answer was lost"))
      .mockImplementationOnce(() =>
        ok({
          outcome: "leading",
          charged_minor: 9_450,
          scheduled_close: "2026-09-01T13:50:00Z",
          hard_cap: "2026-09-01T14:00:00Z",
        }),
      );
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const client = mount();

    setAmount("80");
    submit();
    await flush();
    expect(client.pendingKey()).not.toBeNull();

    setAmount("90");
    submit();
    await flush();
    const bodies = sentBodies(fetchMock);
    expect(bodies).toHaveLength(2);
    expect(bodies[1]?.amount_minor).toBe(9_000);
    expect(bodies[1]?.idempotency_key).not.toBe(bodies[0]?.idempotency_key);
    expect(statusText()).toContain("You lead");
  });

  /** A 5xx is not an answer about the bid: same treatment as no answer at all. */
  it("keeps the attempt open on a 5xx, because the server's state is unknown", async () => {
    const fetchMock = vi.fn(() => ok({}, 502));
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    const client = mount();

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toMatch(/check your bids/i);
    expect(client.pendingKey()).not.toBeNull();
  });

  it("renders a rejection's reason and ends the attempt", async () => {
    globalThis.fetch = vi.fn(() =>
      ok(
        { outcome: "rejected", reason: "a bid equal to the standing bid does not displace it" },
        409,
      ),
    ) as unknown as typeof fetch;
    const client = mount();

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toContain("does not displace");
    expect(client.pendingKey()).toBeNull();
  });

  it("refuses a malformed or below-minimum amount without touching the network", async () => {
    const fetchMock = vi.fn();
    globalThis.fetch = fetchMock as unknown as typeof fetch;
    mount();

    setAmount("eighty");
    submit();
    await flush();
    expect(statusText()).toMatch(/like 25 or 25\.50/);

    setAmount("10.999");
    submit();
    await flush();
    expect(statusText()).toMatch(/like 25 or 25\.50/);

    // Below the auction's minimum next bid ($75.60): refused as a courtesy, named with the number.
    setAmount("70");
    submit();
    await flush();
    expect(statusText()).toContain("$75.60");

    expect(fetchMock).not.toHaveBeenCalled();
  });

  /**
   * 🔴 Element mode: the bid form stops being a money lane and becomes a hand-off.
   *
   * Under a real rail this POST would book a hold with no payment behind it — the API answers
   * `402` — so the form's job ends at handing the amount to the checkout client. The assertion
   * that no fetch happened is the important half, and it carries its control: the SAME click on
   * the same markup in direct mode does POST.
   */
  it("hands a bid to the checkout instead of posting it, when the deployment takes cards", () => {
    const client = mount();
    const started: Record<string, unknown>[] = [];
    (window as unknown as { __everNowCheckout: unknown }).__everNowCheckout = {
      start: (request: Record<string, unknown>) => started.push(request),
    };
    const form = document.querySelector("[data-bid-form]");
    form?.setAttribute("data-checkout-mode", "element");
    const fetchMock = vi.fn();
    vi.stubGlobal("fetch", fetchMock);

    setAmount("80");
    submit();

    expect(fetchMock).not.toHaveBeenCalled();
    expect(started).toEqual([
      { kind: "bid", seller: "maria", amount_minor: 8_000, currency: "USD" },
    ]);
    // The key stays the checkout's to mint: two owners of one idempotency-key lifecycle is how a
    // buyer ends up authorised twice for one bid.
    expect(client.pendingKey()).toBeNull();

    // The control: direct mode, same click, and it posts.
    form?.setAttribute("data-checkout-mode", "direct");
    fetchMock.mockReturnValueOnce(ok({ outcome: "leading", charged_minor: 8_400 }));
    submit();
    expect(fetchMock).toHaveBeenCalledTimes(1);

    (window as unknown as { __everNowCheckout?: unknown }).__everNowCheckout = undefined;
    vi.unstubAllGlobals();
  });

  /**
   * A page rendered while the direct lane was open, clicked after it closed. Nothing was taken —
   * `402` refuses before the body is read — and the sentence has to say so, because "status 402"
   * reads to a buyer like money that went somewhere.
   */
  it("explains a 402 rather than reporting its number", async () => {
    mount();
    const fetchMock = vi.fn().mockReturnValueOnce(
      Promise.resolve({
        status: 402,
        json: () => Promise.reject(new Error("plain text body")),
      }),
    );
    vi.stubGlobal("fetch", fetchMock);

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toContain("paid for with a card");
    expect(statusText()).toMatch(/nothing has been charged/i);
    expect(statusText()).not.toContain("402");
    vi.unstubAllGlobals();
  });

  /**
   * A refused bid tells the bidder about their money and their next move — never a status code.
   *
   * This branch must not print "Bid not accepted (status 401)." and nothing else, on the form
   * that takes money. 401 is the ordinary case, not an exotic one: a signed-out visitor gets the
   * bid form like anybody else, and since login is mandatory for every money action that is
   * exactly what their first bid returns. The API answers these with a plain-text body, so
   * `json()` rejects and the page falls to this branch with only the status in hand.
   */
  it.each([
    [401, /signed in to bid/, /401/],
    [404, /not selling right now/, /404/],
    [422, /Check the figure/, /422/],
  ])("says what a %i means for the bidder, not the number", async (status, wanted, unwanted) => {
    globalThis.fetch = vi.fn(() =>
      Promise.resolve({
        status,
        json: () => Promise.reject(new SyntaxError("not json")),
      }),
    ) as unknown as typeof fetch;
    mount();

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toMatch(wanted);
    expect(statusText()).toMatch(/nothing has been charged/i);
    expect(statusText()).not.toMatch(unwanted);
  });

  /**
   * The status a reader cannot be given a better sentence for keeps its number — deliberately.
   * A support conversation is shorter with it, and this is the control for the three above: it
   * proves they omit the number by choice rather than because the page cannot print one.
   */
  it("keeps the number on a refusal it has no better words for", async () => {
    globalThis.fetch = vi.fn(() =>
      Promise.resolve({
        status: 409,
        json: () => Promise.reject(new SyntaxError("not json")),
      }),
    ) as unknown as typeof fetch;
    mount();

    setAmount("80");
    submit();
    await flush();

    expect(statusText()).toContain("error 409");
    expect(statusText()).toMatch(/nothing has been charged/i);
  });

  /**
   * A rejection WITH a reason prints the reason — the engine writes those for a bidder ("the
   * seller is not selling right now") and they are the best sentence available. Without one, the
   * page must not answer "Bid not accepted: rejected.", which repeats the word the reader just
   * read and adds nothing.
   */
  it("uses the engine's reason, and says something useful when there is none", async () => {
    globalThis.fetch = vi.fn(() =>
      ok({ outcome: "rejected", reason: "the seller is not selling right now" }),
    ) as unknown as typeof fetch;
    mount();
    setAmount("80");
    submit();
    await flush();
    expect(statusText()).toBe("Bid not accepted: the seller is not selling right now.");

    document.body.innerHTML = "";
    globalThis.fetch = vi.fn(() => ok({ outcome: "rejected" })) as unknown as typeof fetch;
    mount();
    setAmount("80");
    submit();
    await flush();
    expect(statusText()).not.toMatch(/:\s*rejected\.?$/);
    expect(statusText()).toMatch(/nothing has been charged/i);
  });

  /** Nothing to run and nothing to break on a page without the market markup. */
  it("does nothing on a page with no market", () => {
    document.body.innerHTML = "<p>no market here</p>";
    FakeEventSource.last = null;
    new Function(MARKET)();

    expect(FakeEventSource.last).toBeNull();
  });
});
