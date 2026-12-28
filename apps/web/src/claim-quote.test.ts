// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the claim widget's rank preview (`src/live/claim-quote.js`, shipped minified as
 * `public/claim-quote.js`).
 *
 * Same discipline as the patcher's tests: a real DOM, the real source evaluated rather than a
 * copy, and only the TRANSPORT substituted — `fetch` is replaced with a fake that answers in the
 * shape `/v1/boards/preview` really sends (verified on the Rust side by the ranks crate's
 * `rank_preview` tests). Substituting the socket is fair; substituting the DOM would not be.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";

const SCRIPT = readFileSync(join(import.meta.dirname, "live", "claim-quote.js"), "utf8");

type Quote = {
  quote: () => void;
  toMinor: (text: string) => number | null;
  money: (minor: number, cents: boolean) => string;
  /** The smallest amount this deployment sells, or `null` when the card stated no floor. */
  floor: () => number | null;
};

/** Every preview request the script made, in order — the URL is the assertion surface. */
let asked: string[] = [];
/** Answers handed back in order; a function may defer, which is how out-of-order is staged. */
let answers: (Record<string, unknown> | Promise<Record<string, unknown>>)[] = [];

function fakeFetch(url: string): Promise<{ ok: boolean; json: () => Promise<unknown> }> {
  asked.push(url);
  const answer = answers.shift() ?? { rank: 1, sellers: 0, top_minor: 0 };
  return Promise.resolve({ ok: true, json: () => Promise.resolve(answer) });
}

/**
 * The widget as `routes/index.tsx` renders it — the attributes the two files agree on.
 *
 * `floors` is the pair the server states on the card (`data-entry-minor` / `data-top-up-minor`).
 * They are $5 apiece today and are two independently movable numbers (D90 §2), so the tests below
 * drive both the collapsed sentence and the separated one rather than assuming they stay equal.
 */
function mount(
  amount = "5",
  market = "human",
  floors: { entry?: number | null; topUp?: number | null } = {},
): Quote {
  const entry = floors.entry === undefined ? 500 : floors.entry;
  const topUp = floors.topUp === undefined ? 500 : floors.topUp;
  const attr = (name: string, value: number | null) =>
    value === null ? "" : ` ${name}="${value}"`;
  // The refusal's WORDING is the server's — `refusalTail` in `routes/index.tsx` — and the script
  // only rewrites the amount inside it. So the fixture carries the sentence the same way the
  // initial HTML does, and the assertions below read the composed `textContent`. Faking the
  // sentence in the script instead would test a code path that does not exist (the build's
  // 1,024 B gzipped budget for this file is what keeps the prose on the server).
  const tail =
    entry !== null && topUp !== null && entry === topUp
      ? " is under the $5 minimum for a claim or a climb."
      : " is under the $5 entry price and the $3 minimum climb.";
  document.body.innerHTML = `
    <section data-claim-widget${attr("data-entry-minor", entry)}${attr("data-top-up-minor", topUp)}>
      <form>
        <input data-claim-amount value="${amount}" />
        <select data-claim-market>
          <option value="human" ${market === "human" ? "selected" : ""}>Humans</option>
          <option value="agent" ${market === "agent" ? "selected" : ""}>Agents</option>
          <option value="team" ${market === "team" ? "selected" : ""}>Teams</option>
        </select>
      </form>
      <p data-claim-quote>
        <span data-quote-line>
          <span data-quote-amount>$5</span>
          <strong data-quote-rank data-rank-value="12">#12</strong>
          <span data-quote-market>Humans</span>
        </span>
        <span data-quote-refusal hidden><span data-refusal-amount>$5.00</span>${tail}</span>
      </p>
      <p><span data-quote-sellers>27</span><span data-quote-top>$480.00</span></p>
    </section>`;
  new Function(SCRIPT)();
  return (window as unknown as { __everNowClaimQuote: Quote }).__everNowClaimQuote;
}

const line = () => document.querySelector<HTMLElement>("[data-quote-line]");
const refusal = () => document.querySelector<HTMLElement>("[data-quote-refusal]");

const text = (selector: string) => document.querySelector(selector)?.textContent;
const amountBox = () => document.querySelector("[data-claim-amount]") as HTMLInputElement;

beforeEach(() => {
  asked = [];
  answers = [];
  (globalThis as unknown as { fetch: unknown }).fetch = fakeFetch;
});

describe("the claim widget's amount parser", () => {
  /** Digit math, never division: `70.35 * 100` is `7034.999…` in IEEE 754. */
  it("reads dollars as exact minor units", () => {
    const live = mount();
    expect(live.toMinor("5")).toBe(500);
    expect(live.toMinor("70.35")).toBe(7_035);
    expect(live.toMinor("70.5")).toBe(7_050);
    expect(live.toMinor("$1,234.56")).toBe(123_456);
    expect(live.toMinor("  25  ")).toBe(2_500);
  });

  /** The same refusals the server-side parser makes (`money-input.ts`), so the two agree. */
  it("refuses everything that is not a dollar amount", () => {
    const live = mount();
    expect(live.toMinor("")).toBeNull();
    expect(live.toMinor("abc")).toBeNull();
    expect(live.toMinor("5.")).toBeNull();
    expect(live.toMinor("5.123")).toBeNull();
    expect(live.toMinor("-5")).toBeNull();
    expect(live.toMinor("1e3")).toBeNull();
    // Zero is not an amount: a quote for nothing is not a quote.
    expect(live.toMinor("0")).toBeNull();
  });
});

describe("the live rank preview", () => {
  it("asks the API about the amount and board actually selected", async () => {
    const live = mount("120", "agent");
    answers.push({ rank: 3, sellers: 41, top_minor: 48_000 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#3"));

    expect(asked).toEqual(["/v1/boards/preview?market=agent&amount_minor=12000"]);
    // The machine-readable copy moves with the sentence — a stale attribute beside a fresh
    // sentence is the same lie in the other direction.
    expect(document.querySelector("[data-quote-rank]")?.getAttribute("data-rank-value")).toBe("3");
    expect(text("[data-quote-amount]")).toBe("$120");
    expect(text("[data-quote-market]")).toBe("Agents");
    expect(text("[data-quote-sellers]")).toBe("41");
    expect(text("[data-quote-top]")).toBe("$480.00");
  });

  /**
   * The third board (spec 032): Teams is a board the widget quotes, by its own name, and never the
   * Humans board standing in for it. The control is a value the select does not carry, which is
   * the Humans board — the server's own fall-open reading.
   */
  it("quotes the Teams board when Teams is selected, and names it", async () => {
    const live = mount("50");
    // Chosen the way a reader chooses it, on the control itself: happy-dom reads a `selected`
    // attribute on a select's third option as its second, which is not what a browser does.
    const select = document.querySelector("[data-claim-market]") as HTMLSelectElement;
    select.value = "team";
    expect(select.value).toBe("team");
    answers.push({ rank: 2, sellers: 6, top_minor: 9_000 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#2"));
    expect(asked).toEqual(["/v1/boards/preview?market=team&amount_minor=5000"]);
    expect(text("[data-quote-market]")).toBe("Teams");

    asked = [];
    const robots = document.createElement("option");
    robots.value = "robot";
    robots.textContent = "Robots";
    select.append(robots);
    select.value = "robot";
    expect(select.value).toBe("robot");
    answers.push({ rank: 9, sellers: 30, top_minor: 9_000 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#9"));
    expect(asked).toEqual(["/v1/boards/preview?market=human&amount_minor=5000"]);
    expect(text("[data-quote-market]")).toBe("Humans");
  });

  /**
   * 🔴 A stale answer beside a changed question is worse than no answer: the reader believes the
   * number is about what is in the box.
   */
  it("shows an unknown rank rather than the previous one when the amount stops parsing", async () => {
    const live = mount("120");
    answers.push({ rank: 3, sellers: 41, top_minor: 48_000 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#3"));

    amountBox().value = "twelve";
    live.quote();

    expect(text("[data-quote-rank]")).toBe("—");
    expect(text("[data-quote-amount]")).toBe("—");
    // Still one request in total: an unparseable amount is not a question worth asking the API.
    expect(asked.length).toBe(1);
  });

  /** An empty board has no leader; printing "$0.00" would invent one. */
  it("renders no leader as a dash, never as zero", async () => {
    const live = mount("5");
    answers.push({ rank: 1, sellers: 0, top_minor: 0 });
    live.quote();

    await vi.waitFor(() => expect(text("[data-quote-top]")).toBe("—"));
    expect(text("[data-quote-sellers]")).toBe("0");
  });

  /**
   * Out-of-order replies. Typing "1", "12", "120" fires three quotes; if the first answer lands
   * last, rendering it would tell the reader what $1 buys under a box reading $120.
   */
  it("drops an answer that arrives after a newer question", async () => {
    const live = mount("1");
    let releaseFirst: ((value: Record<string, unknown>) => void) | undefined;
    answers.push(
      new Promise<Record<string, unknown>>((resolve) => {
        releaseFirst = resolve;
      }),
    );
    answers.push({ rank: 3, sellers: 41, top_minor: 48_000 });

    live.quote(); // asks about $1, and the answer is held
    amountBox().value = "120";
    live.quote(); // asks about $120
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#3"));

    // The stale answer for $1 now lands. It must change nothing.
    releaseFirst?.({ rank: 99, sellers: 41, top_minor: 48_000 });
    await Promise.resolve();
    await Promise.resolve();
    expect(text("[data-quote-rank]")).toBe("#3");
  });

  /**
   * Debounced, because this fires per keystroke and the answer is a database count. Without it a
   * five-character amount is five queries against the busiest page in the product.
   */
  it("asks once for a burst of keystrokes", async () => {
    vi.useFakeTimers();
    try {
      mount("1");
      const box = amountBox();
      for (const value of ["1", "12", "120"]) {
        box.value = value;
        box.dispatchEvent(new Event("input"));
      }
      // Nothing is asked while the typing is still happening.
      expect(asked.length).toBe(0);
      vi.advanceTimersByTime(250);
      expect(asked).toEqual(["/v1/boards/preview?market=human&amount_minor=12000"]);
    } finally {
      vi.useRealTimers();
    }
  });

  /** Nothing to drive and nothing to break: a page without the widget must not fetch at all. */
  it("does nothing on a page with no claim widget", () => {
    document.body.innerHTML = "<p>no widget here</p>";
    new Function(SCRIPT)();
    expect(asked).toEqual([]);
  });
});

/**
 * The refusal below the floor.
 *
 * The card states "The entry price is $5" in its own first paragraph, and must not answer a typed
 * `4` with "$4 would rank #34 on today's Humans board" immediately underneath — a position the
 * market refuses to sell, quoted as though it were on offer. The refusal existed, but only as a
 * `422` from `POST /v1/checkout/intents`, after the visitor had filled in tag, amount, board and
 * handle on `/claim`.
 */
describe("an amount the market would refuse", () => {
  it("replaces the rank sentence with the refusal, naming both minima", async () => {
    const live = mount("4");
    answers.push({ rank: 34, sellers: 43, top_minor: 40_093 });
    live.quote();

    await vi.waitFor(() => expect(refusal()?.hidden).toBe(false));
    expect(line()?.hidden).toBe(true);
    // The $5 is the server's number, read off the card, never a literal in the script.
    // To the CENT, unlike the rank line above it: a refusal is a receipt for what was typed, and
    // rounding it to whole units rendered "$4 is under the $5 minimum" for a typed 4.99 —
    // overstating the gap by 99c and reading as though the box had been misread.
    expect(refusal()?.textContent).toContain("$4.00 is under the $5 minimum");
    // Both cases in one sentence, because the widget is anonymous and cannot know which floor
    // applies to whoever is typing — and short enough to occupy the same two lines the rank
    // sentence does at 375px, which the longer draft did not (it cost four, and reflowed 51px
    // under the box being typed into).
    expect(refusal()?.textContent).toMatch(/for a claim or a climb/i);
  });

  it("states the amount to the cent, because a refusal is a receipt", async () => {
    // 🔴 Not "$4 is under the $5 minimum" for a typed 4.99 — the board's
    // whole-unit rounding applied to a sentence that is about the gap between two numbers, which
    // overstates it by 99c and reads as though the box had been misread. The rank line above it
    // keeps rounding, because a rank column is read as "bigger than the row below" rather than as
    // a receipt.
    const live = mount("4.99");
    answers.push({ rank: 34, sellers: 43, top_minor: 40_093 });
    live.quote();
    await vi.waitFor(() => expect(refusal()?.hidden).toBe(false));
    expect(refusal()?.textContent).toContain("$4.99 is under the $5 minimum");
  });

  it("says the rank again the moment the amount reaches the floor", async () => {
    const live = mount("4");
    answers.push({ rank: 34, sellers: 43, top_minor: 40_093 });
    live.quote();
    await vi.waitFor(() => expect(refusal()?.hidden).toBe(false));

    // Exactly AT the floor is not under it — the off-by-one that would refuse the entry price
    // itself, which is the one amount the card's own headline sentence offers.
    amountBox().value = "5";
    answers.push({ rank: 30, sellers: 43, top_minor: 40_093 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#30"));
    expect(refusal()?.hidden).toBe(true);
    expect(line()?.hidden).toBe(false);
  });

  it("keeps the rank up to date underneath, because the rank is still true", async () => {
    const live = mount("4");
    answers.push({ rank: 34, sellers: 43, top_minor: 40_093 });
    live.quote();
    // Waited on the RANK, not on the refusal: the refusal is decided locally and is already on
    // screen before the request goes out, so waiting on it would pass this test before the answer
    // it is actually about had landed. (It did, the first time this was written.)
    await vi.waitFor(() =>
      expect(document.querySelector("[data-quote-rank]")?.getAttribute("data-rank-value")).toBe(
        "34",
      ),
    );
    // Where $4 WOULD stand is an honest answer; what is false is that it could be bought. A
    // machine reading `data-rank-value` gets the standing, and the sentence beside it the verdict.
    expect(refusal()?.hidden).toBe(false);
    expect(text("[data-quote-rank]")).toBe("#34");
  });

  it("separates the two sentences when the two minima are not the same number", async () => {
    // The day D90's climb moves off the entry price — the reason they stay two
    // fields. A widget that collapsed them permanently would be wrong from that morning on.
    const live = mount("2", "human", { entry: 500, topUp: 300 });
    answers.push({ rank: 40, sellers: 43, top_minor: 40_093 });
    live.quote();

    await vi.waitFor(() => expect(refusal()?.hidden).toBe(false));
    expect(refusal()?.textContent).toContain("$2.00 is under the $5 entry price");
    expect(refusal()?.textContent).toContain("$3 minimum climb");
    expect(refusal()?.textContent).not.toMatch(/for a claim or a climb/i);
    // And the FLOOR is the lower of the two: $3 is sellable as a climb, so it is not refused.
    expect(live.floor()).toBe(300);
  });

  it("does not refuse a half-typed amount", async () => {
    const live = mount("4");
    answers.push({ rank: 34, sellers: 43, top_minor: 40_093 });
    live.quote();
    await vi.waitFor(() => expect(refusal()?.hidden).toBe(false));

    amountBox().value = "";
    live.quote();
    // An empty box is not an amount under the minimum — it is no question at all, and a verdict
    // on it would be a refusal nobody asked for.
    expect(refusal()?.hidden).toBe(true);
    expect(line()?.hidden).toBe(false);
    expect(text("[data-quote-rank]")).toBe("—");
  });

  it("refuses nothing when the server stated no floor", async () => {
    // The control for every assertion above: with the attributes absent the widget must behave
    // exactly as it did before this feature existed. A client that invented a minimum would
    // refuse amounts a differently-configured deployment sells.
    const live = mount("1", "human", { entry: null, topUp: null });
    answers.push({ rank: 44, sellers: 43, top_minor: 40_093 });
    live.quote();
    await vi.waitFor(() => expect(text("[data-quote-rank]")).toBe("#44"));
    expect(live.floor()).toBeNull();
    expect(refusal()?.hidden).toBe(true);
    expect(line()?.hidden).toBe(false);
  });
});
