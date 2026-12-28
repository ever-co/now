// SPDX-License-Identifier: Apache-2.0
/**
 * Every board row shows its details — always, with nothing to open.
 *
 * There is no "See details": no row has an in-place `:target` expansion on the tag board or the
 * daily archive, no shared `#r-<handle>` link arrives pre-expanded, and no control
 * has its own grid cell under the rank at 390px. Row details are always shown, with no See
 * details, no View profile and no Hide details. The file is named for the control it rules out;
 * what it specs is that rule, on the ONE row every board renders (`src/board/rows.tsx`):
 *
 *  - **The details are in every row.** The name links to `/{handle}`; the tags line lists the
 *    seller's boards by name; the link chips go through `/out/{id}`; the bio is two lines, clamped
 *    by CSS rather than cut early by the server. A seller who wrote nothing gets the same lines,
 *    empty (D64: a live board moves nothing, so no row may be taller than another).
 *  - **Nothing to open.** No See details / View profile / Hide details, no `#r-` anchors, no
 *    `aria-expanded` — there is no closed state for any of them to name.
 *  - **Nothing fetched.** The details are in the document the server sent. The front page, the tag
 *    boards and the daily archive are all runtime-free (`src/routes-runtime.ts`), so the
 *    no-JavaScript runs below are not a courtesy: they are those pages' real posture.
 *
 * Every absence asserted here comes with a presence on the same page as its control: "no control"
 * and "no request" are equally true of a page that rendered no rows at all.
 */

import { expect, type Locator, type Page, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { postClaim, putProfile, sellerSession, sql, uniqueHandle } from "./helpers";

const WEB = E2E_WEB;

/**
 * A bio long enough that two lines cannot hold it at any width a board is drawn at (two desktop
 * lines hold roughly 260 characters), and short enough that the API sends it whole
 * (`BOARD_BIO_CHARS`, 360). Both halves matter: the row must END it with the stylesheet's ellipsis
 * after filling two lines, and a bio the server had already shortened would prove the server's
 * cut rather than the clamp. No `&`, `<`, `>` or quotes, so the raw HTML carries it byte for byte.
 */
const BIO =
  "I review pull requests for small teams that ship every day. I read the change, run it, and " +
  "write down what I would ask before it merges. Most sessions end with a short list of fixes and " +
  "one question nobody had asked yet. I work in Rust, TypeScript and SQL, and I am happy to pair " +
  "on a migration plan when a schema change keeps you up at night.";

/** The lead seller's one link, as its chip reads: a labelled link shows its label. */
const LINK_LABEL = "Ada's site";

/** D52's three tokens, verbatim — `SELLER_LINK_REL` in `src/profile/view.ts`. */
const SELLER_LINK_REL = "nofollow sponsored ugc";

/**
 * Two sellers on one tag, both also on a second tag where the leader holds SECOND place.
 *
 * The leader has a full card (name, long bio, a link); the other has none — the normal state of
 * most sellers, and the control for every "the line is reserved" assertion. The second tag is
 * there for the tags line: the API sends the leader's rank on it (2), and the chip must print the
 * tag's name only — a live board cannot keep a per-tag position current, and a stale "#2" is worse
 * than none.
 *
 * `leadAmount` puts the leader on the FRONT page when a test needs that: the global board is shared
 * by the whole suite and never reset, so only an amount above every earlier run's leftovers is sure
 * to land on its first page. Tests that read only this run's own tag board keep the small default,
 * so they do not crowd that page for everybody else.
 */
async function seeded(leadAmount = 2_200) {
  const tag = uniqueHandle("sd-tag");
  const other = uniqueHandle("sd-other");
  const lead = uniqueHandle("sd-lead");
  const next = uniqueHandle("sd-next");
  await sellerSession(lead);
  await sellerSession(next);
  await putProfile(lead, {
    display_name: "Ada Row",
    bio: BIO,
    kind: "human",
    links: [{ kind: "website", url: "https://ada.example", label: LINK_LABEL }],
  });
  await postClaim({ seller: lead, tag, amountMinor: leadAmount, market: "human" });
  await postClaim({ seller: next, tag, amountMinor: 1_600, market: "human" });
  await postClaim({ seller: next, tag: other, amountMinor: 3_000, market: "human" });
  await postClaim({ seller: lead, tag: other, amountMinor: 1_000, market: "human" });
  return { tag, other, lead, next };
}

/** A seller's row on whatever board the page shows. */
function rowOf(page: Page, handle: string): Locator {
  return page.locator(`.board-row[data-handle="${handle}"]`);
}

/** What a row must show, with nothing opened. */
type Shown = {
  readonly handle: string;
  /** The name link's text: the display name, or the handle when the seller set none. */
  readonly name: string;
  /** `""` for a seller with no bio — the line is still there, empty. */
  readonly bio: string;
  /** The tags line, by name. Order is the API's (biggest stake first), so it is not asserted. */
  readonly tags: readonly string[];
  /** The link chips' text, in the seller's own order. */
  readonly links: readonly string[];
};

/** Asserts one row shows every detail, in place, as it arrived. */
async function expectDetails(row: Locator, shown: Shown): Promise<void> {
  await expect(row, `no row for ${shown.handle} on this board`).toBeVisible();

  // The name opens the profile — no "View profile" link inside an expansion is needed.
  const name = row.locator(".seller-line a.handle");
  await expect(name).toHaveText(shown.name);
  await expect(name).toHaveAttribute("href", `/@${shown.handle}`);

  // The bio line is there whether or not the seller wrote one, and it is visible without opening
  // anything: reserved for the empty card, filled for the written one.
  const bio = row.locator(".seller-bio");
  await expect(bio).toBeVisible();
  await expect(bio).toHaveText(shown.bio);

  // Names only — no "#2" prefix, though the API sent one.
  const chips = row.locator(".seller-meta a.tag-chip-sm");
  await expect(chips).toHaveCount(shown.tags.length);
  // Each chip reads "#{name}", so a tag called "go" is not a link whose whole text is "go".
  expect((await chips.allTextContents()).map((text) => text.trim()).sort()).toEqual(
    [...shown.tags].map((tag) => `#${tag}`).sort(),
  );
  for (const tag of shown.tags) {
    await expect(row.locator(`a.tag-chip-sm[href="/tag/${tag}"]`)).toHaveCount(1);
  }

  // Through the redirect, never at the destination, with D52's tokens.
  const links = row.locator(".seller-meta .seller-links a");
  if (shown.links.length === 0) {
    await expect(links).toHaveCount(0);
  } else {
    await expect(links).toHaveText([...shown.links]);
    for (const href of await links.evaluateAll((anchors) =>
      anchors.map((anchor) => anchor.getAttribute("href") ?? ""),
    )) {
      expect(href, "a board row links to /out/{id}, not to the seller's URL").toMatch(
        /^\/out\/[^/]+$/,
      );
    }
    await expect(links.first()).toHaveAttribute("rel", SELLER_LINK_REL);
  }
}

/**
 * Every row on the page, not just the seeded ones, has the same open shape: a name linking to its
 * own profile, the tags-and-links line, the bio line, and nothing that opens or is opened.
 *
 * Read in one pass so a failure names every row at fault rather than the first. The first row's
 * visibility is the control: an empty board would otherwise have no faults to report.
 */
async function expectEveryRowOpen(page: Page): Promise<void> {
  const rows = page.locator(".board-row");
  await expect(rows.first()).toBeVisible();
  const faults = await rows.evaluateAll((items) =>
    items.flatMap((li) => {
      const handle = li.getAttribute("data-handle") ?? "(a row with no handle)";
      const found: string[] = [];
      if (li.querySelector(".seller-line a.handle")?.getAttribute("href") !== `/@${handle}`) {
        found.push(`${handle}: the name does not link to /@${handle}`);
      }
      if (li.querySelector(".seller-meta") === null) {
        found.push(`${handle}: no tags-and-links line`);
      }
      if (li.querySelector("p.seller-bio") === null) {
        found.push(`${handle}: no bio line`);
      }
      if (li.id !== "") {
        found.push(`${handle}: the row is an anchor target (id="${li.id}")`);
      }
      if (li.querySelector("[aria-expanded], [aria-controls], details, summary, a[href^='#']")) {
        found.push(`${handle}: the row has something to open`);
      }
      return found;
    }),
  );
  expect(faults, "every row shows its details with nothing to open").toEqual([]);
}

/** The removed control, by every name it had: its words, its anchors, its fragment links. */
async function expectNothingToOpen(page: Page): Promise<void> {
  await expect(page.getByText(/see details|view profile|hide details/i)).toHaveCount(0);
  await expect(page.locator('[id^="r-"]')).toHaveCount(0);
  await expect(page.locator('a[href*="#r-"]')).toHaveCount(0);
}

/**
 * The bio's clamp, measured: what the stylesheet sets, how many lines the row shows, and how many
 * the same text needs with the clamp taken off — at the same width, in the same type, beside the
 * original so it inherits exactly what the original does.
 */
async function clampOf(row: Locator) {
  return row.locator(".seller-bio").evaluate((bio) => {
    const style = getComputedStyle(bio);
    const line = Number.parseFloat(style.lineHeight);
    const box = bio.getBoundingClientRect();
    const free = bio.cloneNode(true) as HTMLElement;
    free.style.cssText =
      "position:absolute;left:0;top:0;visibility:hidden;display:block;height:auto;" +
      `max-height:none;overflow:visible;-webkit-line-clamp:none;width:${box.width}px`;
    bio.after(free);
    const needed = free.getBoundingClientRect().height;
    free.remove();
    return {
      clamp: style.getPropertyValue("-webkit-line-clamp"),
      line,
      shownLines: box.height / line,
      neededLines: needed / line,
    };
  });
}

/** Asserts the bio is two full lines of a longer text, ended by CSS. */
async function expectTwoLineClamp(row: Locator): Promise<void> {
  const clamp = await clampOf(row);
  expect(clamp.line, "the bio has no line height to count lines by").toBeGreaterThan(0);
  expect(clamp.clamp, "the bio's two lines are a CSS line-clamp").toBe("2");
  expect(clamp.shownLines, "the row shows exactly two lines of bio").toBeCloseTo(2, 1);
  // The control for the clamp: the text needs MORE than two lines here, so the two shown are full
  // and something had to end them. A bio that fitted would pass the line count with no clamp at all.
  expect(
    clamp.neededLines,
    "the bio fits unclamped, so this width cannot show the clamp",
  ).toBeGreaterThan(2.5);
}

test("a tag board row shows its details with nothing to open and nothing fetched, and its name opens the profile", async ({
  page,
}) => {
  const { tag, other, lead, next } = await seeded();
  await page.setViewportSize({ width: 1280, height: 800 });

  // Every request the page makes, from the document on.
  const requests: { url: string; type: string }[] = [];
  page.on("request", (request) => {
    requests.push({ url: request.url(), type: request.resourceType() });
  });

  const response = await page.goto(`/tag/${tag}`);
  if (response === null) throw new Error(`/tag/${tag} answered with no document`);
  expect(response.status()).toBe(200);

  const leadRow = rowOf(page, lead);
  const nextRow = rowOf(page, next);
  // The tags line leaves out this board — every row on /tag/{tag} ranks on it — and lists the other
  // one by name only, though the leader holds #2 there and the API says so.
  await expectDetails(leadRow, {
    handle: lead,
    name: "Ada Row",
    bio: BIO,
    tags: [other],
    links: [LINK_LABEL],
  });
  await expectDetails(nextRow, { handle: next, name: next, bio: "", tags: [other], links: [] });
  await expectEveryRowOpen(page);
  await expectNothingToOpen(page);
  await expectTwoLineClamp(leadRow);

  // From the server: every detail is in the document as it arrived, so no request can be what
  // fills them in. The handle is the control — this is the right document, not an empty shell.
  const html = await response.text();
  expect(html).toContain(`data-handle="${lead}"`);
  expect(html, "the bio arrives whole, in the document").toContain(BIO);
  expect(html).toContain(`href="/tag/${other}"`);
  expect(html).toContain(`href="/@${lead}"`);
  expect(html).toMatch(/href="\/out\/[^"]+"/);

  // And nothing is fetched afterwards either — not on load, not when a reader points at the row or
  // tabs onto its rank (the only thing in a row that reacts, and it reacts with CSS).
  // Opacity, not visibility: a closed tip is `opacity: 0`, which Playwright still calls visible.
  await leadRow.hover();
  await leadRow.locator(".rank-badge").focus();
  await expect(leadRow.locator(".rank-tip")).toHaveCSS("opacity", "1");
  const fetched = requests
    .filter((request) => request.type === "fetch" || request.type === "xhr")
    .map((request) => request.url);
  expect(fetched, "a row's details must not be fetched").toEqual([]);

  // THE CONTROL for the empty request log: the same listener does record a real navigation — the
  // one the name link makes, which is the way into the profile now that "View profile" is gone.
  await leadRow.locator(".seller-line a.handle").click();
  await page.waitForURL(`**/@${lead}`);
  expect(
    requests.some(
      (request) => request.type === "document" && new URL(request.url).pathname === `/@${lead}`,
    ),
    "the request listener recorded nothing at all",
  ).toBe(true);
});

test("with JavaScript off, the front page and the tag board show every row's details", async ({
  browser,
}) => {
  // Above every earlier run's leftovers, so the leader is on the front page's first page.
  const { tag, other, lead, next } = await seeded(Math.floor(Date.now() / 1000));
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();

  // The front page: the same row, and the tags line keeps BOTH boards — this page is not one of
  // them, so nothing is left out as redundant.
  await page.goto(`${WEB}/`);
  // THE CONTROL for "with JavaScript off": the shell's pre-paint script, which marks every page it
  // runs on, did not run here.
  await expect(page.locator("html")).not.toHaveAttribute("data-js", /.*/);
  await expectDetails(rowOf(page, lead), {
    handle: lead,
    name: "Ada Row",
    bio: BIO,
    tags: [tag, other],
    links: [LINK_LABEL],
  });
  await expectEveryRowOpen(page);
  await expectNothingToOpen(page);

  // The tag board: its own tag left off the line, the seller with no card still a full row.
  await page.goto(`${WEB}/tag/${tag}`);
  await expectDetails(rowOf(page, lead), {
    handle: lead,
    name: "Ada Row",
    bio: BIO,
    tags: [other],
    links: [LINK_LABEL],
  });
  await expectDetails(rowOf(page, next), {
    handle: next,
    name: next,
    bio: "",
    tags: [other],
    links: [],
  });
  await expectEveryRowOpen(page);
  await expectNothingToOpen(page);

  await context.close();
});

/**
 * The daily archive renders the same `BoardRows` as the front page and the tag boards, so a closed
 * day's rows carry the same details — frozen ranks, the same open row.
 */
test("a closed day's rows show the same details, with JavaScript off", async ({ browser }) => {
  // No product path reaches a closed day, so both sellers claim today and their claims' day key is
  // rewound onto yesterday — the fixture `home-and-daily.spec.ts` uses for the archive. Two sellers,
  // so the page is guaranteed a second row to be the control on a freshly reset database.
  const lead = uniqueHandle("sd-day-lead");
  const next = uniqueHandle("sd-day-next");
  const leadTag = uniqueHandle("sd-day");
  const nextTag = uniqueHandle("sd-day");
  await sellerSession(lead);
  await sellerSession(next);
  await putProfile(lead, {
    display_name: "Day Row",
    bio: BIO,
    kind: "human",
    links: [{ kind: "website", url: "https://day.example", label: "Day site" }],
  });
  // Seconds since the epoch: above every earlier run's leftovers, so both rows are on page one.
  const amount = Math.floor(Date.now() / 1000);
  await postClaim({ seller: lead, tag: leadTag, amountMinor: amount, market: "human" });
  await postClaim({ seller: next, tag: nextTag, amountMinor: amount - 1, market: "human" });
  const day = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);
  const moved = await sql<{ seller: string }>(
    "UPDATE p_ranks.claim SET day = $1 WHERE seller = ANY($2) RETURNING seller",
    [day, [lead, next]],
  );
  expect(moved, "the rewind did not move both claims onto the closed day").toHaveLength(2);

  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`${WEB}/daily/${day}`);
  await expect(page.locator("html")).not.toHaveAttribute("data-js", /.*/);

  // The tags line on a closed day lists the boards held THAT day — the rewound claim's own tag.
  const leadRow = rowOf(page, lead);
  const nextRow = rowOf(page, next);
  await expectDetails(leadRow, {
    handle: lead,
    name: "Day Row",
    bio: BIO,
    tags: [leadTag],
    links: ["Day site"],
  });
  await expectDetails(nextRow, { handle: next, name: next, bio: "", tags: [nextTag], links: [] });
  await expectEveryRowOpen(page);
  await expectNothingToOpen(page);

  // Shown always, and still one height (D64): the full card costs its row nothing over the empty
  // one beside it, or "always shown" would have traded the expansion for a ragged board.
  const heights = await Promise.all(
    [leadRow, nextRow].map(async (row) => (await row.boundingBox())?.height ?? 0),
  );
  expect(heights[0], "the row has no height to compare").toBeGreaterThan(0);
  expect(heights[0], "a full card made its row taller than an empty one").toBe(heights[1]);

  await context.close();
});

/**
 * The narrow canvas re-flows the row — the rank in its gutter, then the name, the figures, the
 * bio, and the tags and links, each on its own track (`board/rows.css`) inside a FIXED height. That
 * is where "always shown" could quietly fail: a line pushed past the row's height is still in the
 * DOM and simply clipped. So every line is placed, not just found.
 *
 * The rank keeps its own gutter: a row that loses the rank's column lands the rank at the right
 * edge of the row, beside the earnings.
 */
test("at 390px a row's details stay inside its fixed height, beside the rank's gutter", async ({
  page,
}) => {
  const { tag, lead } = await seeded();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`/tag/${tag}`);
  const row = rowOf(page, lead);
  await expect(row.locator(".seller-bio")).toHaveText(BIO);
  await expect(row.locator(".seller-meta a.tag-chip-sm")).toBeVisible();
  await expect(row.locator(".seller-meta .seller-links a")).toBeVisible();

  const boxes = await row.evaluate((li) => {
    const edges = (rect: DOMRect) => ({
      left: Math.round(rect.left),
      right: Math.round(rect.right),
      top: Math.round(rect.top),
      bottom: Math.round(rect.bottom),
    });
    const box = (selector: string) => {
      const element = li.querySelector(selector);
      return element ? edges(element.getBoundingClientRect()) : null;
    };
    return {
      row: edges(li.getBoundingClientRect()),
      rank: box(".rank"),
      name: box(".seller-line"),
      meta: box(".seller-meta"),
      bio: box(".seller-bio"),
      scrollWidth: document.documentElement.scrollWidth,
      clientWidth: document.documentElement.clientWidth,
    };
  });
  const { rank, name, meta, bio } = boxes;
  if (rank === null || name === null || meta === null || bio === null) {
    throw new Error(`a line of the row is missing: ${JSON.stringify(boxes)}`);
  }
  // The control: the name line is there and has width, so "right of the rank" means something.
  expect(name.right - name.left).toBeGreaterThan(200);
  for (const [label, line] of [
    ["name", name],
    ["tags and links", meta],
    ["bio", bio],
  ] as const) {
    expect(
      rank.right,
      `the rank left its gutter: it spans ${rank.left}-${rank.right}px and the ${label} line starts at ${line.left}px`,
    ).toBeLessThanOrEqual(line.left);
  }
  // In order, top to bottom — the name, what the seller wrote, then the tags and links (the
  // bio reads straight under the name) — and the last of them inside the row.
  expect(name.bottom).toBeLessThanOrEqual(bio.top);
  expect(bio.bottom).toBeLessThanOrEqual(meta.top);
  expect(
    meta.bottom,
    `the tags and links run past their row: the row ends at ${boxes.row.bottom}px and the line at ${meta.bottom}px`,
  ).toBeLessThanOrEqual(boxes.row.bottom);
  await expectTwoLineClamp(row);
  expect(boxes.scrollWidth, "the page scrolls sideways at 390px").toBeLessThanOrEqual(
    boxes.clientWidth,
  );
});
