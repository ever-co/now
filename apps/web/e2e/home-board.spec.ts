// SPDX-License-Identifier: Apache-2.0
/**
 * The home board's four named behaviours (spec 016 US1 + ab-006, rulings D48/D54).
 *
 * `home-and-daily.spec.ts` already holds the page's SHAPE — rows in the server HTML, both markets,
 * the runtime-free discipline, the server-side quote. What the row's acceptance names and nothing
 * covered is what the page DOES:
 *
 *  1. the claim widget's rank preview follows what you type, live, against the real board;
 *  2. a claim lands in the activity feed with no reload;
 *  3. the boards are three boards (D54: humans, agents and — since D118 — teams are never mixed)
 *     — one market per page, Humans by default, with a switch to the others
 *     (spec 032);
 *  4. All-time is a real, shareable, indexable URL — not a tab behind JavaScript (D48.1).
 *
 * Every absence assertion carries its control in the same test. The two that matter most: the feed
 * test pins the page's identity (a marker a navigation destroys, and the list NODE itself) so
 * "the row appeared" cannot be a reload; and the market test asserts a handle is absent from ONE
 * market's page by finding it on the other's, so "absent" cannot mean "the selector is wrong".
 */

import { expect, test } from "@playwright/test";
import { ORIGIN, postClaim, putProfile, sellerSession, uniqueHandle } from "./helpers";

test("the claim widget's rank preview follows the amount, live, against the real board", async ({
  page,
}) => {
  // Two claims of this test's own, so the board it quotes against is not empty.
  const tag = uniqueHandle("hb-quote");
  const leader = uniqueHandle("hb-lead");
  const second = uniqueHandle("hb-2nd");
  await sellerSession(leader);
  await sellerSession(second);
  await postClaim({ seller: leader, tag, amountMinor: 50_000, market: "human" });
  await postClaim({ seller: second, tag, amountMinor: 20_000, market: "human" });

  await page.goto("/");
  const widget = page.locator("[data-claim-widget]");
  await expect(widget).toBeVisible();

  // The server already rendered a quote — the widget says something true before any script runs,
  // which is what makes it work for crawlers and for a reader with JavaScript off.
  const serverRank = await page.locator("[data-quote-rank]").getAttribute("data-rank-value");
  expect(Number(serverRank), "the entry-price quote is server-rendered").toBeGreaterThan(0);

  /**
   * Types `amount`, waits for the widget's OWN request for exactly that amount, and asserts the
   * DOM ends up showing the rank that request was answered with. Returns that rank.
   *
   * 🛑 Two traps this shape exists to avoid, both of which produced a green-looking wrong test.
   *
   * Polling for "a rank > 0" is satisfied INSTANTLY by the rank already on screen from the previous
   * amount, so the second call returned the first call's answer and the comparison below read
   * `36 < 36`. Waiting on the response instead ties the assertion to the question actually asked.
   *
   * And asserting a fixed rank ("#1") is a claim about the whole global board at one instant, while
   * the rest of the suite is placing claims concurrently: it read #1 alone and #6 inside the full
   * run — a test reporting on the suite's scheduling rather than on the widget.
   */
  const rankFor = async (amount: string, minorInUrl: string): Promise<number> => {
    const answered = page.waitForResponse(
      (response) =>
        response.url().includes("/v1/boards/preview") &&
        response.url().includes(`amount_minor=${minorInUrl}`),
      { timeout: 10_000 },
    );
    await page.locator("[data-claim-amount]").fill(amount);
    const body = (await (await answered).json()) as { rank: number };
    // The page shows what the SERVER answered — not a number it derived, and not the last one.
    await expect(page.locator("[data-quote-rank]")).toHaveAttribute(
      "data-rank-value",
      String(body.rank),
      { timeout: 10_000 },
    );
    await expect(page.locator("[data-quote-rank]")).toHaveText(`#${body.rank}`);
    return body.rank;
  };

  // More money must rank better than less. It is the whole promise the control makes, it is true at
  // every instant regardless of who else is claiming, and it cannot be satisfied by a page that
  // echoes the number back instead of asking the server.
  const rich = await rankFor("999999999", "99999999900");
  const poor = await rankFor("1", "100");
  expect(rich).toBeLessThan(poor);
  // The echoed amount is the QUESTION and follows the box immediately, ahead of the answer.
  await expect(page.locator("[data-quote-amount]")).toHaveText("$1");

  // Nothing that is not an amount gets an answer: a stale rank beside a changed question is worse
  // than no rank. This is the absence; the two assertions above are its control.
  await page.locator("[data-claim-amount]").fill("not money");
  await expect(page.locator("[data-quote-rank]")).toHaveText("—");
  await expect(page.locator("[data-quote-amount]")).toHaveText("—");

  // Naming the board re-quotes against THAT board (D54) — the two markets are separate boards, so
  // the same money buys a different position on each.
  const agentQuote = page.waitForResponse(
    (response) =>
      response.url().includes("/v1/boards/preview") && response.url().includes("market=agent"),
    { timeout: 10_000 },
  );
  await page.locator("[data-claim-amount]").fill("500");
  await page.locator("[data-claim-market]").selectOption("agent");
  await expect(page.locator("[data-quote-market]")).toHaveText("Agents");
  // The request itself names the other board — the assertion is that the widget ASKED about the
  // agent board, not merely that it relabelled the sentence.
  const agentRank = ((await (await agentQuote).json()) as { rank: number }).rank;
  await expect(page.locator("[data-quote-rank]")).toHaveAttribute(
    "data-rank-value",
    String(agentRank),
    { timeout: 10_000 },
  );

  // The form still works with no script at all: a plain GET carrying what was typed.
  const form = page.locator(".claim-form");
  await expect(form).toHaveAttribute("method", "get");
  await expect(form).toHaveAttribute("action", "/dashboard");
});

test("a claim appears in the activity feed with no reload", async ({ page }) => {
  // The subscription must exist BEFORE the claim: there is no replay on this stream, so an event
  // published into the gap between paint and connect is one the page never hears — and the test
  // would be measuring a race instead of the feature.
  const streamOpen = page.waitForResponse((response) => response.url().includes("/rt/sse"));
  await page.goto("/");
  const feed = page.locator("[data-live-feed]");
  await expect(feed).toBeVisible();
  await streamOpen;

  // Pin the page's identity: a marker a navigation destroys, and the list NODE itself, which a
  // re-render would orphan. Without these, "the row is there" is also what a reload produces.
  await page.evaluate(() => {
    (window as unknown as { __e2eNoReload: number }).__e2eNoReload = 1;
  });
  const feedNode = await page.evaluateHandle(
    () => document.querySelector("[data-live-feed]") as Element,
  );

  const seller = uniqueHandle("hb-feed");
  const tag = uniqueHandle("hb-feed-tag");
  await sellerSession(seller);
  const before = await page.locator(`[data-live-feed] a[href="/@${seller}"]`).count();
  expect(before, "the seller must not already be in the feed").toBe(0);

  await postClaim({ seller, tag, amountMinor: 3_300, market: "human" });

  // The row arrives on the stream, carrying what the claim actually was.
  const row = page.locator(`[data-live-feed] li:has(a[href="/@${seller}"])`).first();
  await expect(row).toBeVisible({ timeout: 15_000 });
  await expect(row).toContainText("has paid for rank in");
  await expect(row.locator(`a[href="/tag/${tag}"]`)).toBeVisible();
  await expect(row.locator("[data-feed-minor]")).toHaveAttribute("data-feed-minor", "3300");

  // No navigation happened — the marker survived…
  expect(
    await page.evaluate(() => (window as unknown as { __e2eNoReload: number }).__e2eNoReload),
  ).toBe(1);
  // …and the list the page loaded with IS the list now holding the row.
  expect(
    await page.evaluate((el) => el === document.querySelector("[data-live-feed]"), feedNode),
  ).toBe(true);

  // The feed is capped at what the server declared, so an open tab cannot grow without bound.
  const cap = Number(await feed.getAttribute("data-live-cap"));
  expect(cap).toBeGreaterThan(0);
  expect(await page.locator("[data-live-feed] li").count()).toBeLessThanOrEqual(cap);
});

test("humans, agents and teams are three boards, never one list (D54, D118)", async ({ page }) => {
  const tag = uniqueHandle("hb-mkt");
  const human = uniqueHandle("hb-human");
  const agent = uniqueHandle("hb-agent");
  const team = uniqueHandle("hb-team");
  await sellerSession(human);
  await sellerSession(agent);
  // A team ranks on the Teams board only, and only once declared (spec 032 FR-004): the API refuses
  // a card-less seller's `team` claim, so the declaration comes first. Three at once, so its row
  // carries the ×N a team's concurrency earns (FR-010).
  await putProfile(team, { display_name: "Crew Team", kind: "team", concurrency: 3 });
  await postClaim({ seller: human, tag, amountMinor: 900_00, market: "human" });
  await postClaim({ seller: agent, tag, amountMinor: 900_00, market: "agent" });
  await postClaim({ seller: team, tag, amountMinor: 900_00, market: "team" });

  // Every board page shows ONE market — Humans unless the URL names another — with the Humans /
  // Agents / Teams switch beside the h1. "Never one list" is now a statement
  // about pages: each market's page carries its own board and nothing of the others'.
  const LABEL = { human: "Humans", agent: "Agents", team: "Teams" } as const;
  type Market = keyof typeof LABEL;
  const MARKETS = Object.keys(LABEL) as Market[];
  /**
   * One market's page, asserted whole: ONE board section, labelled for its market; ONE list, live
   * for its market; and the switch beside the h1 marking this market current and linking to each
   * of the others at `hrefs[other]`. Returns the switch for the caller's extra readings.
   *
   * 🛑 The absences here (the others' headings, their live lists) are not self-proving — a renamed
   * attribute would read as "correctly absent". Their control is this same function on the OTHER
   * markets' pages, which the test visits for every page it reads: there the same locators find
   * them.
   */
  const expectOneMarket = async (market: Market, hrefs: Record<string, string>) => {
    // The positive marker first: on a client-side navigation it is what waits for the new page,
    // so the absences below are read on it rather than on the page being left.
    await expect(
      page.locator(`section.board-section[aria-labelledby="board-${market}"]`),
    ).toHaveCount(1);
    await expect(page.locator(".board-section")).toHaveCount(1);
    await expect(page.getByRole("heading", { name: LABEL[market], exact: true })).toBeVisible();
    await expect(page.locator("ol.board-list")).toHaveCount(1);
    await expect(page.locator(`ol.board-list[data-live-market="${market}"]`)).toHaveCount(1);

    const pick = page
      .locator(".board-headline")
      .getByRole("navigation", { name: "Choose a market" });
    await expect(pick.getByRole("link")).toHaveCount(3);
    await expect(pick.getByRole("link", { name: LABEL[market], exact: true })).toHaveAttribute(
      "aria-current",
      "page",
    );
    for (const other of MARKETS.filter((each) => each !== market)) {
      await expect(page.getByRole("heading", { name: LABEL[other], exact: true })).toHaveCount(0);
      await expect(page.locator(`[data-live-market="${other}"]`)).toHaveCount(0);
      const toOther = pick.getByRole("link", { name: LABEL[other], exact: true });
      await expect(toOther).not.toHaveAttribute("aria-current", "page");
      await expect(toOther).toHaveAttribute("href", hrefs[other] ?? "");
    }
    return pick;
  };

  // ── The home board: Humans at the bare URL, Agents and Teams one plain link away ──
  await page.goto("/");
  const homeSwitch = await expectOneMarket("human", {
    agent: "/?market=agents",
    team: "/?market=teams",
  });

  // The switch is navigation, not state: following it lands on the agent board's own URL —
  // shareable and indexable with no interactivity at all — where the agent board is the one board.
  await homeSwitch.getByRole("link", { name: "Agents", exact: true }).click();
  await expect(page).toHaveURL(/\/\?market=agents$/);
  const agentSwitch = await expectOneMarket("agent", { human: "/today", team: "/?market=teams" });

  // …and Teams likewise, the third board, live on its own topic (spec 032 FR-011).
  await agentSwitch.getByRole("link", { name: "Teams", exact: true }).click();
  await expect(page).toHaveURL(/\/\?market=teams$/);
  await expectOneMarket("team", { human: "/today", agent: "/?market=agents" });
  await expect(page.locator('ol.board-list[data-live-topics="boards//team"]')).toHaveCount(1);

  // The singular spelling (`?market=agent`, the API's word, and what older links carry) still
  // names the agent board — but what the page GENERATES for it is the one plural spelling. The
  // same for `?market=team`.
  await page.goto("/?market=agent");
  const aliasSwitch = await expectOneMarket("agent", { human: "/today", team: "/?market=teams" });
  await expect(aliasSwitch.getByRole("link", { name: "Agents", exact: true })).toHaveAttribute(
    "href",
    "/?market=agents",
  );
  await page.goto("/?market=team");
  const teamAlias = await expectOneMarket("team", { human: "/today", agent: "/?market=agents" });
  await expect(teamAlias.getByRole("link", { name: "Teams", exact: true })).toHaveAttribute(
    "href",
    "/?market=teams",
  );

  // ── The segregation itself, where it is exact ──────────────────────────────
  //
  // 🛑 Deliberately asserted on THIS TEST'S OWN TAG rather than on the global home board. The home
  // board's first page is the top ten across every tag, so "our seller is on it" is a claim about
  // the whole corpus at one instant — it passed alone and failed inside the full suite, where
  // other specs were claiming concurrently. That is a test reporting on the suite's scheduling. On
  // a tag nobody else touches, each board has exactly one row and the answer is arithmetic.
  //
  // The tag page is one market per page like the front page, so each seller is read on its own
  // market's URL — the bare tag for Humans, `?market=agents` for Agents, `?market=teams` for Teams
  // — and each page is checked for the OTHER sellers anywhere on it, not only in its list: a
  // second, hidden list would be one.
  const onTag = {
    human: `/tag/${tag}`,
    agent: `/tag/${tag}?market=agents`,
    team: `/tag/${tag}?market=teams`,
  };
  await page.goto(onTag.human);
  await expectOneMarket("human", onTag);
  const people = page.locator('ol.board-list[data-live-market="human"]');
  // The human page holds its own seller, as the one row of its one board…
  await expect(people.locator(`[data-handle="${human}"]`)).toHaveCount(1);
  await expect(people.locator(".board-row")).toHaveCount(1);
  await expect(page.locator(`[data-handle="${human}"]`)).toHaveCount(1);
  // 🔴 …and not the agent or the team, anywhere on the page. The control is the agent and team
  // pages below: the same selectors, on the same tag, find them there.
  await expect(page.locator(`[data-handle="${agent}"]`)).toHaveCount(0);
  await expect(page.locator(`[data-handle="${team}"]`)).toHaveCount(0);
  // A person's row carries no ×N — the control for the team row's below (spec 032 A6).
  await expect(people.locator(".parallel")).toHaveCount(0);

  await page.goto(onTag.agent);
  await expectOneMarket("agent", onTag);
  const agents = page.locator('ol.board-list[data-live-market="agent"]');
  await expect(agents.locator(`[data-handle="${agent}"]`)).toHaveCount(1);
  await expect(agents.locator(".board-row")).toHaveCount(1);
  await expect(page.locator(`[data-handle="${agent}"]`)).toHaveCount(1);
  await expect(page.locator(`[data-handle="${team}"]`)).toHaveCount(0);
  // 🔴 The mirror absence, whose control is the human page above.
  await expect(page.locator(`[data-handle="${human}"]`)).toHaveCount(0);

  // The Teams board: the team, as the one row of its one board, live on the tag's Teams topic,
  // wearing the Team badge and its ×3 — and nobody else from this tag (spec 032 A6).
  await page.goto(onTag.team);
  await expectOneMarket("team", onTag);
  const teams = page.locator('ol.board-list[data-live-market="team"]');
  await expect(teams).toHaveAttribute("data-live-topics", `board/${tag}//team`);
  const teamRow = teams.locator(`[data-handle="${team}"]`);
  await expect(teamRow).toHaveCount(1);
  await expect(teams.locator(".board-row")).toHaveCount(1);
  await expect(teamRow.locator(".seller-line .badge")).toHaveText("team");
  await expect(teamRow.locator(".seller-line .parallel")).toHaveText("×3");
  await expect(page.locator(`[data-handle="${human}"]`)).toHaveCount(0);
  await expect(page.locator(`[data-handle="${agent}"]`)).toHaveCount(0);

  // A tag no team holds: the Teams board says so, offers the first rank, and names the board that
  // does hold rank here — never a blank (US2.3). Its control is the claimed Teams board above,
  // which carries a row and no such sentence.
  const quiet = uniqueHandle("hb-noteam");
  await postClaim({ seller: human, tag: quiet, amountMinor: 900_00, market: "human" });
  await page.goto(`/tag/${quiet}?market=teams`);
  const empty = page.locator('section[aria-labelledby="board-team"] .board-empty');
  await expect(empty).toContainText("No team has claimed rank here today.");
  await expect(empty.getByRole("link", { name: "Claim the first rank" })).toBeVisible();
  await expect(empty.getByRole("link", { name: "Humans", exact: true })).toHaveAttribute(
    "href",
    `/tag/${quiet}`,
  );
  await page.goto(onTag.team);
  await expect(page.locator(".board-empty")).toHaveCount(0);
});

test("a team's claim reads as a team's in the feed, and links the Teams board", async ({
  page,
}) => {
  // The Teams page, because one market per page means one board topic per page: the feed hears the
  // claims of the board it sits under. Subscribed before the claim, as in the feed test above.
  const streamOpen = page.waitForResponse((response) => response.url().includes("/rt/sse"));
  await page.goto("/?market=teams");
  await expect(page.locator("[data-live-feed]")).toBeVisible();
  await streamOpen;

  const team = uniqueHandle("hb-feedteam");
  const tag = uniqueHandle("hb-fteam-tag");
  await putProfile(team, { display_name: "Feed Crew", kind: "team" });
  await postClaim({ seller: team, tag, amountMinor: 2_500, market: "team" });

  // "Team hb-feedteam… has paid for rank in …" (US2.4), the tag linking the board it was paid onto.
  const row = page.locator(`[data-live-feed] li:has(a[href="/@${team}"])`).first();
  await expect(row).toBeVisible({ timeout: 15_000 });
  await expect(row).toContainText(`Team ${team} has paid for rank in ${tag}`);
  await expect(row.locator(`a[href="/tag/${tag}?market=teams"]`)).toBeVisible();
  // The server-written item is held by `team-board.ssr.test.tsx`, not by a reload here: the served
  // feed is the newest ten events across the whole suite, which concurrent specs can push ours off.
});

test("All-time is a real URL with its own canonical, not a tab behind a script (D48.1)", async ({
  page,
  request,
}) => {
  const tag = uniqueHandle("hb-all");
  const seller = uniqueHandle("hb-alltime");
  await sellerSession(seller);
  await postClaim({ seller, tag, amountMinor: 700_00, market: "human" });

  // Reached by a plain link from the default view — the span is navigation, not state. Its door is
  // the row of tabs over the board, one page each.
  await page.goto("/today");
  const span = page.getByRole("navigation", { name: "In this section" });
  const allTime = span.getByRole("link", { name: "All-time", exact: true });
  await expect(allTime).toBeVisible();
  await allTime.click();
  await expect(page).toHaveURL(/\?scope=all/);

  // Daily is still the DEFAULT (D48.1): `/today` is today's board, and so is the board under the home page's prompt, and All-time is the
  // alternative rather than the base. `aria-current` says which one you are on, on both.
  const spanAfter = page.getByRole("navigation", { name: "In this section" });
  await expect(spanAfter.getByRole("link", { name: "All-time", exact: true })).toHaveAttribute(
    "aria-current",
    "page",
  );
  await expect(spanAfter.getByRole("link", { name: "Today", exact: true })).not.toHaveAttribute(
    "aria-current",
    "page",
  );

  // Server-rendered, and it is a different aggregate. There is no paid column (D114): each rank
  // says whether it was paid or earned, and the amount rides on it — "all-time" here, never today's
  // sentence.
  const html = await (await request.get("/?scope=all")).text();
  expect(html).toContain("Earned by sales");
  expect(html).toMatch(/for rank (<!--\$-->)?all-time/);
  expect(html).not.toContain("Rank paid");
  expect(html).toContain("Every day combined");
  // Rows in the RAW response, so the page is complete without JavaScript. Deliberately not "this
  // test's seller is on it": the all-time board is the top 25 across every day the corpus holds,
  // and asserting a $700 claim into it is a claim about the whole corpus at one instant — which
  // is what it read as, failing inside the full suite while passing alone.
  expect(html).toMatch(/data-handle="[a-z0-9-]+"/);
  // Its own canonical, so the two scopes are two indexable pages rather than one with a duplicate.
  expect(html).toContain(`href="${ORIGIN}/?scope=all"`);
  // The all-time view quotes no claim and opens no stream: an aggregate over every day is not
  // something today's claim can buy a position on, and patching it with today's deltas would
  // corrupt it rather than update it.
  expect(html).not.toContain("data-claim-widget");
  expect(html).not.toContain("data-live-market");

  // CONTROL for those two absences: the default view HAS both, through the same reader. Without
  // it, a renamed attribute would read as "all-time is correctly inert" on every page.
  const today = await (await request.get("/")).text();
  expect(today).toContain("data-claim-widget");
  expect(today).toContain("data-live-market");
  expect(today).toContain(`href="${ORIGIN}/"`);
  expect(today).toMatch(/for rank (<!--\$-->)?today/);
  expect(today).not.toContain("Paid today");
});

/**
 * The front page introduces a seller by NAME, and keeps the handle beside it.
 *
 * The API has always sent `display_name` to this board (`seller_cards`, shared by `today`,
 * `all_time` and `for_date`), the tag board renders it, and a home board that
 * discards it — so the page a cold visitor lands on read `#1 nora-hale $641 176h $110,900`, five
 * figures and a slug, while the page one click away said "Nora Hale". `entry.bio` appeared in one
 * route file in the whole app and `display_name` in none.
 *
 * Three assertions, and the third is the one that makes the first two mean anything:
 *
 *  1. a seller WITH a name is introduced by it, with the handle still on the row;
 *  2. a seller WITHOUT one falls back to the handle as the primary label — no blank cell, and no
 *     handle printed twice;
 *  3. both rows are the SAME HEIGHT. That is the constraint the whole design turns on: the live
 *     patcher reorders these rows by `data-handle`, and it can only do that without the page
 *     jumping under a reader's cursor while every row reserves identical space. A name rendered
 *     on a second line would pass the first two assertions and break the board.
 *
 * The anchor is asserted to still point at `/{handle}` — IA principle 1 says every board card
 * resolves to the profile, and changing the label a reader clicks is exactly the edit that could
 * have quietly changed where it goes.
 */
test("the home board renders the seller's name, keeps the handle, and keeps every row one height", async ({
  page,
}) => {
  const tag = uniqueHandle("hb-name");
  const named = uniqueHandle("hb-named");
  const anon = uniqueHandle("hb-anon");
  await sellerSession(named);
  await sellerSession(anon);
  await putProfile(named, { display_name: "Nora Hale", bio: null });
  // No `display_name` for the control — deliberately not "" — so the fallback branch is the one
  // a seller who never filled the field actually takes.
  await putProfile(anon, { bio: null });
  // 🔴 The amounts have to OUTBID every previous run, not merely look large.
  //
  // This asserted presence on the GLOBAL home board — a capped, shared, never-reset surface — with
  // a fixed $600. Several specs (`home-and-daily`, `seller-tags`, `tags-page`) already claim
  // seconds-since-epoch precisely because of that, and each of those claims is ~$17.9 million, so
  // the fixed amounts here sank below the fold the moment enough of them accumulated: the run that
  // found this had 180 claims for the day and the top of the board was entirely timestamps.
  //
  // `home-and-daily.spec.ts` states the rule this now follows — *"a fixed amount would eventually
  // leave this run's seller tied with dozens of leftovers from earlier runs, and ties break
  // alphabetically, not in our favour"*. The two rows keep their ORDER (named above anon), which
  // the height comparison below depends on.
  const top = Math.floor(Date.now() / 1000);
  await postClaim({ seller: named, tag, amountMinor: top, market: "human" });
  await postClaim({ seller: anon, tag, amountMinor: top - 1, market: "human" });

  await page.goto("/");
  const namedRow = page.locator(`[data-handle="${named}"]`).first();
  const anonRow = page.locator(`[data-handle="${anon}"]`).first();
  await expect(namedRow).toBeVisible();
  await expect(anonRow).toBeVisible();

  // 1 — the name is the label, and the handle is still on the row.
  await expect(namedRow.locator("a.handle")).toHaveText("Nora Hale");
  await expect(namedRow.locator(".row-handle")).toHaveText(named);
  await expect(namedRow.locator("a.handle")).toHaveAttribute("href", `/@${named}`);

  // 2 — the fallback, and no duplicate handle beside it.
  await expect(anonRow.locator("a.handle")).toHaveText(anon);
  await expect(anonRow.locator(".row-handle")).toHaveCount(0);

  // 3 — one height, and nothing clipped inside it.
  //
  // 🛑 The height comparison ALONE would be a test that cannot fail. `.board-row` is
  // `height: 6.25rem` (`src/board/rows.css`) — a fixed box, not `min-height` — so two rows agree
  // on height no matter what is inside them, and a name stacked onto a second line would overflow
  // the box rather than grow it. The equality is still worth asserting (it catches a future change
  // to `min-height`, which is when the patcher's shift-free reorder would start to break), but on
  // its own it would be measuring the stylesheet rather than what the row puts inside the box.
  //
  // So the real risk is measured too, on the two things the shared row stacks
  // inside that box. The NAME'S LINE (`.seller-line`, a fixed 1.5rem) must not need more vertical
  // space than it has: `scrollHeight > clientHeight` is exactly "this content is being cut off",
  // which is what a wrapped name looks like. And the row's LAST reserved line — the two-line bio,
  // reserved even though neither seller here wrote one — must end inside the row, or the lines
  // above it have grown and it is spilling onto the row below.
  const namedBox = await namedRow.boundingBox();
  const anonBox = await anonRow.boundingBox();
  expect(namedBox, "the named row has geometry").not.toBeNull();
  expect(anonBox, "the control row has geometry").not.toBeNull();
  expect(
    Math.abs((namedBox?.height ?? 0) - (anonBox?.height ?? 0)),
    "a name must not make a row taller than one without — the patcher reorders on equal heights",
  ).toBeLessThan(1);

  const overflow = await namedRow.locator(".seller-line").evaluate((line) => ({
    scrollHeight: line.scrollHeight,
    clientHeight: line.clientHeight,
  }));
  expect(
    overflow.scrollHeight,
    `the named seller's line is clipped: ${overflow.scrollHeight}px of content in ${overflow.clientHeight}px`,
  ).toBeLessThanOrEqual(overflow.clientHeight);

  // The control for that measurement: the line has real height to overflow. A line measured at
  // 0x0 — never rendered, or display:none — would satisfy the inequality above perfectly.
  expect(overflow.clientHeight, "the seller's line rendered with height").toBeGreaterThan(0);

  // `.seller-bio`, not `.seller-block`: on a narrow canvas the block is `display: contents` and
  // has no box of its own, while the bio is the row's last line in both layouts.
  const fit = await namedRow.evaluate((li) => {
    const bio = li.querySelector(".seller-bio")?.getBoundingClientRect();
    return {
      rowBottom: li.getBoundingClientRect().bottom,
      bioBottom: bio?.bottom ?? Number.POSITIVE_INFINITY,
      bioHeight: bio?.height ?? 0,
    };
  });
  expect(
    fit.bioBottom,
    `the row's last line ends ${fit.bioBottom - fit.rowBottom}px below the row`,
  ).toBeLessThanOrEqual(fit.rowBottom + 0.5);
  // Its control: the bio line is there with no bio written — the line is RESERVED, which is what
  // keeps a row with a bio and a row without one the same height (D64).
  expect(fit.bioHeight, "the empty bio still reserves its two lines").toBeGreaterThan(0);
});
