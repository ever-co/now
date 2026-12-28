// SPDX-License-Identifier: Apache-2.0
/**
 * The shared board row (`board/rows.tsx`), rendered the way the server sends it.
 *
 * Two things are pinned here. The live patcher's DOM contract — a row is
 * `li.board-row[data-handle][data-basis]`, its only `[data-rank]` reads `#N`, and its only
 * `[data-amount]` is the paid figure inside `.tip-paid` — because `patcher.js` writes into the FIRST
 * `[data-amount]` it finds and sorts by it, so a second one anywhere earlier in a row would make it
 * patch and sort the wrong number. And the shared row: every detail always shown,
 * the buyer count as a badge, the pause as an icon, the tags as names, the agent disclosure and its
 * concurrency on agent rows.
 *
 * The HTML string is parsed with happy-dom so the assertions read structure rather than regexes.
 */

import { Window } from "happy-dom";
import { renderToString } from "solid-js/web";
import { describe, expect, it } from "vitest";

import { daySpan, PAUSED_LABEL } from "~/board-format";
import { SELLER_LINK_REL } from "~/profile/view";
import type { BoardEntry } from "~/server/board";
import type { GlobalBoardEntry } from "~/server/boards";

import {
  BoardColumns,
  BoardRows,
  BoardStats,
  RankLegend,
  type RowData,
  rowFromGlobal,
  rowFromTag,
  soldTile,
  tipMomentsHtml,
} from "./rows";

function global(overrides: Partial<GlobalBoardEntry> = {}): GlobalBoardEntry {
  return {
    rank: 1,
    seller: "maya-chen",
    paid_minor: 21_000,
    currency: "USD",
    seconds_sold: 7_200,
    seconds_counted: 7_200,
    seconds_withheld: 0,
    seconds_excluded: 0,
    hours_capped: false,
    hours_definition: "v1",
    earned_minor: 12_000,
    earned_counted_minor: 12_000,
    earned_excluded_minor: 0,
    earned_unattributed_minor: 0,
    earned_definition: "v1",
    block_nanos: null,
    display_name: null,
    bio: null,
    kind: "human",
    concurrency: 1,
    distinct_buyers: 0,
    paused: false,
    basis: "paid",
    span_earned_minor: 0,
    links: [],
    tags: [],
    ...overrides,
  };
}

function tagEntry(overrides: Partial<BoardEntry> = {}): BoardEntry {
  return {
    rank: 2,
    handle: "otto-agent",
    kind: "agent",
    displayName: "Otto",
    bio: "Reviews pull requests.",
    links: [],
    amountMinor: 4_000,
    slotPreset: "quarter_hour",
    secondsSold: 3_600,
    secondsCounted: 3_600,
    secondsWithheld: 0,
    secondsExcluded: 0,
    hoursCapped: false,
    hoursDefinition: "v1",
    earnedMinor: 0,
    earnedCountedMinor: 0,
    earnedExcludedMinor: 0,
    earnedUnattributedMinor: 0,
    earnedDefinition: "v1",
    distinctBuyers: 1,
    paused: false,
    concurrency: 8,
    rankedSince: "2026-09-20T10:00:00Z",
    lastClaimedAt: "2026-10-20T14:02:00Z",
    tags: [
      { tag: "design", rank: 2 },
      { tag: "code-review", rank: 1 },
    ],
    ...overrides,
  };
}

const ROWS: readonly RowData[] = [
  // A paid row with everything: a name, tags, links, a bio, buyers.
  rowFromGlobal(
    global({
      display_name: "Maya Chen",
      bio: "Product designer. Ten years of design systems, onboarding flows and the odd brand.",
      distinct_buyers: 3,
      links: [
        { id: "l1", kind: "website", url: "https://maya.example", label: "maya.example" },
        { id: "l 2", kind: "custom", url: "https://cal.example/maya", label: null },
      ],
      tags: [
        { tag: "design", rank: 1 },
        { tag: "ux research", rank: 4 },
      ],
    }),
  ),
  // An agent that serves several buyers at once, paused.
  rowFromGlobal(
    global({
      rank: 2,
      seller: "otto-agent",
      paid_minor: 500,
      kind: "agent",
      concurrency: 32,
      paused: true,
    }),
  ),
  // An earned rank: paid nothing, ranked by what it earned in the span (D114).
  rowFromGlobal(
    global({
      rank: 3,
      seller: "lena",
      paid_minor: 0,
      basis: "earned",
      span_earned_minor: 124_000,
      earned_minor: 124_000,
      earned_counted_minor: 124_000,
    }),
  ),
];

function parse(html: string): Document {
  const window = new Window();
  window.document.body.innerHTML = html;
  return window.document as unknown as Document;
}

function render(props: Parameters<typeof BoardRows>[0]): Element[] {
  const doc = parse(
    renderToString(() => (
      <ol>
        <BoardRows {...props} />
      </ol>
    )),
  );
  return [...doc.querySelectorAll("ol > li")];
}

/** What a sighted reader sees: the text minus screen-reader-only spans (attributes are not text). */
function visibleText(node: Element): string {
  const copy = node.cloneNode(true) as Element;
  for (const hidden of copy.querySelectorAll(".sr-only")) hidden.remove();
  return (copy.textContent ?? "").replace(/\s+/g, " ").trim();
}

describe("the shared board row", () => {
  it("keeps the patcher's contract on every row: one #N rank, one amount, inside the paid tip", () => {
    const rows = render({ rows: ROWS, span: "today" });
    expect(rows).toHaveLength(3);
    rows.forEach((row, i) => {
      expect(row.classList.contains("board-row")).toBe(true);
      expect(row.getAttribute("data-handle")).toBe(ROWS[i]?.handle);
      expect(row.getAttribute("data-basis")).toBe(ROWS[i]?.basis);

      const ranks = row.querySelectorAll("[data-rank]");
      expect(ranks).toHaveLength(1);
      expect(ranks[0]?.textContent).toBe(`#${i + 1}`);

      const amounts = row.querySelectorAll("[data-amount]");
      expect(amounts).toHaveLength(1);
      const amount = row.querySelector("[data-amount]");
      expect(amount?.tagName).toBe("B");
      expect(amount?.closest(".tip-paid")).not.toBeNull();
      expect(amount?.getAttribute("data-amount")).toBe(String(ROWS[i]?.paidMinor));
    });
  });

  it("says paid or earned in the rank's tooltip, with the board's span", () => {
    const [paid, , earned] = render({ rows: ROWS, span: "today" });
    expect(paid?.querySelector(".tip-paid")?.textContent?.trim()).toBe("Paid $210 for rank today");
    expect(earned?.getAttribute("data-basis")).toBe("earned");
    expect(earned?.querySelector(".tip-earned")?.textContent?.trim()).toBe("Earned $1,240 today");
    const now = new Date("2026-10-20T16:00:00Z");
    const [day] = render({ rows: ROWS.slice(0, 1), span: daySpan("2026-10-18", now) });
    expect(day?.querySelector(".tip-paid")?.textContent?.trim()).toBe(
      "Paid $210 for rank on 18 Oct",
    );
    // A closed day from another year names the year; the day is the board's UTC day either way.
    expect(daySpan("2025-12-31", now)).toBe("on 31 Dec 2025");
  });

  it("shows the seller's name, tags, links and bio — always, with no details control", () => {
    const [row] = render({ rows: ROWS, span: "today" });
    if (!row) throw new Error("no row");
    const handle = row.querySelector("a.handle");
    expect(handle?.getAttribute("href")).toBe("/@maya-chen");
    expect(handle?.textContent).toBe("Maya Chen");
    expect(row.querySelector(".row-handle")?.textContent).toBe("maya-chen");

    const tags = [...row.querySelectorAll(".seller-meta a.tag-chip-sm")];
    // "#design": a tag can be any word, and a chip whose whole text is "go" says nothing.
    expect(tags.map((a) => a.textContent)).toEqual(["#design", "#ux research"]);
    expect(tags.map((a) => a.getAttribute("href"))).toEqual(["/tag/design", "/tag/ux%20research"]);

    const links = [...row.querySelectorAll(".seller-meta .seller-links a")];
    expect(links.map((a) => a.getAttribute("href"))).toEqual(["/out/l1", "/out/l%202"]);
    expect(links.every((a) => a.getAttribute("rel") === SELLER_LINK_REL)).toBe(true);
    expect(links.map((a) => a.textContent)).toEqual(["maya.example", "cal.example"]);

    expect(row.querySelector("p.seller-bio")?.textContent).toMatch(/^Product designer\./);
    expect(visibleText(row)).not.toMatch(/See details|View profile|Hide details/);
    expect(row.querySelector(".row-see, .row-more")).toBeNull();
  });

  it("reserves the tags line and the bio on a row with neither", () => {
    const [, bare] = render({ rows: ROWS, span: "today" });
    if (!bare) throw new Error("no row");
    expect(bare.querySelector(".seller-meta")).not.toBeNull();
    expect(bare.querySelector(".seller-meta")?.children).toHaveLength(0);
    expect(bare.querySelector("p.seller-bio")?.textContent).toBe("");
    // No name, so the anchor already is the handle and it is not printed twice.
    expect(bare.querySelector("a.handle")?.textContent).toBe("otto-agent");
    expect(bare.querySelector(".row-handle")).toBeNull();
  });

  it("counts buyers as a badge whose noun lives in the tooltip, and only when there are some", () => {
    const [withBuyers, without] = render({ rows: ROWS, span: "today" });
    const badge = withBuyers?.querySelector(".buyers");
    expect(badge?.getAttribute("title")).toMatch(
      /^Sold to 3 buyers \(separate buyer accounts\)\. .* upper bound on independence/,
    );
    // The people glyph is the sheet's (`.buyers::after`), not markup: no SVG per row.
    expect(badge?.querySelector("svg")).toBeNull();
    if (!badge) throw new Error("no badge");
    expect(visibleText(badge)).toBe("3");
    expect(without?.querySelector(".buyers")).toBeNull();
  });

  it("discloses an agent and its concurrency on the row, and marks a pause with an icon", () => {
    const [human, agent] = render({ rows: ROWS, span: "today" });
    expect(agent?.querySelector(".seller-line .badge")?.textContent?.trim()).toBe("agent");
    const parallel = agent?.querySelector(".seller-line .parallel");
    expect(parallel?.textContent).toBe("×32");
    expect(parallel?.getAttribute("title")).toBe("Serves 32 buyers at once");
    expect(human?.querySelector(".badge, .parallel")).toBeNull();

    const paused = agent?.querySelector(".seller-line .paused");
    expect(paused?.textContent).toBe("⏸");
    expect(paused?.getAttribute("title")).toBe("Paused: not selling right now");
    expect(paused?.getAttribute("role")).toBe("img");
    expect(paused?.getAttribute("aria-label")).toBe("Paused, not selling right now");
    if (!agent) throw new Error("no row");
    // The words are the tooltip's and the accessible name's now, not a visible label.
    expect(visibleText(agent)).not.toContain(PAUSED_LABEL);
    expect(human?.querySelector(".paused")).toBeNull();
  });

  it("leaves the pause off a closed day's board", () => {
    const rows = render({ rows: ROWS, span: "on 18 Oct", livePause: false });
    expect(rows.some((row) => row.querySelector(".paused"))).toBe(false);
  });

  it("puts the tag board's extras inside the paid tip without adding a second amount", () => {
    const now = new Date("2026-10-20T16:00:00Z");
    const row = rowFromTag(tagEntry(), "design");
    const [li] = render({
      rows: [row],
      span: "today",
      tipExtra: (r) => ` on design${tipMomentsHtml(r, now)}`,
    });
    if (!li) throw new Error("no row");
    const tip = li.querySelector(".tip-paid");
    expect(tip?.textContent?.replace(/\s+/g, " ").trim()).toBe(
      "Paid $40 for rank today on design · claimed 14:02 UTC · ranked since 20 Sep",
    );
    const claimed = tip?.querySelector("time[data-ago]");
    expect(claimed?.getAttribute("datetime")).toBe("2026-10-20T14:02:00Z");
    // A date does not age, so the patcher must leave it alone.
    expect(tip?.querySelectorAll("time[data-ago]")).toHaveLength(1);
    expect(li.querySelectorAll("[data-amount]")).toHaveLength(1);
    expect(li.querySelectorAll("[data-rank]")).toHaveLength(1);
  });

  /**
   * Each row's inside is one escaped string (bytes on the front page — see `rowInnerHtml`), so
   * everything a seller wrote reaches the markup through `esc` and nowhere else. Hostile text in
   * every seller-supplied field must arrive as text: no element of its own, no attribute broken out
   * of, and the words still there for a reader.
   */
  it("escapes everything a seller wrote, in every field the row prints", () => {
    const hostile = global({
      seller: "evil-seller",
      display_name: '<img src=x onerror="alert(1)">Eve',
      bio: '</p><script>alert(2)</script><p class="x">',
      links: [{ id: 'l"1', kind: "website", url: "https://x.example", label: '"><b>bold</b>' }],
      tags: [{ tag: 'a"b<i>', rank: 1 }],
      distinct_buyers: 2,
    });
    const [li] = render({ rows: [rowFromGlobal(hostile)], span: "today" });
    if (!li) throw new Error("no row");
    // The controls: the row rendered, and each hostile string is present as text.
    expect(li.querySelector("a.handle")?.textContent).toBe('<img src=x onerror="alert(1)">Eve');
    expect(li.querySelector(".seller-bio")?.textContent).toBe(
      '</p><script>alert(2)</script><p class="x">',
    );
    expect(li.querySelector(".seller-links a")?.textContent).toBe('"><b>bold</b>');
    expect(li.querySelector(".row-tagline a")?.textContent).toBe('#a"b<i>');
    // And none of it became markup.
    // (The tooltip's own `<b>`s are the row's; the seller-written block may hold no element of
    // the seller's making.)
    expect(li.querySelectorAll("img, script, .seller-block b, .seller-block i")).toHaveLength(0);
    expect(li.querySelectorAll(".seller-bio ~ p, p.x")).toHaveLength(0);
    expect(li.querySelector(".seller-links a")?.getAttribute("href")).toBe("/out/l%221");
    expect(li.querySelector(".row-tagline a")?.getAttribute("href")).toBe("/tag/a%22b%3Ci%3E");
  });
});

describe("the row adapters", () => {
  it("reads a tag board row as a paid, dollar row, without the board's own tag", () => {
    const row = rowFromTag(tagEntry(), "design");
    expect(row.basis).toBe("paid");
    expect(row.currency).toBe("USD");
    expect(row.paidMinor).toBe(4_000);
    expect(row.handle).toBe("otto-agent");
    expect(row.displayName).toBe("Otto");
    expect(row.tags.map((t) => t.tag)).toEqual(["code-review"]);
    expect(rowFromTag(tagEntry()).tags.map((t) => t.tag)).toEqual(["design", "code-review"]);
  });

  it("survives a global row from an API that sends no tags, links or basis", () => {
    const old = { ...global(), tags: undefined, links: undefined, basis: undefined };
    const row = rowFromGlobal(old as unknown as GlobalBoardEntry);
    expect(row.tags).toEqual([]);
    expect(row.links).toEqual([]);
    expect(row.basis).toBe("paid");
    expect(row.spanEarnedMinor).toBe(0);
  });
});

describe("the header row", () => {
  it("names the four columns, and explains # only where the rows are not in rank order", () => {
    const paid = parse(renderToString(() => <BoardColumns />));
    const cells = [...paid.querySelectorAll(".board-cols > span")];
    expect(cells.map((cell) => cell.textContent?.trim())).toEqual([
      "#",
      "Seller",
      "Time sold",
      "Earned",
    ]);
    expect(cells[0]?.getAttribute("title")).toBeNull();
    const hours = parse(renderToString(() => <BoardColumns sort="hours" />));
    expect(hours.querySelector(".board-cols > span")?.getAttribute("title")).toMatch(/paid for/);
  });

  it("keys both rank colours, or only the paid one on a board with no earned section", () => {
    const both = parse(renderToString(() => <RankLegend />));
    expect(both.querySelector(".legend-paid")?.textContent).toBe("Paid for rank");
    expect(both.querySelector(".legend-earned")?.textContent).toBe("Earned by sales");
    const paidOnly = parse(renderToString(() => <RankLegend earned={false} />));
    expect(paidOnly.querySelector(".legend-earned")).toBeNull();
  });
});

describe("the board's figure tiles", () => {
  /** Each tile as "value label", in document order. */
  const tiles = (html: string) =>
    [...parse(html).querySelectorAll(".board-counters .counter")].map((tile) =>
      tile.textContent?.replace(/\s+/g, " ").trim(),
    );

  it("shows Earned, Time sold, Ranks claimed and Paid for rank, in that order", () => {
    const html = renderToString(() => (
      <BoardStats claims={2} paidMinor={1_000} earnedMinor={444_400} secondsSold={19_200} />
    ));
    expect(tiles(html)).toEqual([
      "$4,444.00 earned",
      "5h time sold",
      "2 ranks claimed",
      "$10.00 paid for rank",
    ]);
    // Never a bare "claims": a reader takes a claim for a refund.
    expect(html).not.toMatch(/>\s*claims?\s*</);
    // Off the live boards, no tile carries a hook the patcher could write today's numbers into.
    expect(html).not.toContain("data-counter");
  });

  it("formats time sold as the rows do, and a total of nothing as zero hours", () => {
    expect(soldTile(19_200)).toBe("5h");
    expect(soldTile(1_500)).toBe("25m");
    expect(soldTile(0)).toBe("0h");
  });

  it("leaves off a tile whose figure the board's API does not send", () => {
    // A tag board counts its ranks claimed only, so it has the one tile and no zeros for the rest.
    expect(tiles(renderToString(() => <BoardStats claims={1} />))).toEqual(["1 rank claimed"]);
    // An API that sends no time-sold total: the other three, still in order.
    const html = renderToString(() => <BoardStats claims={3} paidMinor={0} earnedMinor={0} />);
    expect(tiles(html)).toEqual(["$0.00 earned", "3 ranks claimed", "$0.00 paid for rank"]);
  });

  it("gives today's tiles the patcher's hooks, time sold among them", () => {
    const html = renderToString(() => (
      <BoardStats claims={1} paidMinor={500} earnedMinor={0} secondsSold={0} live="human" />
    ));
    const doc = parse(html);
    expect(doc.querySelector('[data-counters="human"]')).not.toBeNull();
    expect(doc.querySelector('[data-counter="claims"]')?.getAttribute("data-count")).toBe("1");
    expect(doc.querySelector('[data-counter="paid"]')?.getAttribute("data-minor")).toBe("500");
    expect(doc.querySelector('[data-counter="earned"]')?.getAttribute("data-minor")).toBe("0");
    expect(doc.querySelector('[data-counter="sold"]')?.textContent).toBe("0h");
    // The live label is the plural whatever the number: the patcher moves the number, not the noun.
    expect(tiles(html)[2]).toBe("1 ranks claimed");
  });
});
