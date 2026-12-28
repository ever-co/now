// SPDX-License-Identifier: Apache-2.0
/**
 * What a visitor reads when the market has ONE of something.
 *
 * ## Why this file exists rather than a note in a review
 *
 * Ever Now has one seller today. Every counted noun on the site is therefore rendering its singular
 * case on every visit, and every "showing the top 25" is a disclosure about rows that do not
 * exist. That is not an edge case here — it is the ONLY case a real visitor has ever seen, and
 * the seeded corpus the performance matrix runs against (2,032 tags, 100k rows) is what made it
 * invisible: every fixture, every screenshot and every measurement was taken on a market big
 * enough for the plural to be right.
 *
 * So this suite renders the real routes, through the real SSR path, over a payload with exactly
 * one row in it, and reads the prose. It is the market a stranger meets, and it has to read like
 * a product rather than like a template with a number pushed through it.
 *
 * ## The control discipline
 *
 * Every assertion of the singular form is paired with the SAME page rendered over a MANY-row
 * payload, asserting the plural. A test that only pinned "1 tag" would pass on a build that had
 * hardcoded the singular; a test that only pinned "2,032 tags" is the test that was already
 * passing while the site said "1 tags". Both directions, or neither is evidence.
 *
 * `renderToStringAsync`, not `renderToString`: these routes resolve their data through
 * `createAsync(..., { deferStream: true })`, which is exactly the thing that puts the rows in the
 * first byte. A synchronous render would assert on a shell and prove nothing about the page a
 * crawler or a JavaScript-less visitor is sent.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type Component, Suspense } from "solid-js";
import { getAssets, type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { GlobalBoard } from "./server/boards";
import type { TagIndex, TagPage, TagRow } from "./server/tags";

// Nothing here may reach a network: an unmocked module would make the assertions depend on
// whatever happens to be listening on 8080 on the machine running the suite.
process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";

const tagIndex = vi.fn<(limit: number) => Promise<TagIndex>>();
const tagPage = vi.fn<(after: string, size: number) => Promise<TagPage>>();
const boardForTag = vi.fn();

vi.mock("~/server/tags", async () => {
  // `filterTags`, `splitPage` and `money` are pure and are the code under test as much as the
  // route is — importing the real ones keeps the mock to the two functions that would otherwise
  // open a socket.
  const real = await vi.importActual<typeof import("./server/tags")>("./server/tags");
  return {
    ...real,
    tagIndex: (l: number) => tagIndex(l),
    tagPage: (a: string, s: number) => tagPage(a, s),
  };
});

vi.mock("~/server/board", () => ({
  boardForTag: (...args: unknown[]) => boardForTag(...args),
}));

// The home board's three loaders. `rankQuote` and `activity` are pinned to empty rather than
// mocked away because the all-time view asks for neither — a mock that threw would still pass,
// and the day this file is pointed at the today view that would be a silent skip.
const globalBoardAllTime = vi.fn<(market: string) => Promise<GlobalBoard>>();

vi.mock("~/server/boards", () => ({
  globalBoardAllTime: (market: string) => globalBoardAllTime(market),
  globalBoardToday: (market: string) => globalBoardAllTime(market),
  rankQuote: async () => ({ day: "2026-09-05" }),
}));

vi.mock("~/server/activity", () => ({ activity: async () => [] }));

// The claim door asks the API which checkout posture this deployment has. Its answer changes a
// link, never a sentence this file reads, so it is pinned rather than mocked away.
vi.mock("~/claim-door/target", async () => {
  const solid = await vi.importActual<typeof import("@solidjs/router")>("@solidjs/router");
  return { loadClaimTarget: solid.query(async () => "dashboard" as const, "claim-target") };
});

import GlobalBoardPage from "./routes/index";
import TagBoard from "./routes/tag/[slug]";
import { TagsIndex } from "./routes/tags";

/** A rendered page: the body markup, and the head the route asked the document to carry. */
type Rendered = { readonly html: string; readonly head: string };

/**
 * The page at `path`, as the server would send it.
 *
 * The head comes from `getAssets()` rather than out of the body string, because that is where
 * `@solidjs/meta` puts it: on the server it registers one `useAssets` callback and the document
 * shell renders it into `<head>` afterwards. Grepping the body for `<meta>` finds nothing and
 * would report every description on the site as absent — including the ones that are fine, which
 * is the shape of green-for-the-wrong-reason this suite exists to avoid.
 */
async function render(path: string, Page: Component, pattern = path): Promise<Rendered> {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        {/*
          The Suspense boundary is not decoration. `renderToStringAsync` resolves resources by
          waiting on boundaries, so a route rendered outside one comes back as its shell with
          every `Show` empty — and every assertion about the markup would then be green about
          markup that was never produced. The real shell (`app.tsx`) puts the router inside one
          for exactly this reason.
        */}
        <Suspense>
          <Router url={path}>
            <Route path={pattern} component={Page} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  // Read AFTER the render and only once: `getAssets` drains the collected callbacks, so a second
  // call in the same test would come back empty and read as a missing description.
  return { html, head: getAssets() };
}

/** The visible text: markup, streaming markers and repeated whitespace removed. */
function textOf(html: string): string {
  return (
    html
      // Script BODIES first: Solid appends its hydration payload as a `<script>`, and stripping
      // tags without stripping their contents leaves a page of serialized fixture data in the
      // "visible text" — which is how a `not.toContain` assertion passes for the wrong reason.
      .replace(/<script[\s\S]*?<\/script>/g, " ")
      // Comments become NOTHING, not a space. Solid's SSR markers sit BETWEEN the halves of one
      // sentence — `<!--$-->2,032 tags<!--/-->, in name order` — so replacing them with a space
      // manufactures "2,032 tags , in name order", which is not what a reader sees and would
      // make every assertion about a sentence with an interpolation in it fail on punctuation.
      // Element tags still become spaces below, so nothing that was separate is joined.
      .replace(/<!--[\s\S]*?-->/g, "")
      .replace(/<[^>]+>/g, " ")
      .replace(/&lt;/g, "<")
      .replace(/&gt;/g, ">")
      .replace(/&quot;/g, '"')
      .replace(/&#39;/g, "'")
      .replace(/&amp;/g, "&")
      .replace(/\s+/g, " ")
      .trim()
  );
}

/** The page's description, which is what a search result and a share unfurl are made of. */
function descriptionOf(page: Rendered): string {
  return /<meta[^>]*name="description"[^>]*content="([^"]*)"/.exec(page.head)?.[1] ?? "";
}

function tagRow(tag: string, claims: number): TagRow {
  return { tag, claims_today: claims, paid_today_minor: 500, top_today_minor: 500 };
}

describe("the tag index with one tag on it", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  /** One tag, one claim — the market as it actually is. */
  function one() {
    tagIndex.mockResolvedValue({ tags: [tagRow("rust", 1)], total: 1 });
    tagPage.mockResolvedValue({ rows: [tagRow("rust", 1)], total: 1, next: null });
  }

  /** The control: a market big enough that every plural on the page is correct. */
  function many() {
    const rows = Array.from({ length: 4 }, (_, i) => tagRow(`tag-${i}`, 3));
    tagIndex.mockResolvedValue({ tags: rows, total: 2_032 });
    tagPage.mockResolvedValue({ rows, total: 2_032, next: "tag-4" });
  }

  it("agrees its nouns with its numbers, in both directions", async () => {
    one();
    const singular = textOf((await render("/tags", () => <TagsIndex />)).html);
    expect(singular).toContain("1 tag with Humans ranks claimed today");
    expect(singular).not.toContain("1 tags");
    // The row's own count, which was already right, and stays right: ranks claimed, never a bare
    // "claims" (a reader takes a claim for a refund).
    expect(singular).toContain("1 rank claimed");
    expect(singular).not.toContain("1 ranks");

    many();
    const plural = textOf((await render("/tags", () => <TagsIndex />)).html);
    expect(plural).toContain("2,032 tags with Humans ranks claimed today");
    expect(plural).toContain("3 ranks claimed");
  });

  /**
   * The eye reads four bare figures under named columns; a screen reader reads the same four with
   * their units, once each. Exactly one hidden element a row: each is a box the browser lays out,
   * and a hundred rows with five were what made this page the slowest one on a phone.
   */
  it("says a row's figures once, with their units, in one hidden phrase", async () => {
    many();
    const { html } = await render("/tags", () => <TagsIndex />);
    const row = (/<li[^>]*class="tag-row"[^>]*>.*?<\/li>/s.exec(html)?.[0] ?? "").replace(
      /<!--[^>]*?-->/g,
      "",
    );
    expect(row.match(/class="sr-only"/g)).toHaveLength(1);
    const figures = /<span[^>]*class="tag-(?:claims|paid|sold|earned)"[^>]*>[^<]*<\/span>/g;
    const shown = row.match(figures) ?? [];
    expect(shown).toHaveLength(4);
    for (const figure of shown) expect(figure).toContain('aria-hidden="true"');
    expect(shown.map((figure) => figure.replace(/<[^>]+>/g, ""))).toEqual(["3", "$5", "—", "—"]);
    const spoken = row.replace(figures, "").replace(/<[^>]+>/g, "");
    expect(spoken).toBe(
      "tag-0, today's board, 3 ranks claimed, $5 paid for rank, — time sold, — earned",
    );

    // The seller's page says the same, and wraps the figures so a phone can drop them with their
    // columns (`sell/tags.css`).
    const seller = (await render("/sell/tags", () => <TagsIndex seller />)).html.replace(
      /<!--[^>]*?-->| data-hk="[^"]*"/g,
      "",
    );
    expect(seller).toContain(
      ', today\'s board<span class="tag-said">, 3 ranks claimed, $5 paid for rank, — time sold, — earned</span>',
    );
  });

  /**
   * "The first 1 of 1 tags, in name order" — a caption announcing a slice of something that has
   * no rest. The page says how much of the index it is showing only when it is showing part of
   * it.
   */
  it("does not offer a slice of an index it is showing whole", async () => {
    one();
    const singular = textOf((await render("/tags", () => <TagsIndex />)).html);
    expect(singular).toContain("Every tag, in name order: 1 tag so far.");
    expect(singular).not.toContain("The first");

    many();
    const plural = textOf((await render("/tags", () => <TagsIndex />)).html);
    expect(plural).toContain("The first 4 of 2,032 tags, in name order.");
  });

  /**
   * An empty index is not a cursor that ran off the end of one.
   *
   * Read on now.ever.co, on a market with no tags in it at all: the A-Z block
   * said *"Nothing here — this cursor is past the end of the index. Start from the top."* to a
   * visitor who had paged nowhere, and offered them a link back to the page they were on. The
   * caption one line above it was already saying "0 tags so far", so the two sentences were
   * describing different pages.
   *
   * Both directions, because either alone passes on the wrong build: an assertion that the
   * empty page never says "cursor" is satisfied by deleting the cursor message outright, and an
   * assertion that the paged-past-the-end page still says it is satisfied by the code as it was.
   */
  it("tells an empty index apart from a cursor past the end of a full one", async () => {
    tagIndex.mockResolvedValue({ tags: [], total: 0 });
    tagPage.mockResolvedValue({ rows: [], total: 0, next: null });
    const empty = textOf((await render("/tags", () => <TagsIndex />)).html);
    expect(empty).toContain("Every tag, in name order: 0 tags so far.");
    expect(empty).toContain("No tag has been started yet.");
    expect(empty).not.toContain("cursor");
    expect(empty).not.toContain("Start from the top");

    // THE CONTROL: the same empty grid, reached BY a cursor, over an index that does have tags.
    // This is the state the sentence was written for, and it has to keep it.
    tagIndex.mockResolvedValue({ tags: [tagRow("rust", 1)], total: 1 });
    tagPage.mockResolvedValue({ rows: [], total: 2_032, next: null });
    const pastEnd = textOf((await render("/tags?from=zzzz", () => <TagsIndex />, "/tags")).html);
    expect(pastEnd).toContain("this cursor is past the end of the index");
    expect(pastEnd).toContain("Start from the top");
    expect(pastEnd).not.toContain("No tag has been started yet.");
  });
});

describe("a tag board with one seller on it", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  function entry(rank: number, handle: string) {
    return {
      rank,
      handle,
      kind: "human",
      displayName: "Maria",
      bio: null,
      links: [],
      amountMinor: 500,
      slotPreset: "hour",
      secondsSold: 0,
      earnedMinor: 0,
      concurrency: 1,
      rankedSince: null,
      lastClaimedAt: "2026-09-05T14:02:00Z",
    };
  }

  const board = (entries: ReturnType<typeof entry>[], totalClaims: number) => ({
    tag: "rust",
    market: "human" as const,
    entries,
    totalClaims,
  });

  /**
   * The page reads both markets (D54, stacked), so the fake answers per market: this board for
   * Humans, and `null` — nobody holds rank today — for Agents. Answering both with one board
   * would put the same claims on the page twice and count them twice.
   */
  function humansOnly(humans: ReturnType<typeof board>) {
    boardForTag.mockImplementation(async (...args: unknown[]) =>
      args[2] === "human" ? humans : null,
    );
  }

  it("counts one claim as one, and claims nothing is hidden", async () => {
    humansOnly(board([entry(1, "maria")], 1));
    const page = await render(
      "/tag/rust",
      () => <TagBoard params={{ slug: "rust" }} />,
      "/tag/:slug",
    );
    const text = textOf(page.html);
    expect(text).toContain("1 rank claimed");
    expect(text).not.toContain("1 ranks");
    expect(text).not.toContain("1 claims");
    // The cap is a disclosure that rows are being withheld. On a board of one, none are.
    expect(text).not.toContain("showing the top 25");
    // And the sentence a stranger reads in a search result carries the same number.
    expect(descriptionOf(page)).toContain("1 rank claimed so far");
  });

  /**
   * The control, and the case the cap disclosure exists for: a full board, where "showing the
   * top 25" is true and must still be said.
   */
  /**
   * A big board is paged, ten rows a page like the front page's, and says where the pager stops:
   * the API reads at most the top 100, so a board of 812 claims ends on page 10 — and says so
   * there, rather than letting "812 claims today" over ten pages read as a pager that lost rows.
   */
  it("pages a big board and says where the pager stops", async () => {
    const entries = Array.from({ length: 100 }, (_, i) => entry(i + 1, `seller-${i}`));
    humansOnly(board(entries, 812));
    const first = textOf(
      (await render("/tag/rust", () => <TagBoard params={{ slug: "rust" }} />, "/tag/:slug")).html,
    );
    expect(first).toContain("812 ranks claimed");
    expect(first).toContain("Page 1 of 10");
    expect(first).not.toContain("showing the top");
    const last = textOf(
      (await render("/tag/rust?hp=10", () => <TagBoard params={{ slug: "rust" }} />, "/tag/:slug"))
        .html,
    );
    expect(last).toContain("Page 10 of 10 (top 100 listed)");
  });

  /**
   * An unclaimed board is a sales surface, not a dead end — without a description a shared link
   * unfurls as a bare title.
   */
  it("gives an unclaimed board something to unfurl", async () => {
    boardForTag.mockResolvedValue(null);
    const page = await render(
      "/tag/rust",
      () => <TagBoard params={{ slug: "rust" }} />,
      "/tag/:slug",
    );
    expect(descriptionOf(page)).toContain("Nobody has claimed the rust board");
    expect(descriptionOf(page)).toContain("$5");
  });
});

/**
 * The home board's all-time view, which had the last unconditional cap disclosure on the site.
 *
 * The today view was fixed by moving "top 25 shown" next to the board and rendering it only when
 * the board is actually capped. The all-time view kept its cap in the masthead standfirst — "The
 * all-time boards — top 25 sellers on each" — with no condition on it at all, so the market a
 * stranger visits announced twenty-five sellers on a board holding one.
 *
 * `/` is the most-requested URL in the product, so this is the sentence most likely to be the
 * first thing anybody reads about Ever Now.
 *
 * The URL names a market (`?market=human`) so exactly one board renders. That is a real URL — the
 * page has no market control, but shared links carry it and it narrows the page — and it keeps
 * the assertion about ONE board's rows rather than about whichever of the two settled first. The
 * sentence under test is the page's, not a board's, so it is on this page either way.
 */
describe("the all-time home board with one seller on it", () => {
  beforeEach(() => {
    vi.clearAllMocks();
  });

  function boardOf(count: number): GlobalBoard {
    return {
      scope: "all",
      market: "human",
      locale: "",
      entries: Array.from({ length: count }, (_, i) => ({
        rank: i + 1,
        seller: `seller-${i + 1}`,
        paid_minor: 500,
        currency: "USD",
        seconds_sold: 3600,
        earned_minor: 6000,
        block_nanos: null,
        card: null,
      })) as unknown as GlobalBoard["entries"],
    } as GlobalBoard;
  }

  it("does not offer twenty-five sellers on a board of one", async () => {
    globalBoardAllTime.mockResolvedValue(boardOf(1));
    const text = textOf((await render("/?scope=all&market=human", GlobalBoardPage, "/")).html);

    // The control that the page really rendered its board, so the absence below is about the
    // copy and not about an empty shell.
    expect(text).toContain("Every day combined");
    expect(text).toContain("seller-1");

    expect(text).not.toContain("top 25 sellers on each");
    expect(text).not.toContain("top 25");
  });

  /**
   * The other direction, under D114: the cap disclosure is gone with the cap, and a board longer
   * than a page says WHICH page it is on instead. Without this, a pager that never rendered would
   * pass the absence above just as well.
   */
  it("says which page it is on when the board is longer than a page", async () => {
    globalBoardAllTime.mockResolvedValue({
      ...boardOf(10),
      page: 1,
      per_page: 10,
      total_rows: 25,
    } as GlobalBoard);
    const text = textOf((await render("/?scope=all&market=human", GlobalBoardPage, "/")).html);
    expect(text).toContain("Page 1 of 3");
    expect(text).toContain("Next");
    expect(text).not.toContain("top 25");
  });
});
