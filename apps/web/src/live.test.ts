// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the live patcher (`src/live/patcher.js`, shipped minified as `public/live.js`).
 *
 * The patcher's whole job is a DOM effect, so these drive a real DOM and assert on the document —
 * not on the patcher's internals. What is substituted is only the **transport**: `EventSource` is
 * replaced with a fake that dispatches frames in exactly the shape the Rust SSE handler emits
 * (`event:` name plus a JSON `data` string), which is the shape already verified on the wire by
 * `crates/api/tests/http.rs`. Substituting the socket is fair; substituting the DOM would not be.
 *
 * The counter strip adds one more substituted transport — `fetch`, standing in for `/v1/stats` —
 * for the same reason and under the same rule: the payload the stub answers with is the payload
 * the Rust handler builds (`crates/api/src/boards.rs::stats`), field for field.
 *
 * Three surfaces, three `describe` blocks: a single board (the tag pages), the `/about` counter
 * strip, and the front page — which carries two boards, a counter pair per board and a feed on
 * ONE connection. They share the patcher, so they share this file.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { type CounterFormat, counterStrip, formatCounter, statsTiles } from "./counter-strip";
import type { Stats } from "./server/stats";

const PATCHER = readFileSync(join(import.meta.dirname, "live", "patcher.js"), "utf8");
// The `/about` counter strip is a SEPARATE artefact (spec 001 NFR-1 is a budget per visitor, and a
// board page must not download strip code). Its tests therefore evaluate its own file — reading
// `patcher.js` for them would assert against code that page never loads.
const COUNTERS = readFileSync(join(import.meta.dirname, "live", "counters.js"), "utf8");

/** The minimum a real `EventSource` gives the patcher, and nothing more. */
class FakeEventSource extends EventTarget {
  static last: FakeEventSource | null = null;
  readonly url: string;

  constructor(url: string) {
    super();
    this.url = url;
    FakeEventSource.last = this;
  }

  /** Delivers a frame the way the server writes it: a named event carrying a JSON string. */
  emit(name: string, data: unknown): void {
    const message = new Event(name) as Event & { data: string };
    message.data = JSON.stringify(data);
    this.dispatchEvent(message);
  }

  fail(): void {
    this.dispatchEvent(new Event("error"));
  }
}

type Live = {
  patch: (payload: Record<string, unknown>) => boolean;
  formatMoney: (minor: number) => string;
  applyOrder: () => void;
  retime: () => void;
  ago: (iso: string) => string | null;
  isStale: () => boolean;
  hasPendingOrder: () => boolean;
};

/** What `live/counters.js` exposes — a strictly smaller surface, on a page with no board. */
type Counters = {
  formatMoney: (minor: number) => string;
  writeCounter: (format: CounterFormat, value: number) => string;
  refresh: () => void;
  isStale: () => boolean;
};

/**
 * A row in the shared row's markup (`board/rows.tsx`), which every board renders.
 *
 * Whole, not trimmed to the two attributes the patcher reads: the figure it writes is the paid
 * `<b>` inside the rank's tooltip, and the row around it carries other money (the earned tip, the
 * Earned cell) and other text (the tooltip's words beside `#N`, the tags, the bio). A fixture
 * without them could not tell a patcher that writes into the right node from one that writes into
 * the first figure it finds.
 */
function row(handle: string, amountMinor: number, rank: number, basis = "paid"): string {
  return `<li class="board-row" data-handle="${handle}" data-basis="${basis}">
      <span class="rank rank-badge" tabindex="0">
        <span class="rank-mark" aria-hidden="true"></span>
        <span data-rank>#${rank}</span>
        <span class="rank-tip">
          <span class="tip-paid"> Paid <b data-amount="${amountMinor}">$${(amountMinor / 100).toFixed(2)}</b> for rank today</span>
          <span class="tip-earned"> Earned <b>$12.40</b> today</span>
        </span>
      </span>
      <div class="seller-block">
        <div class="seller-line">
          <a class="handle" href="/${handle}">${handle}</a>
          <span class="buyers" title="Sold to 3 buyers">3</span>
        </div>
        <div class="seller-meta">
          <ul class="row-tagline"><li><a class="tag-chip-sm" href="/tag/rust">rust</a></li></ul>
        </div>
        <p class="seller-bio">Rust reviews by the hour.</p>
      </div>
      <span class="sold">1h</span>
      <span class="earned">$60.00</span>
    </li>`;
}

/**
 * Evaluates the patcher over whatever is in the document and hands back its exports.
 *
 * The real source, not a copy, so a test cannot pass against something that has drifted from what
 * ships. (The minified artefact is checked separately, by its own build step, which fails if it
 * exceeds the 2 KB gzipped budget.)
 *
 * The **throw** is the important line. `window.__everNowLive` survives between tests, so a patcher
 * that bound to nothing at all would silently leave the previous test's instance standing in for
 * this one — and assertions would then run against a detached DOM and pass while the feature was
 * missing. `beforeEach` clears the global; this turns the absence into a named failure.
 */
function evaluatePatcher(): Live {
  new Function(PATCHER)();
  const live = (window as unknown as { __everNowLive?: Live }).__everNowLive;
  if (!live) throw new Error("the patcher bound to nothing on this page");
  return live;
}

/**
 * The same contract as `evaluatePatcher`, for the strip's own artefact.
 *
 * Kept separate rather than folded into one helper with a flag, because which FILE a page loads is
 * the thing under test: `/about` ships `counters.js` and never `patcher.js`. A helper that could
 * quietly evaluate the other one would let these assertions pass against code the page does not
 * download — which is precisely the budget error the split exists to prevent.
 */
function evaluateCounters(): Counters {
  new Function(COUNTERS)();
  const live = (window as unknown as { __everNowCounters?: Counters }).__everNowCounters;
  if (!live) throw new Error("the counter strip bound to nothing on this page");
  return live;
}

function mount(): Live {
  document.body.innerHTML = `
    <div>
      <ol class="board-list" data-live-list data-live-topics="board:today">
        ${row("maria", 9_500, 1)}
        ${row("sam", 4_200, 2)}
        ${row("ingrid", 1_100, 3)}
      </ol>
    </div>`;
  return evaluatePatcher();
}

const handles = () =>
  [...document.querySelectorAll("[data-handle]")].map((el) => el.getAttribute("data-handle"));
const amountText = (handle: string) =>
  document.querySelector(`[data-handle="${handle}"] [data-amount]`)?.textContent;
const ranks = () => [...document.querySelectorAll("[data-rank]")].map((el) => el.textContent);

// ── The counter strip (`/about`) ─────────────────────────────────────────────

/**
 * A `/v1/stats` payload, in the wire shape `crates/api/src/boards.rs::stats` builds — every field,
 * snake_case, money in minor units and time in seconds. All of it, not just the four the strip
 * shows, because the patcher's job includes ignoring the rest.
 */
const BEFORE: Stats = {
  sellers: 12,
  slots_delivered: 3,
  seconds_delivered: 5_400,
  buyers: 4,
  time_gmv_minor: 45_000,
  claims_today: 7,
  tags_today: 2,
  rank_spend_today_minor: 2_500,
  currency: "USD",
};

/** What the database says a moment later: every counter on the strip has moved. */
const AFTER: Stats = {
  ...BEFORE,
  sellers: 1_234,
  buyers: 87,
  seconds_delivered: 91_800,
  rank_spend_today_minor: 1_204_50,
};

/**
 * The strip exactly as `routes/about.tsx` emits it.
 *
 * Built through the real `counterStrip`, so the fixture cannot quietly disagree with the module
 * the route renders from. The wrapper element matters: the staleness note is inserted *before*
 * the strip, so the strip must have a parent to be inserted into — as it does on the page.
 */
function stripMarkup(stats: Stats): string {
  const cells = counterStrip(stats)
    .map(
      (counter) =>
        `<li class="counter">
          <span class="counter-value" data-counter="${counter.key}" data-format="${counter.format}" data-raw="${counter.raw}">${counter.text}</span>
          <span class="counter-label">${counter.label}</span>
        </li>`,
    )
    .join("");
  return `<section>
      <ul class="counter-strip" data-live-counters data-live-topics="boards//human,boards//agent" data-currency="${stats.currency}">
        ${cells}
      </ul>
    </section>`;
}

/** Every request the patcher made, so a test can assert it asked the API rather than guessed. */
let fetched: string[] = [];

/** Stands in for `/v1/stats`. `ok: false` is the API refusing, not the network failing. */
function answerStats(payload: Stats | null, ok = true): void {
  (globalThis as unknown as { fetch: unknown }).fetch = (url: string) => {
    fetched.push(url);
    return Promise.resolve({ ok, json: () => Promise.resolve(payload) });
  };
}

function mountStrip(): Counters {
  document.body.innerHTML = stripMarkup(BEFORE);
  return evaluateCounters();
}

const counterText = (key: string) => document.querySelector(`[data-counter="${key}"]`)?.textContent;
const counterRaw = (key: string) =>
  document.querySelector(`[data-counter="${key}"]`)?.getAttribute("data-raw");

beforeEach(() => {
  FakeEventSource.last = null;
  (globalThis as unknown as { EventSource: unknown }).EventSource = FakeEventSource;
  // Cleared, not merely overwritten: see `evaluatePatcher`. Both globals, so a strip test cannot
  // pass on the previous test's patcher instance and vice versa.
  (window as unknown as { __everNowLive?: unknown }).__everNowLive = undefined;
  (window as unknown as { __everNowCounters?: unknown }).__everNowCounters = undefined;
  fetched = [];
  answerStats(AFTER);
});

describe("the live patcher", () => {
  it("subscribes to the topics the server put in the markup", () => {
    mount();
    expect(FakeEventSource.last?.url).toBe("/rt/sse?topics=board%3Atoday");
  });

  it("writes a new amount into the row that already exists", () => {
    const live = mount();
    live.patch({ handle: "sam", amountMinor: 12_345 });

    expect(amountText("sam")).toBe("$123.45");
    expect(document.querySelectorAll("[data-handle]").length).toBe(3);
  });

  /** Money is an integer on the wire and stays one. `$99.50` is digits, never `995 / 10`. */
  it("formats money from minor units without ever dividing", () => {
    const live = mount();
    expect(live.formatMoney(9_950)).toBe("$99.50");
    expect(live.formatMoney(5)).toBe("$0.05");
    expect(live.formatMoney(0)).toBe("$0.00");
    expect(live.formatMoney(1_234_567_89)).toBe("$1,234,567.89");
    expect(live.formatMoney(-250)).toBe("-$2.50");
  });

  /**
   * The row cap is a rendering invariant. An event about somebody who is not on this page is not
   * a missing row — it is a row that belongs on a page this reader is not looking at.
   */
  /**
   * The row carries three figures and the patcher may touch one: the paid `<b>` in the rank's
   * tooltip. The earned tip and the Earned cell are money too, and the rank badge holds the
   * tooltip's words as well as `#N` — so the rank is rewritten through `[data-rank]` alone, and a
   * reorder leaves the tags and the bio exactly as the server wrote them.
   */
  it("writes only the paid figure and the rank, and leaves the rest of the row alone", () => {
    const live = mount();
    live.patch({ handle: "ingrid", amountMinor: 50_000 });

    const ingrid = document.querySelector('[data-handle="ingrid"]') as HTMLElement;
    expect(ingrid.querySelector(".tip-paid b")?.textContent).toBe("$500.00");
    expect(ingrid.querySelector("[data-rank]")?.textContent).toBe("#1");
    expect(ingrid.querySelector(".tip-earned b")?.textContent).toBe("$12.40");
    expect(ingrid.querySelector(".earned")?.textContent).toBe("$60.00");
    expect(ingrid.querySelector(".tip-paid")?.textContent).toBe(" Paid $500.00 for rank today");
    expect(ingrid.querySelector(".tag-chip-sm")?.textContent).toBe("rust");
    expect(ingrid.querySelector(".seller-bio")?.textContent).toBe("Rust reviews by the hour.");
  });

  it("inserts nothing for a handle that is not on the page", () => {
    const live = mount();
    const before = handles();

    expect(live.patch({ handle: "nobody-here", amountMinor: 99_999 })).toBe(false);
    expect(handles()).toEqual(before);
  });

  it("reorders when the amounts change and no pointer is over the list", () => {
    const live = mount();
    live.patch({ handle: "ingrid", amountMinor: 50_000 });

    expect(handles()).toEqual(["ingrid", "maria", "sam"]);
    expect(ranks()).toEqual(["#1", "#2", "#3"]);
  });

  /**
   * 🔴 The one that protects a click. Values must still update — that is the half that matters —
   * but the row under the finger must not move out from under it.
   */
  it("updates values but defers reordering while a pointer is over the list", () => {
    const live = mount();
    const list = document.querySelector("[data-live-list]") as HTMLElement;
    list.dispatchEvent(new Event("pointerenter"));

    live.patch({ handle: "ingrid", amountMinor: 50_000 });

    expect(amountText("ingrid")).toBe("$500.00");
    expect(handles()).toEqual(["maria", "sam", "ingrid"]);
    expect(live.hasPendingOrder()).toBe(true);
    expect(document.querySelector(".order-notice")).not.toBeNull();

    // Once the pointer leaves, the held order is applied and the notice goes away.
    list.dispatchEvent(new Event("pointerleave"));
    expect(handles()).toEqual(["ingrid", "maria", "sam"]);
    expect(document.querySelector(".order-notice")).toBeNull();
  });

  /**
   * 🔴 The same protection for the reader who has no pointer at all.
   *
   * The ruling is "while the user points, focuses, or interacts with the list", and the focus
   * half matters as much as the pointer. A keyboard reader tabs through a board's links one
   * row at a time; rows that reorder mid-tab are the same defect the pointer rule exists to stop,
   * and they are worse here because the reader cannot see where the row went.
   */
  it("updates values but defers reordering while focus is inside the list", () => {
    const live = mount();
    const list = document.querySelector("[data-live-list]") as HTMLElement;
    list.dispatchEvent(new Event("focusin"));

    live.patch({ handle: "ingrid", amountMinor: 50_000 });

    expect(amountText("ingrid")).toBe("$500.00");
    expect(handles()).toEqual(["maria", "sam", "ingrid"]);
    expect(live.hasPendingOrder()).toBe(true);
    expect(document.querySelector(".order-notice")).not.toBeNull();

    // Focus leaving the list for somewhere else releases the hold, exactly as the pointer does.
    const outside = document.createElement("a");
    document.body.appendChild(outside);
    list.dispatchEvent(new FocusEvent("focusout", { relatedTarget: outside }));
    expect(handles()).toEqual(["ingrid", "maria", "sam"]);
    expect(document.querySelector(".order-notice")).toBeNull();
  });

  /**
   * 🔴 The trap a naive deferral walks into.
   *
   * `focusout` fires on EVERY hop between two rows, so a handler that released on it would
   * reorder the list in the middle of the tab it is meant to defer — firing precisely while the
   * reader is moving, which is worse than never deferring at all. The guard is `relatedTarget`:
   * focus that lands somewhere still inside the list never left it.
   */
  it("keeps the order held while focus moves BETWEEN two rows", () => {
    const live = mount();
    const list = document.querySelector("[data-live-list]") as HTMLElement;
    list.dispatchEvent(new Event("focusin"));

    live.patch({ handle: "ingrid", amountMinor: 50_000 });
    expect(live.hasPendingOrder()).toBe(true);

    // Tab from one row to the next: a focusout whose destination is inside the same list.
    const nextRow = list.querySelector('[data-handle="sam"]') as HTMLElement;
    expect(nextRow, "the control: the destination really is inside the list").not.toBeNull();
    list.dispatchEvent(new FocusEvent("focusout", { relatedTarget: nextRow }));

    // Still held, still noticed, still in the old order.
    expect(live.hasPendingOrder()).toBe(true);
    expect(handles()).toEqual(["maria", "sam", "ingrid"]);
    expect(document.querySelector(".order-notice")).not.toBeNull();
  });

  /**
   * A frozen number that looks live is the failure the whole file exists to avoid. A number
   * labelled with when it was last true is merely old.
   */
  it("labels the list as stale when the stream drops", () => {
    const live = mount();
    expect(live.isStale()).toBe(false);

    FakeEventSource.last?.fail();

    expect(live.isStale()).toBe(true);
    const since = document.querySelector("[data-live-list]")?.getAttribute("data-stale-since");
    expect(since).toMatch(/^\d{4}-\d{2}-\d{2}T/);

    // Said, not merely recorded. An attribute nobody renders is a note to ourselves — the reader
    // has to be told. And told without reducing the contrast of what they are reading: an earlier
    // version dimmed the whole list, which Lighthouse scored as a colour-contrast failure.
    const note = document.querySelector(".stale-note");
    expect(note?.textContent).toMatch(/showing values as of/);
    // UTC, 24-hour — the same clock as every other stamp on the site (D36). This printed the
    // reader's local 12-hour time ("as of 09:26 PM") beside UTC kickers and UTC slot windows.
    expect(note?.textContent).toMatch(/as of [0-9]{2}:[0-9]{2} UTC$/);
    expect(note?.getAttribute("role")).toBe("status");
  });

  /**
   * `sys.stale`: the server cannot vouch for this stream yet (its database listener is being
   * replaced). Labelled exactly like a dropped stream, and NOT reloaded — a reload would land on
   * the same state and be told again. The control is `sys.resync`, which does reload.
   */
  it("labels the list on sys.stale without reloading, and reloads on sys.resync", () => {
    const live = mount();
    const reload = vi.spyOn(location, "reload").mockImplementation(() => {});
    try {
      FakeEventSource.last?.emit("sys.stale", { reason: "not_listening" });

      expect(live.isStale()).toBe(true);
      expect(document.querySelector(".stale-note")?.textContent).toMatch(/showing values as of/);
      expect(reload).not.toHaveBeenCalled();

      FakeEventSource.last?.emit("sys.resync", { skipped: null });
      expect(reload).toHaveBeenCalledOnce();
    } finally {
      reload.mockRestore();
    }
  });

  /**
   * Recovered means recovered, on a board exactly as on the strip: the "live updates paused" note
   * goes with the flag, or the page ends up saying it is frozen over rows that are moving again.
   */
  it("takes the paused note back down when the stream returns", () => {
    const live = mount();
    FakeEventSource.last?.fail();
    expect(document.querySelector(".stale-note")).not.toBeNull();

    FakeEventSource.last?.dispatchEvent(new Event("open"));

    expect(live.isStale()).toBe(false);
    expect(document.querySelector(".stale-note")).toBeNull();
  });

  it("drops a malformed frame instead of rendering it", () => {
    mount();
    const before = amountText("maria");

    const message = new Event("rank.claimed") as Event & { data: string };
    message.data = "{not json";
    FakeEventSource.last?.dispatchEvent(message);

    expect(amountText("maria")).toBe(before);
  });

  it("patches through a real frame in the shape the server sends", () => {
    mount();
    // The DOMAIN payload, verbatim: the ranks plugin publishes `rank.claimed` with the seller
    // and their standing for the day. If this test ever needs a prettier shape, the fix is in
    // the publisher, not here — two shapes for one fact is how a renamed field freezes a board.
    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "design",
      total_today_minor: 20_000,
    });

    expect(amountText("maria")).toBe("$200.00");
  });

  /**
   * A board carries no counter strip, so it must never pay for one. The `/v1/stats` read is an
   * aggregate query and D64's cost model is per viewer — a board that quietly fired one per frame
   * would be the most expensive page on the site.
   *
   * The wait is what makes the absence mean anything: the refresh is scheduled on a timer, so
   * asserting immediately would pass even if the board HAD scheduled one. The patched amount is
   * the control — it proves the frame really was delivered.
   */
  it("never reaches for the stats endpoint on a board page", async () => {
    mount();

    FakeEventSource.last?.emit("rank.claimed", { seller: "maria", total_today_minor: 20_000 });
    await new Promise((resolve) => setTimeout(resolve, 10));

    expect(amountText("maria")).toBe("$200.00");
    expect(fetched).toEqual([]);
  });

  /** Nothing to patch and nothing to break: a page without either marker must not connect at all. */
  it("does nothing on a page with no board and no counter strip", () => {
    document.body.innerHTML = "<p>no board here</p>";
    FakeEventSource.last = null;
    new Function(PATCHER)();

    expect(FakeEventSource.last).toBeNull();
  });
});

/**
 * The `/about` counter strip — the D64 half of that page.
 *
 * The acceptance is "renders as pre-built HTML whose counters still update live after paint", so
 * these tests are about the second clause. The first clause is a property of the SERVED response
 * and is asserted where it can actually be observed: `e2e/meta-pages.spec.ts`, on the raw HTML.
 */
describe("the live counter strip", () => {
  it("subscribes to the topics the strip declares, with no board on the page", () => {
    mountStrip();

    expect(FakeEventSource.last?.url).toBe("/rt/sse?topics=boards%2F%2Fhuman%2Cboards%2F%2Fagent");
  });

  /**
   * 🔴 The acceptance itself: a board event lands and the counters move — no reload, and the API
   * is what supplied the new figures. The stream is the trigger; `/v1/stats` is the source.
   */
  it("re-reads the totals from the API when a board frame arrives", async () => {
    mountStrip();
    expect(counterText("sellers")).toBe("12");

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "design",
      total_today_minor: 20_000,
    });

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(fetched).toEqual(["/v1/stats"]);
    expect(counterText("buyers")).toBe("87");
    expect(counterText("seconds_delivered")).toBe("25.5");
    expect(counterText("rank_spend_today_minor")).toBe("$1,204.50");
    // The integer travels beside the text, so nothing has to read a number back out of a string.
    expect(counterRaw("rank_spend_today_minor")).toBe("120450");
  });

  /** Values patch in place: the node the page loaded with is the node showing the new figure. */
  it("writes into the counters that already exist, replacing nothing", async () => {
    const live = mountStrip();
    const before = document.querySelector('[data-counter="sellers"]');
    const count = document.querySelectorAll("[data-counter]").length;

    live.refresh();

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(document.querySelector('[data-counter="sellers"]')).toBe(before);
    expect(document.querySelectorAll("[data-counter]").length).toBe(count);
  });

  /**
   * 🔴 The drift detector. Each figure is written twice — by `counter-strip.ts` on the server and
   * by the patcher on the client — and a counter that changes shape the first time it updates
   * ("$1,204.50" becoming "$120450") is a defect nobody can see at render time, because at render
   * time only one of the two has run.
   */
  it("formats a figure exactly the way the server formatted it", () => {
    const live = mountStrip();
    const cases: readonly (readonly [CounterFormat, number])[] = [
      ["count", 0],
      ["count", 7],
      ["count", 1_234_567],
      ["hours", 0],
      ["hours", 1_800],
      ["hours", 91_800],
      ["hours", 36_000_000],
      ["money", 0],
      ["money", 5],
      ["money", 2_500],
      ["money", 1_234_567_89],
    ];

    for (const [format, value] of cases) {
      expect(live.writeCounter(format, value), `${format} ${value}`).toBe(
        formatCounter(format, value, "USD"),
      );
    }
  });

  /**
   * A refusal from the API is not a reason to keep showing figures as though they were current.
   * The stream can be perfectly healthy while the aggregate behind the strip is unavailable, and
   * that combination is exactly the one in which a frozen number looks live.
   */
  it("labels the strip as-of when the refresh is refused, and keeps the old figures", async () => {
    const live = mountStrip();
    answerStats(null, false);

    live.refresh();

    await vi.waitFor(() => expect(live.isStale()).toBe(true));
    expect(counterText("sellers")).toBe("12");
    const note = document.querySelector(".stale-note");
    expect(note?.textContent).toMatch(/showing values as of/);
    // UTC, 24-hour — the same clock as every other stamp on the site (D36). This printed the
    // reader's local 12-hour time ("as of 09:26 PM") beside UTC kickers and UTC slot windows.
    expect(note?.textContent).toMatch(/as of [0-9]{2}:[0-9]{2} UTC$/);
    expect(note?.getAttribute("role")).toBe("status");
  });

  /**
   * The patcher writes dollars by splitting digit strings and carries no currency table. Handed a
   * payload in something else, the only two honest options are "leave it and say so" and "reload";
   * relabelling €1,204.50 as $1,204.50 is not on the list.
   */
  it("refuses to relabel a payload in a currency it cannot write", async () => {
    const live = mountStrip();
    answerStats({ ...AFTER, currency: "EUR" });

    live.refresh();

    await vi.waitFor(() => expect(live.isStale()).toBe(true));
    expect(counterText("rank_spend_today_minor")).toBe("$25.00");
    expect(counterRaw("rank_spend_today_minor")).toBe("2500");
  });

  /**
   * A reconnect is the one moment the strip cannot trust what it is showing: whatever happened
   * during the gap arrived on a stream nobody was holding, and there is no replay. The FIRST
   * connect is a different thing — those figures are the ones the server rendered a moment ago,
   * and re-reading them would put a second aggregate query on every page view.
   */
  it("re-reads after a reconnect, and not on the first connect", async () => {
    const live = mountStrip();
    const source = FakeEventSource.last;

    source?.dispatchEvent(new Event("open"));
    await vi.waitFor(() => expect(live.isStale()).toBe(false));
    expect(fetched).toEqual([]);

    source?.fail();
    expect(live.isStale()).toBe(true);
    source?.dispatchEvent(new Event("open"));

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(fetched).toEqual(["/v1/stats"]);
    // Recovered means recovered: the "live updates paused" note goes with the flag, or the page
    // ends up claiming to be frozen over numbers that are moving again.
    expect(live.isStale()).toBe(false);
    expect(document.querySelector(".stale-note")).toBeNull();
  });

  /**
   * The reconnect's re-read is in flight when the new stream says it cannot be vouched for
   * (`sys.stale`). The read lands and writes its figures — they may well be current — but it does
   * not call the strip live: the stream is not. The test above is the control: the same read,
   * with no `sys.stale`, does.
   */
  it("keeps the strip labelled when the reconnect's re-read lands after sys.stale", async () => {
    const live = mountStrip();
    const source = FakeEventSource.last;
    source?.fail();
    source?.dispatchEvent(new Event("open"));
    source?.emit("sys.stale", { reason: "not_listening" });

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(fetched).toEqual(["/v1/stats"]);
    expect(live.isStale()).toBe(true);
    expect(document.querySelector(".stale-note")).not.toBeNull();
  });

  /**
   * D64's cost model is per VIEWER: an unthrottled strip turns one busy minute on the boards into
   * four aggregate queries a second from every open tab. A burst must collapse into one read.
   */
  it("collapses a burst of board frames into a single read", async () => {
    mountStrip();

    for (let i = 0; i < 5; i++) {
      FakeEventSource.last?.emit("rank.claimed", { seller: "maria", total_today_minor: 100 * i });
    }

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(fetched).toEqual(["/v1/stats"]);
  });

  /**
   * The strip, like the boards: `sys.stale` labels it and reloads nothing. Unlike the boards, a
   * `sys.resync` reloads nothing either: every figure is a key of `/v1/stats`, so a re-read is a
   * complete refresh, and the strip is live again once it lands.
   */
  it("re-reads the totals on sys.stale then sys.resync, and never reloads", async () => {
    const live = mountStrip();
    const reload = vi.spyOn(location, "reload").mockImplementation(() => {});
    try {
      FakeEventSource.last?.emit("sys.stale", { reason: "not_listening" });
      expect(live.isStale()).toBe(true);

      FakeEventSource.last?.emit("sys.resync", { skipped: null });
      expect(live.isStale(), "labelled until the read lands").toBe(true);
      await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
      expect(fetched).toEqual(["/v1/stats"]);
      expect(live.isStale()).toBe(false);
      expect(reload).not.toHaveBeenCalled();
    } finally {
      reload.mockRestore();
    }
  });

  /**
   * A reconnect (the ingress's idle timeout, a pod roll) on a page with only the strip: the server
   * labels it (`sys.stale`) and resynchronises it, and the strip re-reads its figures and is live —
   * without the full reload every reconnect would otherwise cost. Hidden or not: a re-read is one
   * API read, not a server render.
   */
  it("comes back from a reconnect by re-reading, not reloading, even in a hidden tab", async () => {
    const live = mountStrip();
    const source = FakeEventSource.last;
    const reload = vi.spyOn(location, "reload").mockImplementation(() => {});
    Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
    try {
      source?.fail();
      source?.dispatchEvent(new Event("open"));
      source?.emit("sys.stale", { reason: "not_listening" });
      await vi.waitFor(() => expect(fetched).toEqual(["/v1/stats"]));
      expect(live.isStale(), "the reconnect's own read does not call it live").toBe(true);

      source?.emit("sys.resync", { skipped: null });
      await vi.waitFor(() => expect(live.isStale()).toBe(false));
      expect(fetched).toEqual(["/v1/stats", "/v1/stats"]);
      expect(reload).not.toHaveBeenCalled();
    } finally {
      // The prototype's own getter comes back once the instance's is gone.
      delete (document as unknown as { hidden?: boolean }).hidden;
      reload.mockRestore();
    }
  });
});

// ── The `/stats` tile grid ─────────────────────────────────────────────────

/**
 * `/stats` exactly as `routes/stats.tsx` emits it, built through the real `statsTiles` so the
 * fixture cannot quietly disagree with the module the route renders from.
 *
 * The grid declares the SAME contract the `/about` strip does — `data-live-counters`, the topics,
 * the currency, and one `data-counter`/`data-format`/`data-raw` cell per figure — which is why
 * `/stats` loads `counters.js` rather than growing a third patcher. The live layer's budget is per
 * VISITOR (spec 001 NFR-1), and a reader of `/stats` downloads exactly what a reader of `/about`
 * does; `live.js` is untouched by this page and keeps its 2048 B for the boards.
 */
function statsMarkup(stats: Stats): string {
  const cells = statsTiles(stats)
    .map(
      (tile) =>
        `<li class="stat-tile" data-stat="${tile.key}">
          <span class="stat-value" data-counter="${tile.key}" data-format="${tile.format}" data-raw="${tile.raw}" data-value="${tile.text}">${tile.text}</span>
          <span class="stat-label">${tile.label}</span>
        </li>`,
    )
    .join("");
  return `<main class="page-prose">
      <p class="stat-methodology">Computed live from the same database the product runs on — no analytics mirror.</p>
      <div class="stats-live">
        <ul class="stats-grid" data-live-counters data-live-topics="boards//human,boards//agent" data-currency="${stats.currency}">
          ${cells}
        </ul>
      </div>
    </main>`;
}

function mountStats(): Counters {
  document.body.innerHTML = statsMarkup(BEFORE);
  return evaluateCounters();
}

describe("the live patcher on the /stats tile grid", () => {
  it("subscribes to the same board topics the grid declares", () => {
    mountStats();

    expect(FakeEventSource.last?.url).toBe("/rt/sse?topics=boards%2F%2Fhuman%2Cboards%2F%2Fagent");
  });

  /**
   * 🔴 Row 13's acceptance, at the unit level: a board frame lands and every tile moves, from the
   * API rather than from the frame. `/v1/stats` is the SOURCE; the stream is only the trigger —
   * nothing on the public wire carries a marketplace-wide aggregate.
   */
  it("re-reads the totals and writes every tile the payload moved", async () => {
    mountStats();
    expect(counterText("sellers")).toBe("12");
    expect(counterText("rank_spend_today_minor")).toBe("$25.00");

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "design",
      total_today_minor: 20_000,
    });

    await vi.waitFor(() => expect(counterText("sellers")).toBe("1,234"));
    expect(fetched).toEqual(["/v1/stats"]);
    expect(counterText("rank_spend_today_minor")).toBe("$1,204.50");
    expect(counterRaw("rank_spend_today_minor")).toBe("120450");
    expect(counterText("seconds_delivered")).toBe("25.5");
    // The tiles the payload did NOT move keep the figures the server rendered — the control that
    // the writer is keyed on the payload rather than blanking the grid.
    expect(counterText("slots_delivered")).toBe("3");
    expect(counterText("time_gmv_minor")).toBe("$450.00");
  });

  /**
   * The client's strings must be the server's strings, tile for tile. This is the comparison that
   * keeps `counters.js` in step with `counter-strip.ts`; the expected values themselves are
   * asserted exactly once, in `counter-strip.test.ts`.
   */
  it("writes each tile the way the server wrote it", () => {
    const live = mountStats();

    for (const tile of statsTiles(AFTER)) {
      expect(live.writeCounter(tile.format, tile.raw)).toBe(tile.text);
    }
  });

  /**
   * The as-of label, which is the whole reason a killed stream is not a frozen page. The figures
   * stay — they were true when the server wrote them — and the page says when that was.
   */
  it("labels the grid as-of when the stream drops, and keeps the figures", () => {
    const live = mountStats();

    FakeEventSource.last?.fail();

    expect(live.isStale()).toBe(true);
    const note = document.querySelector(".stale-note");
    expect(note?.textContent).toMatch(/Live updates paused, showing values as of/);
    expect(note?.textContent).toMatch(/as of [0-9]{2}:[0-9]{2} UTC$/);
    expect(note?.getAttribute("role")).toBe("status");
    expect(counterText("sellers")).toBe("12");
    // The note is a SIBLING of the grid inside the positioned wrapper, which is what lets the
    // stylesheet float it over the tiles instead of shoving them down (the layout-shift budget is
    // zero — the same fix the boards took).
    expect(note?.parentElement?.className).toBe("stats-live");
  });
});

/**
 * The home page, where D54's two boards sit on ONE page and share ONE stream, beside a counter
 * pair per board and an activity feed.
 *
 * Mounted from markup that mirrors what `routes/index.tsx` renders around the shared row
 * (`board/rows.tsx`), because these are the attributes the files agree on — a test that invented
 * its own markers would keep passing after the page stopped emitting them.
 *
 * The counter pair here is NOT the `/about` strip above, and the two blocks are deliberately
 * separate: this one is per board and adds up the deltas the publisher sends, that one is
 * site-wide and re-reads the API. One mechanism serving both would have to guess a marketplace
 * total from board events, which is the drift the strip's own comment refuses.
 */
/**
 * The agent board's second row, DELIBERATELY carrying the same handle as a row on the human
 * board.
 *
 * A handle is one string across the whole product and the claim lane takes the market from the
 * request body, so one seller can stand on both boards — and that is the only arrangement in
 * which a market-blind patcher looks correct. With disjoint handles, deleting the routing rule
 * changes nothing observable and this file would be testing an accident (without this row, it
 * would).
 */
const sharedHandleRow = row("maria", 1_100, 2);

function mountHome(): Live {
  document.body.innerHTML = `
    <section>
      <p data-counters="human">
        <span data-counter="claims" data-count="4">4</span>
        <span data-counter="paid" data-minor="9000">$90.00</span>
      </p>
      <div>
        <ol data-live-list data-live-market="human" data-live-topics="boards//human">
          ${row("maria", 9_500, 1)}
          ${row("sam", 4_200, 2)}
        </ol>
      </div>
    </section>
    <section>
      <p data-counters="agent">
        <span data-counter="claims" data-count="1">1</span>
        <span data-counter="paid" data-minor="700">$7.00</span>
      </p>
      <div>
        <ol data-live-list data-live-market="agent" data-live-topics="boards//agent">
          ${row("atlas-proc", 3_000, 1)}
          ${sharedHandleRow}
        </ol>
      </div>
    </section>
    <ol data-live-feed data-live-cap="3">
      <li class="activity-item"><time data-ago datetime="2026-01-01T00:00:00Z">00:00 UTC</time></li>
    </ol>
    <!-- The CONTROL for the opt-in, and it is outside the feed on purpose: a tag board row's
         "ranked 3 Sep" is a <time> the patcher must leave completely alone. Without this element
         the re-timing test would pass just as happily against a patcher that rewrote every
         timestamp on the page, which is the bug the [data-ago] selector exists to prevent. -->
    <p><time id="a-date" datetime="2026-01-01T00:00:00Z">1 Jan 2026</time></p>`;
  return evaluatePatcher();
}

const feedHandles = () =>
  [...document.querySelectorAll("[data-live-feed] .handle")].map((el) => el.textContent);
/** A row's amount ON ONE BOARD — the two boards share a handle on purpose (see `mountHome`). */
const boardAmount = (market: string, handle: string) =>
  document.querySelector(`[data-live-market="${market}"] [data-handle="${handle}"] [data-amount]`)
    ?.textContent;
const boardHandles = (market: string) =>
  [...document.querySelectorAll(`[data-live-market="${market}"] [data-handle]`)].map((el) =>
    el.getAttribute("data-handle"),
  );
const counter = (market: string, which: string) =>
  document.querySelector(`[data-counters="${market}"] [data-counter="${which}"]`);

describe("the patcher on the home page's two boards", () => {
  it("subscribes once, to the union of both boards' topics", () => {
    mountHome();
    // ONE connection. Two EventSources would double the fan-out cost of the busiest page in the
    // product to save a string comparison.
    expect(FakeEventSource.last?.url).toBe("/rt/sse?topics=boards%2F%2Fhuman%2Cboards%2F%2Fagent");
  });

  /**
   * 🔴 The one that keeps D54 true on a page that shows both boards: humans and agents are
   * ranked separately, so an agent's claim must not move a human row — even when the two boards
   * happen to share a handle, which is exactly when a market-blind patcher looks correct.
   */
  it("routes an event to the board whose market it names, and to no other", () => {
    const live = mountHome();
    live.patch({ seller: "maria", market: "agent", total_today_minor: 50_000 });

    // The agent board's maria moved; the human board's maria — the same handle, a different
    // board — did not, and neither did anything else.
    expect(boardAmount("agent", "maria")).toBe("$500.00");
    expect(boardAmount("human", "maria")).toBe("$95.00");
    expect(boardAmount("human", "sam")).toBe("$42.00");
    expect(boardAmount("agent", "atlas-proc")).toBe("$30.00");
  });

  it("reorders only the board the event belongs to", () => {
    const live = mountHome();
    live.patch({ seller: "sam", market: "human", total_today_minor: 99_000 });

    expect(boardHandles("human")).toEqual(["sam", "maria"]);
    expect(boardHandles("agent")).toEqual(["atlas-proc", "maria"]);
  });

  /**
   * The counters are the reason the publisher sends a delta and a first-claim flag at all: a
   * running total cannot be rebuilt from a standing, and a claim count must not move when a
   * top-up updates a row rather than opening one.
   */
  it("adds the delta to the paid counter and counts only claims that opened a row", () => {
    const live = mountHome();
    live.patch({
      seller: "maria",
      tag: "design",
      market: "human",
      amount_minor: 2_500,
      total_today_minor: 12_000,
      first_claim: false,
    });

    expect(counter("human", "paid")?.getAttribute("data-minor")).toBe("11500");
    expect(counter("human", "paid")?.textContent).toBe("$115.00");
    expect(counter("human", "claims")?.textContent).toBe("4"); // a top-up is not a new claim

    live.patch({
      seller: "newcomer",
      tag: "design",
      market: "human",
      amount_minor: 500,
      total_today_minor: 500,
      first_claim: true,
    });
    expect(counter("human", "claims")?.textContent).toBe("5");
    expect(counter("human", "paid")?.getAttribute("data-minor")).toBe("12000");

    // The other board's counters never moved: each pair is maintained by its own board's topic.
    expect(counter("agent", "claims")?.textContent).toBe("1");
    expect(counter("agent", "paid")?.getAttribute("data-minor")).toBe("700");
  });

  /**
   * The feed is the ONE place insertion is allowed, and it is allowed because the item that
   * appears is the page's whole reason to exist. It stays capped so an open tab cannot grow an
   * unbounded list of nodes.
   */
  it("prepends a feed item for any claim, including sellers who are not on the page", () => {
    const live = mountHome();
    live.patch({
      seller: "nobody-on-this-page",
      tag: "seo",
      market: "human",
      amount_minor: 1_800,
      total_today_minor: 1_800,
      first_claim: true,
    });

    expect(feedHandles()).toEqual(["nobody-on-this-page"]);
    // Newest first, and carrying the standing — the same number the server renders.
    const item = document.querySelector("[data-live-feed] .activity-item");
    expect(item?.querySelector(".activity-amount")?.textContent).toBe("$18.00");
    expect(item?.querySelector(".handle")?.getAttribute("href")).toBe("/@nobody-on-this-page");
    // And still no row was inserted into either BOARD — that invariant is untouched.
    expect(boardHandles("human")).toEqual(["maria", "sam"]);
    expect(boardHandles("agent")).toEqual(["atlas-proc", "maria"]);
  });

  /**
   * 🔴 A live feed row must be the SAME row the server would have written, and the tag is the
   * half that was not: the server renders it as a link to its board, the patcher rendered it as a
   * text node. So a row that arrived over the stream had no click-through, and grew one back on
   * the next reload — two versions of one row, and the live one was the lesser.
   *
   * The href is percent-encoded for the same reason the handle's is always a path: a tag is a
   * string somebody else chose, and this file builds nodes rather than parsing HTML precisely so
   * that choice cannot become markup.
   */
  it("links a live feed row's tag to its board, encoded, like the server does", () => {
    const live = mountHome();
    live.patch({ seller: "maria", tag: "seo & sem", market: "human", total_today_minor: 900 });

    const item = document.querySelector("[data-live-feed] .activity-item");
    const tagLink = item?.querySelector(".activity-what a");
    expect(tagLink).not.toBeNull();
    expect(tagLink?.getAttribute("href")).toBe("/tag/seo%20%26%20sem");
    expect(tagLink?.textContent).toBe("seo & sem");
    // The sentence still reads as one sentence around it.
    expect(item?.querySelector(".activity-what")?.textContent).toBe(
      " has paid for rank in seo & sem ",
    );
  });

  /**
   * The control for the encoding above: a plain tag is NOT encoded into something unrecognisable,
   * so the assertion there is about hostile input rather than about the helper mangling every tag.
   */
  it("leaves an ordinary tag's link plain — the control", () => {
    const live = mountHome();
    live.patch({ seller: "maria", tag: "rust", market: "human", total_today_minor: 900 });

    expect(document.querySelector("[data-live-feed] .activity-what a")?.getAttribute("href")).toBe(
      "/tag/rust",
    );
  });

  it("caps the feed at the length the server declared", () => {
    const live = mountHome();
    for (const seller of ["one", "two", "three", "four"]) {
      live.patch({ seller, tag: "seo", market: "human", total_today_minor: 100 });
    }
    // data-live-cap="3": the newest three survive, the server-rendered item has aged out.
    expect(feedHandles()).toEqual(["four", "three", "two"]);
  });

  /**
   * Relative labels are rendered by the browser and nowhere else. The server states the clock
   * time because a "4 min ago" baked into cached HTML starts lying the moment it is written.
   */
  it("upgrades the server's absolute stamps to relative ones", () => {
    const live = mountHome();
    expect(live.ago(new Date(Date.now() - 30_000).toISOString())).toBe("just now");
    expect(live.ago(new Date(Date.now() - 4 * 60_000).toISOString())).toBe("4 min ago");
    expect(live.ago(new Date(Date.now() - 3 * 3_600_000).toISOString())).toBe("3 h ago");
    expect(live.ago(new Date(Date.now() - 2 * 86_400_000).toISOString())).toBe("2 d ago");

    // The server-rendered stamp was rewritten at boot; an unreadable or future one is left alone
    // rather than rendered as "in -3 min".
    expect(document.querySelector("[data-live-feed] time")?.textContent).toMatch(/ago$/);
    expect(live.ago("not-a-time")).toBeNull();
    expect(live.ago(new Date(Date.now() + 60_000).toISOString())).toBeNull();

    // And the control: a `<time>` WITHOUT `data-ago` is untouched, however old it is. This is
    // the tag board's "ranked 3 Sep" — a date does not age, and re-timing it into "2 y ago"
    // would destroy the fact the label exists to state.
    expect(document.querySelector("#a-date")?.textContent).toBe("1 Jan 2026");
  });

  /**
   * The home page has boards and no strip, so it must not pay for the aggregate either — the
   * same rule the single-board test pins, checked on the page that carries the most bindings.
   */
  it("never reaches for the stats endpoint on the home page", async () => {
    mountHome();

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "design",
      market: "human",
      total_today_minor: 20_000,
    });
    await new Promise((resolve) => setTimeout(resolve, 10));

    expect(boardAmount("human", "maria")).toBe("$200.00");
    expect(fetched).toEqual([]);
  });
});

// ── D114: paged boards, paid ranks then earned ranks, and the earned counter ───────────────────

function mountRanked(): Live {
  document.body.innerHTML = `
    <section>
      <p data-counters="human">
        <span data-counter="earned" data-minor="1000">$10.00</span>
        <span data-counter="sold">2h</span>
      </p>
      <div>
        <ol data-live-list data-live-market="human" data-live-topics="boards//human"
            data-rank-base="10">
          ${row("payer", 2_000, 11)}
          ${row("earner", 0, 12, "earned")}
        </ol>
      </div>
    </section>`;
  return evaluatePatcher();
}

describe("the patcher on D114's paged, paid-then-earned boards", () => {
  it("numbers a later page from its own first rank, not from #1", () => {
    const live = mountRanked();
    live.applyOrder();
    expect(ranks()).toEqual(["#11", "#12"]);
  });

  it("moves an earner who claims into the paid section, and its badge says paid", () => {
    const live = mountRanked();
    live.patch({ seller: "earner", market: "human", total_today_minor: 5_000 });
    expect(handles()).toEqual(["earner", "payer"]);
    expect(document.querySelector('[data-handle="earner"]')?.getAttribute("data-basis")).toBe(
      "paid",
    );
    // Control: the row nobody touched keeps its basis.
    expect(document.querySelector('[data-handle="payer"]')?.getAttribute("data-basis")).toBe(
      "paid",
    );
    expect(ranks()).toEqual(["#11", "#12"]);
  });

  it("re-reads the counted earned total once per burst of settlements", async () => {
    vi.useFakeTimers();
    const reads = vi.fn(
      async (_url: string) =>
        new Response(JSON.stringify({ totals: { earned_minor: 4_444_00 } }), {
          headers: { "content-type": "application/json" },
        }),
    );
    vi.stubGlobal("fetch", reads);
    try {
      mountRanked();
      expect(FakeEventSource.last?.url).toContain("earnings");
      FakeEventSource.last?.emit("earnings.settled", {});
      FakeEventSource.last?.emit("earnings.settled", {});
      await vi.advanceTimersByTimeAsync(2_000);
      expect(reads).toHaveBeenCalledTimes(1);
      expect(String(reads.mock.calls[0]?.[0])).toContain("market=human");
      await vi.waitFor(() => expect(counter("human", "earned")?.textContent).toBe("$4,444.00"));
      expect(counter("human", "earned")?.getAttribute("data-minor")).toBe("444400");
      // An API that sends no time-sold total leaves the server's tile exactly as it was.
      expect(counter("human", "sold")?.textContent).toBe("2h");
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("re-reads the time-sold tile with earned, in the rows' own format", async () => {
    vi.useFakeTimers();
    const answers = [19_200, 1_500];
    const reads = vi.fn(
      async (_url: string) =>
        new Response(
          JSON.stringify({ totals: { earned_minor: 1_000, seconds_sold: answers.shift() } }),
          { headers: { "content-type": "application/json" } },
        ),
    );
    vi.stubGlobal("fetch", reads);
    try {
      mountRanked();
      FakeEventSource.last?.emit("earnings.settled", {});
      await vi.advanceTimersByTimeAsync(2_000);
      // 5 h 20 min reads "5h", as `timeSold` writes a row's figure.
      await vi.waitFor(() => expect(counter("human", "sold")?.textContent).toBe("5h"));
      FakeEventSource.last?.emit("earnings.settled", {});
      await vi.advanceTimersByTimeAsync(2_000);
      // Under an hour it is minutes.
      await vi.waitFor(() => expect(counter("human", "sold")?.textContent).toBe("25m"));
      expect(reads).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
      vi.unstubAllGlobals();
    }
  });

  it("does not subscribe to earnings on a page with no earned counter", () => {
    mountHome();
    expect(FakeEventSource.last?.url).not.toContain("earnings");
  });
});

// ── The Teams board (spec 032): the third segment, live like the other two ─────────────────────

/**
 * The front page on `?market=teams`, as `BoardSection` renders it: the Teams list on its own topic
 * with its own counter pair, and the feed. `maria` is on it as well as on the Humans board a
 * person's page would show, so the routing assertion has a shared handle to be wrong about.
 */
function mountTeams(): Live {
  document.body.innerHTML = `
    <section>
      <p data-counters="team">
        <span data-counter="claims" data-count="2">2</span>
        <span data-counter="paid" data-minor="1000">$10.00</span>
      </p>
      <div>
        <ol data-live-list data-live-market="team" data-live-topics="boards//team">
          ${row("stack-smiths", 600, 1)}
          ${row("maria", 400, 2)}
        </ol>
      </div>
    </section>
    <ol data-live-feed data-live-cap="5"></ol>`;
  return evaluatePatcher();
}

/**
 * 🛑 What these four do and do not prove. The patcher has no Teams code of its own — it reads the
 * market and the topic off the list's markup — so the first two would pass with spec 032 reverted:
 * they are GUARDS on that market-blind contract, which the Teams board depends on (a patcher that
 * grew a `["human", "agent"]` table would fail them), not evidence of a change. The half that IS
 * the change — the Teams list declaring `boards//team` and `board/{tag}//team` — is asserted on the
 * server's own HTML in `team-board.ssr.test.tsx`. The last two do test new code: the feed item's
 * "Team" and its board link.
 */
describe("the patcher on the Teams board", () => {
  it("subscribes to the Teams board's topic, exactly as the ranks plugin publishes it", () => {
    mountTeams();
    expect(FakeEventSource.last?.url).toBe("/rt/sse?topics=boards%2F%2Fteam");
  });

  it("patches a team's claim into the Teams board and counts it there", () => {
    const live = mountTeams();
    live.patch({
      seller: "maria",
      tag: "rust",
      market: "team",
      amount_minor: 500,
      total_today_minor: 900,
      first_claim: false,
    });
    expect(boardAmount("team", "maria")).toBe("$9.00");
    expect(boardHandles("team")).toEqual(["maria", "stack-smiths"]);
    expect(counter("team", "paid")?.getAttribute("data-minor")).toBe("1500");

    // Control: a claim on another board — the same handle — moves nothing here (D54).
    live.patch({ seller: "stack-smiths", market: "human", total_today_minor: 99_000 });
    expect(boardAmount("team", "stack-smiths")).toBe("$6.00");
    expect(boardHandles("team")).toEqual(["maria", "stack-smiths"]);
  });

  /**
   * US2.4: a team's claim reads as a team's, and its tag links the board it was paid onto — the
   * same item the server writes (`ActivityItem` in `routes/index.tsx`), so a row that arrived on
   * the stream is not a lesser row than the one a reload would draw.
   */
  it("writes a team's feed item as a team's, linking the Teams board", () => {
    const live = mountTeams();
    live.patch({ seller: "stack-smiths", tag: "rust", market: "team", total_today_minor: 600 });
    const item = document.querySelector("[data-live-feed] .activity-item");
    expect(item?.textContent).toMatch(/^Team stack-smiths has paid for rank in rust \$6\.00 /);
    expect(item?.querySelector(".activity-what a")?.getAttribute("href")).toBe(
      "/tag/rust?market=teams",
    );
    // Text, never markup: the word and the sentence are text nodes beside the two links.
    expect(item?.querySelectorAll("a")).toHaveLength(2);
    expect(item?.querySelector(".handle")?.textContent).toBe("stack-smiths");
  });

  it("links an agent's claim to the Agents board, and a person's to the bare tag — the control", () => {
    const live = mountTeams();
    live.patch({ seller: "atlas", tag: "go", market: "agent", total_today_minor: 500 });
    live.patch({ seller: "sam", tag: "seo", market: "human", total_today_minor: 500 });
    const [person, agent] = document.querySelectorAll("[data-live-feed] .activity-item");
    expect(agent?.querySelector(".activity-what a")?.getAttribute("href")).toBe(
      "/tag/go?market=agents",
    );
    expect(agent?.textContent).toMatch(/^atlas has paid for rank in go /);
    expect(person?.querySelector(".activity-what a")?.getAttribute("href")).toBe("/tag/seo");
    expect(person?.textContent).toMatch(/^sam has paid for rank in seo /);
  });
});

// ── The tag page: both markets stacked, each paged, on ONE stream ──────────────────────────────

/**
 * One market's board on a tag page, as `MarketBoard` in `routes/tag/[slug].tsx` renders it around
 * the shared row: the list carries its market, the PUBLISHED topic (`board/{tag}/{locale}/{market}`,
 * the locale empty on the unscoped board — a prettier alias would subscribe to silence), its page's
 * rank base, and `data-live-keep-order` on the time-sold and earned orderings.
 */
function tagBoard(
  market: "human" | "agent",
  rows: string,
  options: { base?: number; keepOrder?: boolean } = {},
): string {
  const keep = options.keepOrder ? ' data-live-keep-order=""' : "";
  return `<section class="board-section" aria-labelledby="board-${market}">
      <div class="board-live board-table board-rows">
        <ol class="board-list" data-live-list data-live-market="${market}"
            data-live-topics="board/rust//${market}"${keep} data-rank-base="${options.base ?? 0}">
          ${rows}
        </ol>
      </div>
    </section>`;
}

/** Every stream the patcher opened while the tag page mounted. A page gets exactly one. */
let opened: string[] = [];

/**
 * The tag page, with a transport that also COUNTS: `FakeEventSource.last` alone would read the
 * same whether the patcher opened one stream or one per board, and one per board is the fan-out
 * cost the single connection exists to avoid.
 */
function mountTag(...boards: string[]): Live {
  opened = [];
  (globalThis as unknown as { EventSource: unknown }).EventSource = class extends FakeEventSource {
    constructor(url: string) {
      super(url);
      opened.push(url);
    }
  };
  document.body.innerHTML = `<main class="board">${boards.join("")}</main>`;
  return evaluatePatcher();
}

const boardRanks = (market: string) =>
  [...document.querySelectorAll(`[data-live-market="${market}"] [data-rank]`)].map(
    (el) => el.textContent,
  );

describe("the patcher on a tag page's two stacked boards", () => {
  /**
   * 🔴 D54 on the tag page. Both markets are on one page now (no switch), the
   * ranks plugin publishes each on its own channel, and the page opens ONE stream over both — so
   * the routing is the patcher's: a frame lands on the list whose market it names and on no other,
   * even for a handle that stands on both boards, the only arrangement in which a market-blind
   * patcher looks correct.
   *
   * Real frames through the transport rather than `__everNowLive.patch`: the topic names and the
   * frame's `market` are the contract under test, and calling the router directly skips half of it.
   * The human board is on its second page (`?hp=2`) and the agent board on its first, so each list
   * renumbers from its OWN base — a base read off the wrong list prints ranks nobody holds.
   */
  it("opens one stream for both markets and routes each frame to the board it names", () => {
    mountTag(
      tagBoard("human", `${row("maria", 9_500, 11)}${row("sam", 4_200, 12)}`, { base: 10 }),
      tagBoard("agent", `${row("atlas-proc", 3_000, 1)}${row("maria", 1_100, 2)}`),
    );
    expect(opened).toEqual([
      `/rt/sse?topics=${encodeURIComponent("board/rust//human,board/rust//agent")}`,
    ]);

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "rust",
      market: "agent",
      amount_minor: 3_900,
      total_today_minor: 5_000,
      first_claim: false,
    });
    // The agent board's maria passed atlas-proc and the list renumbered from #1…
    expect(boardHandles("agent")).toEqual(["maria", "atlas-proc"]);
    expect(boardAmount("agent", "maria")).toBe("$50.00");
    expect(boardRanks("agent")).toEqual(["#1", "#2"]);
    // …while the human board's maria — the same handle, the other board — kept the figure, the
    // place and the rank the server wrote.
    expect(boardAmount("human", "maria")).toBe("$95.00");
    expect(boardHandles("human")).toEqual(["maria", "sam"]);
    expect(boardRanks("human")).toEqual(["#11", "#12"]);

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "sam",
      tag: "rust",
      market: "human",
      amount_minor: 5_600,
      total_today_minor: 9_800,
      first_claim: false,
    });
    // Page two re-sorts and numbers from its own first rank, #11 — not #1, and not the agent
    // board's base.
    expect(boardHandles("human")).toEqual(["sam", "maria"]);
    expect(boardAmount("human", "sam")).toBe("$98.00");
    expect(boardRanks("human")).toEqual(["#11", "#12"]);
    // And the agent board is exactly where the first frame left it.
    expect(boardHandles("agent")).toEqual(["maria", "atlas-proc"]);
    expect(boardAmount("agent", "maria")).toBe("$50.00");
  });

  /**
   * D56's other orderings (`?sort=hours`, `?sort=earned`): the rows are in time-sold order, so a
   * claim is a new FIGURE and not a new ORDER. The figure moves — the number a reader is looking
   * at is always current — and the list stays in the order its own control says it is in. No
   * "New order available" either, held or not: offering an order the list will never take is the
   * same lie pointed the other way.
   *
   * Each frame lifts a row that is NOT first above every other, so on a list ordered by amount the
   * same frame re-sorts (as the first test here, and "reorders when the amounts change…", show).
   * The patched figure is the control that the frame really landed.
   */
  it("keeps a list ordered by another column in its order, and still updates the figure", () => {
    const live = mountTag(
      // Time-sold order: sam has sold the most hours and paid the least.
      tagBoard(
        "human",
        `${row("sam", 1_100, 3)}${row("maria", 9_500, 1)}${row("ingrid", 4_200, 2)}`,
        {
          keepOrder: true,
        },
      ),
    );
    const list = document.querySelector("[data-live-list]") as HTMLElement;

    FakeEventSource.last?.emit("rank.claimed", {
      seller: "ingrid",
      tag: "rust",
      market: "human",
      total_today_minor: 50_000,
    });
    expect(boardAmount("human", "ingrid")).toBe("$500.00");
    expect(boardHandles("human")).toEqual(["sam", "maria", "ingrid"]);
    expect(live.hasPendingOrder()).toBe(false);
    expect(document.querySelector(".order-notice")).toBeNull();

    // Under a pointer it is no different: the figure moves, and neither the order nor a notice
    // follows — not while held, and not when the pointer leaves.
    list.dispatchEvent(new Event("pointerenter"));
    FakeEventSource.last?.emit("rank.claimed", {
      seller: "maria",
      tag: "rust",
      market: "human",
      total_today_minor: 90_000,
    });
    expect(boardAmount("human", "maria")).toBe("$900.00");
    expect(live.hasPendingOrder()).toBe(false);
    expect(document.querySelector(".order-notice")).toBeNull();
    list.dispatchEvent(new Event("pointerleave"));
    expect(boardHandles("human")).toEqual(["sam", "maria", "ingrid"]);
  });

  /**
   * Spec 036: a FILTERED board, even on the paid ordering. Its rows are the matches, each at its
   * place on the unfiltered board — #4, #7, #9 — and the route renders it with its order held
   * (`data-live-keep-order`) on the board's own topic. A claim patches the figure; it never
   * re-sorts the list, and never renumbers #4, #7, #9 into #1, #2, #3, which are ranks the rows
   * do not hold. The patcher needed no change for this, so its bytes did not move.
   *
   * The control is the same frame on the same rows WITHOUT the hold: there it re-sorts and
   * renumbers from the page's base, which is right for a whole board and wrong for a filtered one.
   */
  it("keeps a filtered board's unfiltered ranks: the figure patches, the ranks hold", () => {
    const rows = `${row("ana", 9_000, 4)}${row("bo", 7_000, 7)}${row("cy", 5_000, 9)}`;
    mountTag(tagBoard("agent", rows, { keepOrder: true }));
    const frame = { seller: "cy", tag: "rust", market: "agent", total_today_minor: 99_000 };
    FakeEventSource.last?.emit("rank.claimed", frame);
    expect(boardAmount("agent", "cy")).toBe("$990.00");
    expect(boardHandles("agent")).toEqual(["ana", "bo", "cy"]);
    expect(boardRanks("agent")).toEqual(["#4", "#7", "#9"]);
    // Control: unheld, the same frame re-sorts the list and renumbers it.
    mountTag(tagBoard("agent", rows));
    FakeEventSource.last?.emit("rank.claimed", frame);
    expect(boardHandles("agent")).toEqual(["cy", "ana", "bo"]);
    expect(boardRanks("agent")).toEqual(["#1", "#2", "#3"]);
  });
});
