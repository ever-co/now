// SPDX-License-Identifier: Apache-2.0
/**
 * The home board and the /daily archive (ruling D48: the front page IS the global daily board).
 *
 * The suite's database starts empty of REAL claims (the seeded corpus feeds the tag boards, not
 * `p_ranks.claim`), so each test buys its own way onto today's board through the same API the
 * product uses — a board asserted against data the test placed is a board assertion, not an
 * empty-state assertion that happens to pass (the global-setup comment tells that war story).
 *
 * Server-rendered claims are checked against RAW fetched HTML, not a hydrated page: "the row is
 * in the initial response" is the property the crawler budget is written about, and a browser
 * assertion cannot distinguish server markup from something JavaScript filled in later.
 *
 * Every outcome of the daily pages is covered here (one calendar on top of
 * `/daily` and of every `/daily/{date}`): `/daily` as today's board under the calendar, and
 * `/daily/{date}` as invalid, empty, today's redirect and frozen. Every one of them shows ONE
 * market — Humans unless the URL names agents — so an agent board is read from
 * its own `?market=agents` URL, never off a page that happens to carry both. The frozen one needs a day that
 * has already closed, which no sequence of product calls can produce (see `reclassifyOnto`), so it
 * is the one place this file reaches for SQL.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN, postClaim, sql, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

/** Buys `seller` a place on today's global board via the product's own claim endpoint. */
async function placeClaim(
  tag: string,
  seller: string,
  amountMinor: number,
  market: "human" | "agent" = "human",
): Promise<void> {
  // Delegates to the shared helper so the CREDENTIAL lives in one place. This was a copy of that
  // helper’s fetch, in two spec files, which is why one missing session showed up as eight
  // failures under the launch posture rather than as one.
  await postClaim({ seller, tag, amountMinor, market });
}

/**
 * A claim amount that strictly grows between runs. The board shows 50 rows and the e2e database
 * is deliberately never reset, so a fixed amount would eventually leave this run's seller tied
 * with dozens of leftovers from earlier runs — and ties break alphabetically, not in our favour.
 * Seconds-since-epoch outbids every previous run by construction (and dwarfs the $5 entry price).
 */
const amountAboveAllPreviousRuns = () => Math.floor(Date.now() / 1000);

/**
 * A UTC day that is CLOSED, whichever side of midnight the run lands on.
 *
 * Computed once and reused for both the rewind and the assertions: a day named here can only get
 * older while the test runs, never younger, so the page can never decide it is today and answer
 * with the open-day branch instead.
 */
const closedDay = () => new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);

/**
 * Reclassifies one seller's claim onto a past UTC day, so the archive has a closed day to render.
 *
 * There is no product path to yesterday, and there should not be: a claim is stamped with the day
 * it LANDS on (D74 2.16 — classification at landing, never a sweep), which is also why freezing
 * needs no job. So the day key is rewound directly, the same escape hatch and the same shape as
 * `worker-close.spec.ts` rewinding the auction clock — and everything downstream of the rewind is
 * the real machinery: the day-scoped board query, the API's three-owner composition, the SSR page.
 *
 * Scoped to one seller, unique per run, so no other test's board moves underneath it.
 */
async function reclassifyOnto(day: string, seller: string): Promise<void> {
  const moved = await sql<{ seller: string }>(
    "UPDATE p_ranks.claim SET day = $1 WHERE seller = $2 RETURNING seller",
    [day, seller],
  );
  // A rewind that matched nothing would leave every assertion below reading an empty board and
  // reporting "the archive is broken" — a confident lie about a fixture that simply missed.
  expect(moved).toHaveLength(1);
}

test("the home page is today's global board, rows server-rendered, markets segmented", async () => {
  const seller = uniqueHandle("e2e-home");
  const tag = uniqueHandle("home-tag");
  await placeClaim(tag, seller, amountAboveAllPreviousRuns());

  const response = await fetch(`${WEB}/`);
  expect(response.status).toBe(200);
  const html = await response.text();

  // The claim placed a moment ago is IN the HTML — no client fetch stands between a crawler
  // and the board.
  expect(html).toContain(`data-handle="${seller}"`);
  // The seller link points at the root profile, not the /t/ market page.
  expect(html).toContain(`href="/@${seller}"`);
  // D48's disclosure is on the board itself, not only in the Terms.
  expect(html).toContain("a paid rank lasts one day");

  // The agent board is a different market (D54): a human claim must not leak onto it. Asserted
  // to BE the agent board first — an error page carries no seller either, so without that the
  // absence below would pass on a page that rendered nothing.
  const agentResponse = await fetch(`${WEB}/?market=agents`);
  expect(agentResponse.status).toBe(200);
  const agentHtml = await agentResponse.text();
  expect(agentHtml).toContain('aria-labelledby="board-agent"');
  expect(agentHtml).not.toContain(`data-handle="${seller}"`);
});

/**
 * 🔴 The acceptance sentence for this page, as since re-ruled: `/` shows ONE
 * market — Humans, with no query string — and a switch beside the title names the other. Still a
 * board on the bare URL, server-side: a visitor who has to choose a market before seeing one has
 * been asked a question about a product they have not seen yet. What changed is that the second
 * board is a link away instead of stacked under the first, because one board loads faster than two.
 *
 * Both markets get a claim before either page is read, so each page's absence assertion has its
 * control on the other page: a board that rendered nothing would fail the presence half.
 */
test("/ shows only the human board, ?market=agents only the agent board, the switch linking them", async () => {
  const human = uniqueHandle("e2e-both-h");
  const agent = uniqueHandle("e2e-both-a");
  const amount = amountAboveAllPreviousRuns();
  await placeClaim(uniqueHandle("both-tag"), human, amount, "human");
  await placeClaim(uniqueHandle("both-tag"), agent, amount, "agent");

  // The switch as raw HTML reads it: each link's label, where it points, and whether it is the
  // board being shown. Sliced to the one `nav.market-pick` first, so neither the ordering links
  // nor the claim widget's Humans/Agents/Teams options can answer for it.
  const switchOf = (html: string) => {
    const nav = /(<nav[^>]*class="market-pick"[^>]*>)([\s\S]*?)<\/nav>/.exec(html);
    expect(nav, "the market switch did not render").not.toBeNull();
    expect(nav?.[1]).toContain('aria-label="Choose a market"');
    return [...(nav?.[2] ?? "").matchAll(/<a([^>]*)>([^<]*)<\/a>/g)].map((link) => ({
      label: link[2],
      href: /href="([^"]*)"/.exec(link[1] ?? "")?.[1],
      current: (link[1] ?? "").includes('aria-current="page"'),
    }));
  };

  // The bare URL is the human board, alone: its own seller is there and the agent is not, and it
  // is the only board section and the only live list on the page — never one merged list (D54).
  const home = await (await fetch(`${WEB}/`)).text();
  expect(home).toContain(`data-handle="${human}"`);
  expect(home).not.toContain(`data-handle="${agent}"`);
  expect(home).toContain('aria-labelledby="board-human"');
  expect(home).not.toContain('aria-labelledby="board-agent"');
  expect(home).toContain('data-live-market="human"');
  expect(home).not.toContain('data-live-market="agent"');
  // Humans is the board shown; Agents and Teams (spec 032) link the others, spelled the way every
  // generated URL names them: Humans is `/today`, whose canonical address is the bare `/`.
  expect(switchOf(home)).toEqual([
    { label: "Humans", href: "/today", current: true },
    { label: "Agents", href: "/?market=agents", current: false },
    { label: "Teams", href: "/?market=teams", current: false },
  ]);

  // The switch's Agents link is the mirror image: the agent board, alone, and a switch that marks
  // it current and links back home.
  const agents = await (await fetch(`${WEB}/?market=agents`)).text();
  expect(agents).toContain(`data-handle="${agent}"`);
  expect(agents).not.toContain(`data-handle="${human}"`);
  expect(agents).toContain('aria-labelledby="board-agent"');
  expect(agents).not.toContain('aria-labelledby="board-human"');
  expect(agents).toContain('data-live-market="agent"');
  expect(agents).not.toContain('data-live-market="human"');
  expect(switchOf(agents)).toEqual([
    { label: "Humans", href: "/today", current: false },
    { label: "Agents", href: "/?market=agents", current: true },
    { label: "Teams", href: "/?market=teams", current: false },
  ]);

  // Every spelling a reader might type or an older link carries lands on the board it names, and
  // anything unrecognised falls open to humans rather than to an empty page (`marketFrom`).
  const spellings = [
    ["agent", agent, human],
    ["humans", human, agent],
    ["human", human, agent],
    ["nonsense", human, agent],
  ] as const;
  for (const [spelling, shown, hidden] of spellings) {
    const html = await (await fetch(`${WEB}/?market=${spelling}`)).text();
    expect(html, `?market=${spelling}`).toContain(`data-handle="${shown}"`);
    expect(html, `?market=${spelling}`).not.toContain(`data-handle="${hidden}"`);
  }
});

/**
 * The claim widget, quoted by the server before any script runs.
 *
 * Checked against RAW HTML for the same reason the rows are: a quote that needs JavaScript is a
 * quote the crawlers and agents this page courts will never read.
 */
test("the claim widget is server-quoted against the real board", async () => {
  // A claim far above every previous run's, so the entry-price quote CANNOT be #1 — a widget
  // that hard-coded "#1" or fell back to an empty board would pass without this.
  const leader = uniqueHandle("e2e-quote");
  await placeClaim(uniqueHandle("quote-tag"), leader, amountAboveAllPreviousRuns());

  const html = await (await fetch(`${WEB}/`)).text();
  expect(html).toContain("data-claim-widget");
  // The entry price is the API's, not the page's: $5 is a ruling (D55) and travels with the quote.
  expect(html).toContain('data-entry-minor="500"');
  // A real rank, and not the top one — somebody has paid more than the entry price today. Read
  // from the attribute, not the sentence: SSR wraps a dynamic text node in markers, so parsing
  // the number out of the text is parsing framework punctuation (the same reason `/stats`
  // duplicates its tile figures into `data-value`).
  const rank = /data-rank-value="(\d+)"/.exec(html);
  expect(rank, "the quote line must carry a rank in the server-rendered HTML").not.toBeNull();
  expect(Number(rank?.[1])).toBeGreaterThan(1);
  // And the form works without a script at all: a plain GET carrying the values onward.
  expect(html).toContain('action="/dashboard"');
});

/**
 * 🔴 The home page now owns a CONTROL, and it must still ship no framework runtime.
 *
 * `routes-runtime.ts` classifies `/` as runtime-free and a unit test proves the predicate — but a
 * correct predicate nobody consults passes every unit test while the page ships 30 KB anyway, and
 * adding a form is exactly the change that would flip it. The widget qualifies the same way the
 * seller market's bid form does: a plain GET form, driven by a plain script with its own budget.
 *
 * The known-dirty CONTROL is the point. An absence assertion with no control passes identically
 * on a typo'd URL, a 500 and an empty body — so a page that MUST carry the runtime is fetched in
 * the same run, and if the pattern ever stops finding it there, this test says so instead of
 * reporting a pass it did not earn.
 */
test("/ still ships no framework runtime, and the control proves the check can see one", async () => {
  // The same spelling `tools/check-runtime-free.mjs` and the docs spec match on — a third
  // spelling would be a third thing to keep in sync with the build output.
  const RUNTIME = /<script[^>]+src="([^"]*(?:entry-client|_build\/assets\/(?:client|web))[^"]*)"/gi;
  const scripts = (html: string) => [...html.matchAll(RUNTIME)].map((match) => match[1]);

  // Control first: if the runtime cannot be found where it must be, nothing below means anything.
  // `/dashboard` is unlisted in `routes-runtime.ts`, so it hydrates by default.
  const dashboard = await (await fetch(`${WEB}/dashboard`)).text();
  expect(
    scripts(dashboard).length,
    "CONTROL FAILED: /dashboard ships no runtime either, so this check is measuring nothing",
  ).toBeGreaterThan(0);

  const home = await (await fetch(`${WEB}/`)).text();
  expect(scripts(home)).toEqual([]);
  // Live, but not hydrated — removing the runtime must not remove the liveness with it (D64),
  // and the widget's own script has to be there or the rank preview is a static sentence.
  expect(home).toContain("/live.js");
  expect(home).toContain("/claim-quote.js");
});

/**
 * The activity feed and the counters, both server-rendered.
 *
 * The feed carries the seller and links their profile; the counters count the whole board rather
 * than the 25 rows the page renders.
 */
test("the activity feed and the board counters are in the server-rendered HTML", async () => {
  const seller = uniqueHandle("e2e-feed");
  const tag = uniqueHandle("feed-tag");
  await placeClaim(tag, seller, amountAboveAllPreviousRuns());

  const html = await (await fetch(`${WEB}/`)).text();
  // The claim just placed is the newest thing that happened, so it is on the feed.
  expect(html).toContain("data-live-feed");
  expect(html).toContain(`data-feed-kind="rank.claimed"`);
  expect(html).toMatch(new RegExp(`data-live-feed[\\s\\S]{0,4000}${seller}`));

  // The counters are seeded with integers the patcher can add to, not formatted strings it would
  // have to re-parse — and they count a board that now has at least one claim.
  const claims = /data-counter="claims" data-count="(\d+)"/.exec(html);
  expect(claims, "the human board's claim counter must be server-seeded").not.toBeNull();
  expect(Number(claims?.[1])).toBeGreaterThan(0);
  expect(html).toContain('data-counter="paid"');
  // The four tiles in their fixed order: Earned, Time sold, Ranks claimed, Paid for
  // rank. Time sold is the API's `totals.seconds_sold`, live like earned.
  expect(html).toMatch(
    /counter counter-earned[\s\S]*counter counter-sold[\s\S]*counter counter-claims[\s\S]*counter counter-paid/,
  );
  expect(html).toContain('data-counter="sold"');
  expect(html).toContain(">ranks claimed<");
});

test("/today serves the same board under a canonical that points home", async () => {
  const seller = uniqueHandle("e2e-today");
  await placeClaim(uniqueHandle("today-tag"), seller, amountAboveAllPreviousRuns());

  const html = await (await fetch(`${WEB}/today`)).text();
  expect(html).toContain(`data-handle="${seller}"`);
  // One indexed URL for the open board: /today must defer to /.
  expect(html).toContain(`rel="canonical" href="${ORIGIN}/"`);
});

/**
 * `/daily` is TODAY: the calendar on top, today's board under it — Humans, like every board page
 * with no `?market=`.
 *
 * A snapshot of the open day, not a second live board — the live one is a link away — and today's
 * calendar day is the selected one, linking `/daily` itself.
 */
test("/daily shows today's boards under the calendar, today selected", async ({ page }) => {
  // Outbids every earlier run, so the row is on page one of today's ten-row human board.
  const seller = uniqueHandle("e2e-daily");
  await placeClaim(uniqueHandle("daily-tag"), seller, amountAboveAllPreviousRuns());

  // Server-rendered, like every board surface: today's row and the open-day label are in the
  // raw HTML.
  const response = await fetch(`${WEB}/daily`);
  expect(response.status).toBe(200);
  const html = await response.text();
  expect(html).toContain(`data-handle="${seller}"`);
  expect(html).toContain("today, still open");
  expect(html).toContain("is open until 00:00 UTC");
  expect(html).not.toContain("This board closed at 00:00 UTC.");
  // No live wiring on the snapshot. The control is the front page, which carries the hooks.
  expect(await (await fetch(`${WEB}/`)).text()).toContain("data-live-list");
  expect(html).not.toContain("data-live-list");
  expect(html).not.toContain("/live.js");

  await page.goto("/daily");
  const calendar = page.locator("nav.cal");
  await expect(calendar).toBeVisible();
  // Today is the day shown below, and its link is this page — the live board is linked in prose.
  const openLink = calendar.locator("a.day-open");
  await expect(openLink).toHaveCount(1);
  await expect(openLink).toHaveAttribute("href", "/daily");
  await expect(openLink).toHaveAttribute("aria-current", "date");
  await expect(openLink).toHaveAttribute("aria-label", /today, still open/);
  await expect(page.getByRole("link", { name: "watch it live" })).toHaveAttribute("href", "/today");
  // The calendar sits above the boards, not after them.
  const calendarTop = (await calendar.boundingBox())?.y ?? Number.POSITIVE_INFINITY;
  const boardTop = (await page.locator("#board-human").boundingBox())?.y ?? -1;
  expect(calendarTop).toBeLessThan(boardTop);
});

/**
 * The calendar's caption describes the days it links.
 *
 * Read on now.ever.co: *"One board per UTC day"* over a list of two days, with
 * eight missing in the middle and nothing said about why. `/v1/days` returns the days that have a
 * CLAIM and the calendar draws today regardless, so the population is "claimed days, plus today"
 * — which is a different and much better sentence than the one a reader was getting, because on
 * this page a gap reads as lost history rather than as a quiet week.
 *
 * Asserted as a POPULATION rather than as prose: the linked days are counted against the days that
 * actually have claims, so the caption is a statement the suite can check. The sentence itself is
 * pinned too, in both directions — no over-promise, and the rule must be said —
 * because a correct count under a wrong caption is exactly the state this test was written for.
 *
 * The calendar draws one month at a time, so every month holding a claimed
 * day is read the way a reader browses it: `?month=` on the same `/daily` URL.
 */
test("the archive says what the calendar is: claimed days, plus today", async () => {
  const tag = uniqueHandle("daily-pop");
  await placeClaim(tag, uniqueHandle("e2e-pop"), 500);

  // The population: one row per day that has a claim, plus today, and nothing else. `day` on the
  // claim table is the archive's own key, so this counts the same thing /v1/days does without
  // asking the API to confirm its own answer.
  //
  // Read BEFORE and AFTER the fetch, and asserted as a sandwich rather than as an equality: this
  // suite runs its files in parallel against one database and several of them place claims, so a
  // day can legitimately appear between the two reads. Every day that existed before the fetch
  // must be listed, and nothing may be listed that did not exist by the end of it — which is the
  // property the caption claims, without a race that would make it flake.
  const daysOf = async () =>
    (
      await sql<{ day: string }>(
        "SELECT DISTINCT to_char(day, 'YYYY-MM-DD') AS day FROM p_ranks.claim",
      )
    ).map((d) => d.day);

  const before = await daysOf();
  const today = new Date().toISOString().slice(0, 10);
  const months = [...new Set([...before, today].map((day) => day.slice(0, 7)))].sort();
  const pages = await Promise.all(
    months.map(async (month) => ({
      month,
      html: await (await fetch(`${WEB}/daily?month=${month}`)).text(),
    })),
  );
  const after = await daysOf();

  // The rule is stated, and the promise that a quiet day still gets a board is not — read off
  // the SAME documents the population below is counted from, so the sentence and the calendar
  // cannot be judged against two different renders.
  for (const { month, html } of pages) {
    expect(html, month).toContain("A day gets a board the moment someone claims rank on it");
    expect(html, month).not.toContain("One board per UTC day");
  }

  // The dates live inside `<nav class="cal">`: a board day in its link (`href="/daily/{day}"`),
  // today in its `<time datetime>` (its link is `/daily` itself) — and a day with no board is a
  // bare number. So each calendar is sliced first and every date in it collected, instead of a
  // pattern that has to know the shape of two different cells. The board under the calendar is
  // outside the slice, so its rows cannot leak a date into the count.
  const listed = new Set<string>();
  for (const { month, html } of pages) {
    const start = html.search(/<nav[^>]*class="cal"/);
    expect(start, `${month}: the calendar did not render`).toBeGreaterThan(-1);
    const calendar = html.slice(start, html.indexOf("</nav>", start));
    for (const match of calendar.matchAll(/\d{4}-\d{2}-\d{2}/g)) listed.add(match[0]);
  }

  // The control: the claim above guarantees at least today, so an empty set would mean the slice
  // stopped finding the calendar rather than that the calendar is correct.
  expect(listed.size, "the calendar rendered no linked days at all").toBeGreaterThan(0);
  expect(listed).toContain(today);
  for (const day of before) {
    expect([...listed], `a claimed day is missing from the calendar: ${day}`).toContain(day);
  }
  const allowed = new Set([...after, today]);
  for (const day of listed) {
    expect([...allowed], `the calendar links a day nothing was claimed on: ${day}`).toContain(day);
  }
});

test("a day with no board is a real 404, and garbage dates never 500", async () => {
  // Shape-valid, calendar-real, but nothing was ever claimed on it: a 404, not an empty table.
  const empty = await fetch(`${WEB}/daily/1999-01-01`);
  expect(empty.status).toBe(404);
  const emptyHtml = await empty.text();
  expect(emptyHtml).toContain("No board for this day");
  // The dead end still carries the calendar, so the reader can pick a day that has a board.
  expect(emptyHtml).toMatch(/<nav[^>]*class="cal"/);

  // Not a date at all: refused by the validator before any fetch — 404, never a 500.
  const garbage = await fetch(`${WEB}/daily/not-a-date`);
  expect(garbage.status).toBe(404);

  // Shape-valid but calendar-false — the probe a regex-only validator lets through to become
  // the API's 422. It must land on the same 404 as every other nonexistent day.
  const impossible = await fetch(`${WEB}/daily/2026-02-31`);
  expect(impossible.status).toBe(404);
});

/**
 * The archive's whole point: a day that has closed
 * serving the board it closed with.
 *
 * The suite could only ever reach the open-day and 404 arms, because the product cannot place a
 * claim on yesterday — so "a closed day renders frozen rows" was asserted by a code comment and by
 * nothing else. It is also the branch with the most to get wrong: it is the only one that renders
 * money, the only one that shares markup with the front page, and the only one whose correctness
 * depends on the day key being a real filter rather than a decoration.
 */
test("a closed day serves its frozen board, and the spine links it", async () => {
  const seller = uniqueHandle("e2e-frozen");
  const paidMinor = amountAboveAllPreviousRuns();
  await placeClaim(uniqueHandle("frozen-tag"), seller, paidMinor);
  const day = closedDay();
  await reclassifyOnto(day, seller);

  const response = await fetch(`${WEB}/daily/${day}`);
  expect(response.status).toBe(200);
  const frozen = await response.text();

  // The row is in the initial HTML with the exact money the claim booked. Asserted on the minor
  // units rather than on "$17,935,022": the wire figure is the thing the archive promises to keep,
  // and the rendered string is a formatter's opinion about it.
  expect(frozen).toContain(`data-handle="${seller}"`);
  expect(frozen).toContain(`data-amount="${paidMinor}"`);

  // D74 2.16: the boundary that ended this board is DISPLAYED. A reader must not have to work out
  // whose midnight closed it — verbatim, because the wording is the disclosure.
  expect(frozen).toContain("This board closed at 00:00 UTC.");

  // A closed day is its own indexable URL — the contrast with the open day, which redirects to
  // `/daily`, the one URL for today.
  // Counted, not merely found: `@solidjs/meta` accumulates tags, so two arms that both render
  // emit two canonicals. `<Switch>` should make that
  // impossible here, and "should" is exactly what a count is for.
  expect(frozen.match(/rel="canonical"/g) ?? []).toHaveLength(1);
  expect(frozen).toContain(`rel="canonical" href="${ORIGIN}/daily/${day}"`);

  // Frozen means frozen: no live list, no topic, no patcher on a day that cannot change.
  //
  // Three absence assertions, so each gets its known-good control on the SAME response shape —
  // the front page carries all three markers. Without the controls a rename of any marker would
  // turn all three checks into tautologies that pass forever on a page that quietly went live.
  const openBoard = await (await fetch(`${WEB}/`)).text();
  expect(openBoard).toContain("data-live-list");
  expect(openBoard).toContain("data-live-topics");
  expect(openBoard).toContain("/live.js");
  expect(frozen).not.toContain("data-live-list");
  expect(frozen).not.toContain("data-live-topics");
  expect(frozen).not.toContain("/live.js");

  // D54 survives the freeze: a human claim is not on that day's agent board either. The day is
  // a 200 for agents even when only humans ranked on it — the shown market's empty board, not a
  // 404 — so the page is asserted to BE the agent board before its absence means anything.
  const agentResponse = await fetch(`${WEB}/daily/${day}?market=agents`);
  expect(agentResponse.status).toBe(200);
  const agentBoard = await agentResponse.text();
  expect(agentBoard).toContain('aria-labelledby="board-agent"');
  expect(agentBoard).not.toContain('aria-labelledby="board-human"');
  expect(agentBoard).not.toContain(`data-handle="${seller}"`);

  // The day's page draws the calendar with this day as the one shown below.
  expect(frozen).toMatch(new RegExp(`<a[^>]*href="/daily/${day}"[^>]*aria-current="date"`));

  // And `/daily`'s calendar offers the day as a frozen link, not as the open one (which links
  // `/daily`). Its month asked for by name: on the 1st of a month, yesterday is last month's.
  const spine = await (await fetch(`${WEB}/daily?month=${day.slice(0, 7)}`)).text();
  expect(spine).toContain(`href="/daily/${day}"`);
});

/**
 * Today's own archive URL redirects to `/daily`, keeping the view.
 *
 * `/daily` IS today's page — today's board under the calendar — so one
 * URL serves the open day and `/daily/{today}` hands over to it: a 302, not a 301, because the
 * same URL becomes a frozen board at 00:00 UTC. Still no archive URL that changes meaning at
 * midnight while being indexed.
 *
 * Pinned here rather than left to the comment, because an undocumented-in-tests contract is one
 * somebody "fixes" back without ever learning why it was chosen.
 */
test("today's archive URL redirects to /daily, keeping the view", async () => {
  // The same UTC day the server computes (`utcDayOf`), so the two agree on which day this is.
  // A run that straddled 00:00 UTC between this line and the response would see the frozen arm
  // instead — a one-request window once a day, named rather than engineered around.
  const today = new Date().toISOString().slice(0, 10);

  // `redirect: "manual"` or the fetch would follow the 302 and report the destination's 200,
  // which is precisely the difference under test. The view rides along: a shared
  // `/daily/{today}?market=agent&ap=2` linked the agent board's second page, not just the day.
  // It arrives in the spelling every generated URL uses for the agent board, `market=agents` —
  // the singular is read, never written — in `dailyHref`'s order: market, then the pages.
  const response = await fetch(`${WEB}/daily/${today}?market=agent&ap=2`, { redirect: "manual" });
  expect(response.status).toBe(302);
  // Tolerant of an absolutized Location — what matters is where it lands, not the URL form.
  expect(response.headers.get("location")).toMatch(/\/daily\?market=agents&ap=2$/);

  // Followed, it lands on today's page: the snapshot under the calendar, not the frozen furniture,
  // with `/daily` as its one canonical. The control for the closure note's absence is the frozen
  // test above, which asserts the identical string PRESENT.
  const followed = await fetch(`${WEB}/daily/${today}`);
  expect(followed.status).toBe(200);
  expect(new URL(followed.url).pathname).toBe("/daily");
  const html = await followed.text();
  expect(html).toContain("is open until 00:00 UTC");
  expect(html).not.toContain("This board closed at 00:00 UTC.");
  expect(html.match(/rel="canonical"/g) ?? []).toHaveLength(1);
  expect(html).toContain(`rel="canonical" href="${ORIGIN}/daily"`);
});
