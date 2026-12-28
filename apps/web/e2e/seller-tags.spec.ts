// SPDX-License-Identifier: Apache-2.0
/**
 * The seller's tag index (`/sell/tags`) against the buyer's (`/tags`).
 *
 * The two are one component and one loader, and the ruling is that they are
 * nonetheless two pages: separate URLs, each its own canonical, the difference made real by
 * conditional rendering rather than by a second copy of the index. Which makes this file's job
 * unusual — almost everything here is a pair of assertions, one on each page, because the
 * property under test is a DIFFERENCE and a difference cannot be observed from one side.
 *
 * That pairing is also the control. "The mint door is not on `/tags`" is satisfied by a scan that
 * found nothing at all — a renamed id, a page that 500ed, a fetch to the wrong port — so every
 * absence below is asserted next to the presence that proves the scan works.
 *
 * Read from raw responses rather than a hydrated DOM, like `tags-page.spec.ts` next door: both
 * pages are runtime-free, half their audience is a crawler or an agent, and a check that needed
 * JavaScript to pass would be measuring a guarantee neither page makes.
 */

import { expect, test } from "@playwright/test";

import { E2E_WEB } from "./global-setup";
import { API, ORIGIN, postClaim, sellerSession, uniqueHandle } from "./helpers";

const WEB = E2E_WEB;

/** The response body with SSR's comment markers removed — the visible text is what is asserted. */
async function visibleText(path: string): Promise<string> {
  const raw = await (await fetch(`${WEB}${path}`)).text();
  return raw.replace(/<!--[^>]*?-->/g, "");
}

/** The document head alone, for the tags that only mean anything inside it. */
function head(html: string): string {
  return /<head[^>]*>([\s\S]*?)<\/head>/i.exec(html)?.[1] ?? "";
}

/** Every canonical href in the head, in order — a second one is the failure being guarded. */
function canonicals(html: string): string[] {
  return (head(html).match(/<link[^>]*>/gi) ?? [])
    .filter((tag) => /rel="canonical"/i.test(tag))
    .map((tag) => /href="([^"]+)"/i.exec(tag)?.[1] ?? "");
}

function titleOf(html: string): string {
  return /<title[^>]*>([\s\S]*?)<\/title>/i.exec(head(html))?.[1] ?? "";
}

function descriptionOf(html: string): string {
  const meta = head(html).match(/<meta[^>]*>/gi) ?? [];
  const tag = meta.find((m) => /name="description"/i.test(m)) ?? "";
  return /content="([^"]*)"/i.exec(tag)?.[1] ?? "";
}

/** How many times a pattern occurs — `grep -c` counts lines, and this page is one long line. */
function count(html: string, pattern: RegExp): number {
  return (html.match(pattern) ?? []).length;
}

test("the mint door is the seller's, and on the seller's page it LEADS", async () => {
  const buyer = await visibleText("/tags");
  const seller = await visibleText("/sell/tags");

  // The absence, and its control on the same scan: `/tags` offers no door that costs money to
  // walk through, and `/sell/tags` does.
  expect(buyer, "the buyer's index must carry no mint door").not.toContain('id="mint-tag"');
  expect(seller, "the seller's index must carry the mint door").toContain('id="mint-tag"');
  expect(seller).toContain("Start a new tag");

  // And the ruling's actual point, which presence alone does not test. As the LAST block on the
  // page, below a hundred rows and fifty chips, the door would be, on a phone, most of a
  // minute of scrolling between a seller and the one control they came for. Document order is the
  // measurement, taken from the server's own bytes.
  const door = seller.indexOf('id="new-tag"');
  const columns = seller.indexOf('class="tag-cols"');
  const grid = seller.indexOf('id="all-tags"');
  expect(door, "the mint door is missing entirely").toBeGreaterThan(-1);
  expect(columns, "the busiest ranking is missing entirely").toBeGreaterThan(-1);
  expect(grid, "the A–Z grid is missing entirely").toBeGreaterThan(-1);
  expect(door, "the mint door must come before the ranking").toBeLessThan(columns);
  expect(door, "the mint door must come before the A–Z grid").toBeLessThan(grid);

  // Its own heading is above the ranking too, so the block leads rather than merely starting there.
  expect(seller.indexOf("Start a new tag")).toBeLessThan(columns);
});

test("the shared rows still render on both, from the same loader", async () => {
  // A tag of this run's own, priced to outrank a database that is never reset — the suite's
  // established idiom for the busiest-100 cap (see tags-page.spec.ts).
  const slug = uniqueHandle("e2e-shared");
  await postClaim({
    seller: uniqueHandle("e2e-sharer"),
    tag: slug,
    amountMinor: Math.floor(Date.now() / 1000),
  });

  const buyer = await visibleText("/tags");
  const seller = await visibleText("/sell/tags");

  // The same tag, on both, in the initial HTML — the property that makes one loader worth having.
  for (const [name, html] of [
    ["buyer", buyer],
    ["seller", seller],
  ] as const) {
    expect(html, `${name}: the fresh tag is missing from the busiest list`).toContain(
      `/tag/${slug}`,
    );
    expect(html, `${name}: the ordering disclosure is missing`).toContain("sellers paid");
    expect(html, `${name}: the filter form is missing`).toContain('id="tag-q"');
    expect(html, `${name}: the A–Z grid is missing`).toContain("All tags, A–Z");
  }

  // Not merely present on both — the SAME rows. The busiest list is money-ordered from one query,
  // so the two pages must name the tags in the same order or they are not sharing a loader.
  const tagsOf = (html: string) =>
    [...html.matchAll(/class="tag-name" href="\/tag\/([^"]+)"/g)].map((m) => m[1]);
  const buyerTags = tagsOf(buyer);
  const sellerTags = tagsOf(seller);
  expect(buyerTags.length, "the buyer's busiest list rendered no rows").toBeGreaterThan(0);
  // The seller's page repeats the tag-name link inside "Your boards today" when signed in; this
  // request is anonymous, so the two lists are the busiest ranking on both sides.
  expect(sellerTags).toEqual(buyerTags);
});

test("the seller's columns are the seller's, and every row carries a door", async () => {
  const buyer = await visibleText("/tags");
  const seller = await visibleText("/sell/tags");

  // Absences with their controls: three columns on the buyer's page, five on the seller's.
  expect(buyer).not.toContain("Top paid rank");
  expect(buyer).not.toContain('class="tag-you"');
  expect(seller).toContain("Top paid rank");
  expect(seller).toContain('class="tag-you"');
  // The buyer's three are still there, on both, and named — the seller's page adds, never swaps.
  // Ranks claimed, never a bare "Claims", which a reader takes for a refund,
  // and the shown market's four figures on both framings.
  for (const column of ["Tag", "Ranks claimed", "Ranks paid", "Time sold", "Earned"]) {
    expect(buyer, `buyer: the ${column} column lost its label`).toContain(`>${column}<`);
    expect(seller, `seller: the ${column} column lost its label`).toContain(`>${column}<`);
  }

  // One price cell and one door per busiest row. Counted rather than sampled, because a slot
  // rendered for the first row only would satisfy every assertion above it.
  const rows = count(seller, /class="tag-row"/g);
  expect(rows, "the seller's busiest list rendered no rows").toBeGreaterThan(0);
  expect(count(seller, /class="tag-top"/g), "one Top paid rank cell per row").toBe(rows);
  expect(count(seller, /class="tag-you"/g), "one You cell per row").toBe(rows);
  expect(count(seller, /class="tag-claim[" ]/g), "one claim door per row").toBe(rows);
  // And the buyer's page grew none of them.
  expect(count(buyer, /class="tag-top"/g)).toBe(0);
  expect(count(buyer, /class="tag-claim[" ]/g)).toBe(0);

  // The door on a row is the same door the rest of the site computes — `~/claim-door` decides the
  // address from the deployment's posture, so this asks the stack rather than assuming one.
  const terms = (await (await fetch(`${API}/v1/checkout/terms`)).json()) as Record<string, unknown>;
  const element = terms.checkout === true && terms.tos !== "" && terms.privacy !== "";
  // Scoped to the ROW door — `class="tag-claim"` immediately followed by its href — rather than
  // counting every claim address on the page.
  //
  // A page-wide count compared against the row count would be exact only if the rows were the
  // only doors here. `/sell/tags` also offers D100's thirty starter tags,
  // each a link into the same claim door, so the page-wide count is rows + 30 and the
  // assertion failed on a page where every row's door was perfectly correct. Narrowing it to the
  // row door is what keeps it asking its own question.
  const rowDoor = element
    ? /class="tag-claim[^"]*"\s+href="\/claim\?tag=/g
    : /class="tag-claim[^"]*"\s+href="\/dashboard\?claim_tag=/g;
  const wrongHref = element ? /href="\/dashboard\?claim_tag=/g : /href="\/claim\?tag=/g;
  expect(count(seller, rowDoor), "every row's door is aimed at this posture's claim form").toBe(
    rows,
  );
  // This one stays PAGE-WIDE, and is stronger for it: no door anywhere on this page — row,
  // starter tag or anything added later — may be aimed at the other posture.
  expect(count(seller, wrongHref), "a door on this page is aimed at the OTHER posture").toBe(0);
});

test("each page names itself, and its own words", async () => {
  const buyer = await (await fetch(`${WEB}/tags`)).text();
  const seller = await (await fetch(`${WEB}/sell/tags`)).text();

  // The canonical is what the ruling turns on: two URLs, each pointing at ITSELF, which is only
  // honest if the pages differ. Every canonical in each head must therefore name that page —
  // `@solidjs/meta` accumulates rather than replaces, so a canonical written as two conditional
  // arms is how a page comes to advertise somebody else's URL (canonical.spec.ts owns that story
  // for seller pages; this is the same hazard on this surface).
  expect(new Set(canonicals(buyer))).toEqual(new Set([`${ORIGIN}/tags`]));
  expect(new Set(canonicals(seller))).toEqual(new Set([`${ORIGIN}/sell/tags`]));
  // ...and the seller's page did not GROW one. Measured: `/tags`, `/`, `/sell` and `/about`
  // can each serve their single canonical element twice in the head — an SSR duplication that is site-wide and not this page's to fix. It
  // is asserted as an equality between the two pages rather than papered over with `>= 1`, so the
  // day somebody fixes it this test keeps holding, and the day this page adds one it does not.
  expect(canonicals(seller).length).toBe(canonicals(buyer).length);

  // And the difference the canonicals are asserting. Identical titles and descriptions on two
  // self-canonical URLs is precisely the duplicate each of them is denying: the seller's page must
  // not render the buyer's `<title>` word for word.
  expect(titleOf(buyer)).not.toBe("");
  expect(titleOf(seller)).not.toBe("");
  expect(titleOf(seller)).not.toBe(titleOf(buyer));
  expect(titleOf(seller)).toMatch(/seller/i);
  expect(descriptionOf(buyer)).not.toBe("");
  expect(descriptionOf(seller)).not.toBe("");
  expect(descriptionOf(seller)).not.toBe(descriptionOf(buyer));
});

test("the seller's page tells a cache that its body depends on a cookie", async () => {
  // `/sell/tags` is the first INDEXABLE page on Ever Now whose body varies by session: it is in the
  // sitemap, it is its own canonical, and a few lines of it are one seller's standings. Nothing
  // serves this site's HTML from a shared cache today, which is why the header is worth asserting
  // rather than assuming — the day a CDN goes in front, the failure is one seller's boards served
  // to everybody who asked for the tag index, and it will not look like a bug in this page.
  const seller = await fetch(`${WEB}/sell/tags`);
  expect(seller.headers.get("vary")?.toLowerCase()).toContain("cookie");

  // The control, and the second thing it proves: the buyer's page does not vary, because nothing
  // on it reads a session. A `Vary` that had leaked onto `/tags` would be a quiet cache-hit-rate
  // regression on the busiest public page.
  const buyer = await fetch(`${WEB}/tags`);
  expect(buyer.headers.get("vary")?.toLowerCase() ?? "").not.toContain("cookie");
});

test("the seller's page explains ranking, and says which half is not built", async () => {
  const seller = await visibleText("/sell/tags");
  const buyer = await visibleText("/tags");

  expect(seller).toContain('id="how-ranking-works"');
  expect(buyer, "the explainer is the seller's, not the index's").not.toContain(
    'id="how-ranking-works"',
  );

  // The facts it exists to carry, each traceable to a ruling: the claim is a purchase and not a
  // bid (C1), a re-claim is additive (D95 §Q16), it carries no fee (D115), and the boards are
  // segmented (D54).
  expect(seller, "a claim must be distinguished from a bid").toMatch(/not a bid/i);
  expect(seller, "the additive re-claim is the fact a climb is priced from").toMatch(/adds/i);
  expect(
    seller.replace(/<[^>]+>/g, ""),
    "a rank carries no fee, so $5 is what is charged",
  ).toContain("a $5 rank costs $5");
  expect(seller, "humans and agents rank separately").toMatch(/separate boards/i);

  // A space, asserted on the text a reader actually gets, because JSX quietly eats the one that
  // belongs here: a newline between an element and the word after it is REMOVED rather than
  // collapsed to a space, so `<em>Top claim</em>` at the end of a source line renders "Top
  // claimcolumn" on the page while every other assertion in this file passes. Only reading the
  // served page shows it — hence this line, and hence stripping the markup rather than matching
  // around it: the defect is invisible in the HTML and obvious in the prose.
  const prose = (await visibleText("/sell/tags")).replace(/<[^>]*>/g, "");
  expect(prose, "the guide ran two words together at an element boundary").toContain(
    "Top paid rank column",
  );

  // The gap, stated on the page that invites somebody to mint a tag. `boards-and-ranking.md` is
  // explicit that the missing half of D74 2.15 is a gap rather than the design, and this is the
  // surface where its absence is a decision a payer is making.
  //
  // 🔑 HALF OF IT IS CLOSED and this assertion is narrowed to match. D74 2.15 names two
  // artefacts — a reserved list and a merge tool. The reserved list exists
  // (`ever_now_plugin_tags::reserved`), so requiring BOTH to be named as unbuilt would hold the
  // page to a claim about the product that is not true.
  //
  // The shape the assertion is for: the REMAINING gap must be reachable
  // without crossing a full stop, so a reader gets it in one sentence rather than assembling it
  // out of two paragraphs that each say half.
  expect(seller, "the still-unbuilt half of D74 2.15 must be said out loud").toMatch(
    /still missing is a tool for merging[^.]*two markets/i,
  );

  // And the half that IS built is stated too, on the same page. Without this the page could go
  // quiet about the reserved list entirely and the assertion above would still pass — which is
  // how a page ends up describing only what it lacks.
  expect(seller, "the page must say the brand is reserved, now that it is").toMatch(
    /reserved[^.]*mistaken for one we run/i,
  );

  // The vocabulary gate lives in a unit test on the sources; this is the served page, which is
  // the thing a payment underwriter would actually read (C1).
  expect(seller).not.toMatch(/\bauction/i);
});

test("a seller's own standings are on the page, and anonymous is not signed in", async () => {
  // Anonymous first, and it is the control: it proves the block renders for everybody, so a
  // signed-in assertion below cannot pass on markup that is simply always there.
  const anonymous = await visibleText("/sell/tags");
  expect(anonymous).toContain('id="your-boards"');
  expect(anonymous).toMatch(/Sign in to see where you rank/i);

  // A seller with a handle and a claim placed today, driven through a real session cookie.
  // Seconds-since-epoch as the amount, the suite's idiom for a database that is never reset: the
  // busiest list caps at 100 by money, and the `You` column asserted at the end of this test can
  // only be read on a row that is actually rendered.
  const handle = uniqueHandle("e2e-stand");
  const tag = uniqueHandle("e2e-standtag");
  const token = await sellerSession(handle);
  await postClaim({ seller: handle, tag, amountMinor: Math.floor(Date.now() / 1000) });

  const response = await fetch(`${WEB}/sell/tags`, {
    headers: { cookie: `ever_now_session=${token}` },
  });
  expect(response.status).toBe(200);
  const mine = (await response.text()).replace(/<!--[^>]*?-->/g, "");

  // The standings are SERVER-rendered under the session — this page ships no framework runtime,
  // so a standing patched in on the client would be a standing nobody sees.
  expect(mine, "the signed-in page still shows the anonymous prompt").not.toMatch(
    /Sign in to see where you rank/i,
  );
  expect(mine, "the seller's own board is missing from Your boards today").toContain(
    'class="standing-row"',
  );
  expect(mine).toContain(`/tag/${tag}`);
  // Rank, not just the row: #1 on a board this run created a moment ago and nobody else is on.
  expect(mine).toMatch(/class="standing-rank">#1/);
  // Alone on the board, so there is nobody ahead — the gap cell says so rather than "$0 behind",
  // which would read as a bill for nothing.
  // Tags rather than `<b>` exactly: SSR stamps a hydration key onto the element, so the assertion
  // is "the gap cell says Leading", not "the gap cell contains this literal markup".
  expect(mine).toMatch(/class="standing-gap">(?:<[^>]*>|\s)*Leading/);
  // The board is named, so a seller with the same tag on two markets can tell the rows apart.
  expect(mine).toMatch(/class="standing-board">Humans</);

  // And the same session sees its rank in the busiest list's `You` column, which is the column's
  // entire purpose. The tag is this run's own, so a held marker on it can only be this session's.
  expect(mine).toContain('class="tag-claim tag-claim-held"');
});

/**
 * D100's thirty starter tags reach a person, on the page that invites them to mint a tag.
 *
 * # Why this is the only place they CAN reach one
 *
 * The thirty exist so early claimants converge on one board rather than splitting one bidding war
 * across `marketing-services`, `growth-marketing` and `mktg`. The obvious delivery —
 * seed them as boards — is impossible: there is no tag table. A tag is a COLUMN on a claim, so a
 * board exists exactly when somebody has paid onto it, and minting the thirty would mean writing
 * thirty claims nobody made (D61, spec 016 FR-045).
 *
 * So they can only arrive as a suggestion at the moment somebody is choosing, which is what these
 * assertions hold. The constant has existed with its own tests since it was ruled; its only
 * consumers were the synthetic dev seeder and those tests.
 */
test("the thirty starter tags are offered where a tag is chosen, grouped as they are ruled", async ({
  page,
}) => {
  await page.goto(`${E2E_WEB}/sell/tags`);

  // The native suggestion list, attached to the input the form already had. `datalist` works with
  // scripting off, which is why it is the mechanism.
  const options = page.locator("#starter-tags option");
  await expect(options, "D84 §c rules the count at thirty").toHaveCount(30);

  // The grouping is the half a flat autocomplete cannot carry, and D100 rules seven groups.
  const groups = page.locator(".tags-starter-group h4");
  await expect(groups).toHaveCount(7);

  // The input actually points at the list — without this the datalist is present and inert, which
  // looks identical in the markup and offers nothing to a person.
  await expect(page.locator("#mint-tag")).toHaveAttribute("list", "starter-tags");

  // …and each is a real door, not decoration: a link straight to the claim form with the tag
  // filled in, so the whole surface works with no script at all.
  const first = page.locator(".tags-starter-group a").first();
  await expect(first).toHaveAttribute("href", /[?&](tag|claim_tag)=/);
});

test("the starter set is served as its own thing, and is not the board index", async () => {
  const response = await fetch(`${API}/v1/tags/starter`);
  expect(response.status).toBe(200);
  const body = (await response.json()) as {
    total: number;
    groups: { group: string; tags: string[] }[];
  };
  expect(body.total, "the count is itself a ruling (D84 §c)").toBe(30);
  expect(body.groups).toHaveLength(7);
  expect(body.groups.flatMap((group) => group.tags)).toHaveLength(30);

  // 🔑 THE CONTROL, and the distinction that matters. `/v1/tags` is the index of boards with a
  // claim TODAY and must stay that way — `boards-and-ranking.md` is explicit that an index padded
  // with empty tags would be a catalogue of nothing. If the starter set had leaked into it, this
  // would fail and the two surfaces would have quietly become one.
  const index = await fetch(`${API}/v1/tags?limit=500`);
  const indexBody = (await index.json()) as { tags: { tag: string }[] };
  const claimed = new Set(indexBody.tags.map((row) => row.tag));
  const unclaimedStarters = body.groups
    .flatMap((group) => group.tags)
    .filter((slug) => !claimed.has(slug));
  expect(
    unclaimedStarters.length,
    "a starter tag nobody has paid onto must NOT appear in the board index",
  ).toBeGreaterThan(0);
});
