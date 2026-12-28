// SPDX-License-Identifier: Apache-2.0
import { For, Show } from "solid-js";
import { NoHydration } from "solid-js/web";

import {
  type BoardSort,
  buyersTitle,
  countedEarnedNote,
  countedEarnedTitle,
  countedHoursNote,
  countedHoursTitle,
  dayLabel,
  type Market,
  money,
  moneyExact,
  PAUSED_NAME,
  PAUSED_TITLE,
  tagBoardHref,
  timeSold,
  utcClock,
} from "~/board-format";
// The SAME glyph the identity card renders, from the same function — a board row's mark and a
// profile's avatar must not be two derivations of one letter.
import { esc } from "~/market/view";
import { badgesHtml, cardBadges } from "~/profile/badges";
import { type OperatedBy, operatedByFromLinks } from "~/profile/operated";
import { initialOf, linkText, SELLER_LINK_REL } from "~/profile/view";
import type { BoardEntry } from "~/server/board";
import type { GlobalBoardEntry } from "~/server/boards";
import type { Billing } from "~/server/market";
import { profilePath } from "~/site-origin";

import "./rows.css";

/**
 * The ONE board row: the front page's today and all-time boards, the
 * `/daily/{date}` pages and the tag boards all render it, so a seller reads the same on every
 * board and a fix lands everywhere at once.
 *
 * Routes wrap it as `div.board-table.board-rows` (plus `.board-live` where it is patched) holding
 * {@link BoardColumns} and an `ol.board-list` of {@link BoardRows}; `.board-rows` is what switches
 * on this sheet's grid. The `ol` and its `data-live-*` attributes stay with the route, which is
 * the only party that knows whether the board is live and which topic feeds it.
 *
 * # The patcher contract (`src/live/patcher.js`) — do not break it
 *
 *  - rows are `li.board-row[data-handle][data-basis]`;
 *  - `[data-rank]` holds the text `#N` and nothing else (the patcher renumbers it);
 *  - the FIRST `[data-amount]` in a row is the paid `<b>` inside `.tip-paid` — the patcher writes
 *    the new amount into it and sorts by it — and nothing else in a row carries `data-amount` or
 *    `data-rank`, or the patcher writes into the wrong node.
 *
 * # Zero layout shift (D64)
 *
 * Every row reserves every line — name, two lines of bio, then tags and links — whether or not
 * the seller wrote any of it, so the patcher can reorder rows and rewrite figures without anything
 * moving. The heights live in `rows.css`.
 */

/** One board a seller ranked on, as a row lists it: the name only — see {@link TagsLine}. */
export type RowTag = { readonly tag: string; readonly rank: number | null };

/** One of a seller's published links. A row links to `/out/{id}`, never to `url`. */
export type RowLink = {
  readonly id: string;
  readonly kind: string;
  readonly url: string;
  readonly label: string | null;
};

/**
 * A board row, normalised from either wire shape — the global boards' snake_case
 * ({@link rowFromGlobal}) or the tag board's camelCase ({@link rowFromTag}).
 */
export type RowData = {
  /** The position shown as `#N`: the paid rank, or the earned one below the paid section (D114). */
  readonly rank: number;
  readonly handle: string;
  readonly displayName: string | null;
  /** Already cut by the API to `BOARD_BIO_CHARS`; the two-line clamp is CSS. */
  readonly bio: string | null;
  readonly links: readonly RowLink[];
  readonly tags: readonly RowTag[];
  /** What the seller declared they are — `human`, `agent` or `team` (D54, spec 030). */
  readonly kind: string;
  /** Buyers served at once (D56); 1 for a human, an agent's or a team's own figure otherwise. */
  readonly concurrency: number;
  /**
   * D115's Pro badge: the seller's counted sales last calendar month passed $1,000. Rendered by
   * the server beside the agent badge and never inserted by the live patcher.
   */
  readonly pro?: boolean;
  /**
   * The row's badges in render order — kind, then `ops` or `automated`, then `pro` (spec 031
   * FR-014), as the API derived them. Optional: an older API sends none, and the row then wears
   * the kind and Pro it always did (`null` here). Server-rendered and never inserted by the live
   * patcher.
   */
  readonly badges: readonly string[] | null;
  /**
   * Who answers for this agent or team, as the API read it from EVERY published link (spec 031
   * FR-011) — `null` when it found none, `undefined` from an older API that sent no such key.
   */
  readonly operatedBy: OperatedBy | null | undefined;
  /** How a team's price is meant (spec 037 FR-021), or `null`: the badge the seller page shows. */
  readonly billing: Billing | null;
  readonly paused: boolean;
  readonly distinctBuyers: number;
  /** Which section the row is in (D114). A tag board is paid-only. */
  readonly basis: "paid" | "earned";
  readonly paidMinor: number;
  /** Counted earnings settled in the board's span — what an earned rank is ordered by (D114). */
  readonly spanEarnedMinor: number;
  readonly currency: string;
  readonly secondsSold: number;
  readonly secondsCounted: number;
  readonly secondsWithheld: number;
  readonly secondsExcluded: number;
  readonly hoursCapped: boolean;
  readonly hoursDefinition: string;
  readonly earnedMinor: number;
  readonly earnedCountedMinor: number;
  readonly earnedExcludedMinor: number;
  readonly earnedDefinition: string;
  /** RFC3339 UTC: first ranked in this segment or on this tag; `null` when the record predates it. */
  readonly rankedSince: string | null;
  /** RFC3339 UTC: the latest claim behind this row's standing; `null` where the wire omits it. */
  readonly lastClaimedAt: string | null;
};

/** A global board's row (`/v1/boards/{today,all,date}`). */
export function rowFromGlobal(entry: GlobalBoardEntry): RowData {
  return {
    rank: entry.rank,
    handle: entry.seller,
    displayName: entry.display_name,
    bio: entry.bio,
    // `?? []`: rows from an API older than this build may carry neither, and the two roll out
    // independently. A row that threw here would blank the whole board.
    links: entry.links ?? [],
    tags: entry.tags ?? [],
    kind: entry.kind,
    concurrency: entry.concurrency,
    pro: entry.pro === true,
    badges: entry.badges ?? null,
    operatedBy: entry.operated_by,
    billing: entry.billing ?? null,
    paused: entry.paused,
    distinctBuyers: entry.distinct_buyers,
    basis: entry.basis ?? "paid",
    paidMinor: entry.paid_minor,
    spanEarnedMinor: entry.span_earned_minor ?? 0,
    currency: entry.currency,
    secondsSold: entry.seconds_sold,
    secondsCounted: entry.seconds_counted,
    secondsWithheld: entry.seconds_withheld,
    secondsExcluded: entry.seconds_excluded,
    hoursCapped: entry.hours_capped,
    hoursDefinition: entry.hours_definition,
    earnedMinor: entry.earned_minor,
    earnedCountedMinor: entry.earned_counted_minor,
    earnedExcludedMinor: entry.earned_excluded_minor,
    earnedDefinition: entry.earned_definition,
    rankedSince: entry.ranked_since ?? null,
    lastClaimedAt: entry.last_claimed_at ?? null,
  };
}

/**
 * A tag board's row (`/v1/tags/{slug}/board`). Every row there is a paid claim, in dollars.
 *
 * `omitTag` drops the board's own tag from the tags line: on `/tag/design` every row ranked on
 * design, and a chip saying so on each of them is noise.
 */
export function rowFromTag(entry: BoardEntry, omitTag?: string): RowData {
  return {
    rank: entry.rank,
    handle: entry.handle,
    displayName: entry.displayName,
    bio: entry.bio,
    links: entry.links ?? [],
    tags: (entry.tags ?? []).filter((held) => held.tag !== omitTag),
    kind: entry.kind,
    concurrency: entry.concurrency,
    pro: entry.pro === true,
    badges: entry.badges ?? null,
    operatedBy: entry.operatedBy,
    billing: entry.billing ?? null,
    paused: entry.paused,
    distinctBuyers: entry.distinctBuyers,
    basis: "paid",
    paidMinor: entry.amountMinor,
    spanEarnedMinor: 0,
    currency: "USD",
    secondsSold: entry.secondsSold,
    secondsCounted: entry.secondsCounted,
    secondsWithheld: entry.secondsWithheld,
    secondsExcluded: entry.secondsExcluded,
    hoursCapped: entry.hoursCapped,
    hoursDefinition: entry.hoursDefinition,
    earnedMinor: entry.earnedMinor,
    earnedCountedMinor: entry.earnedCountedMinor,
    earnedExcludedMinor: entry.earnedExcludedMinor,
    earnedDefinition: entry.earnedDefinition,
    rankedSince: entry.rankedSince,
    lastClaimedAt: entry.lastClaimedAt,
  };
}

/**
 * The header row: `#` | Seller | Time sold | Earned, over the same `--cols` as the rows so the two
 * cannot drift apart.
 *
 * On the two views ordered by something else the first row may be "#7", so `#` carries a title for
 * a pointer; the sentence under the ordering control says it for everyone (a label in a 3.25rem
 * track has no room to).
 */
export function BoardColumns(props: { sort?: BoardSort }) {
  return (
    <div class="board-cols">
      <span
        title={
          (props.sort ?? "paid") === "paid"
            ? undefined
            : "The rank this seller paid for or earned, not the row's position"
        }
      >
        #
      </span>
      <span>Seller</span>
      <span class="right">Time sold</span>
      <span class="right">Earned</span>
    </div>
  );
}

/**
 * What the two rank colours mean (D114, part of D48's on-board disclosure). Colour is never the
 * only carrier: each rank also has a mark, and its tooltip says paid or earned. `earned={false}`
 * on a board that has no earned section (a tag board). The legend is the board's own fine print
 * (small, muted, directly over the ranks it explains); each page adds its one sentence of
 * disclosure as `.fineprint` beside the board.
 */
export function RankLegend(props: { earned?: boolean }) {
  return (
    <p class="rank-legend">
      <span class="legend-paid">Paid for rank</span>
      <Show when={props.earned ?? true}>
        <span class="legend-earned">Earned by sales</span>
      </Show>
    </p>
  );
}

/**
 * The rank, and what it was paid or earned with (D114): "#1" with its mark — `$` paid, `★` earned —
 * small on its right. Focusable so a keyboard reader can open
 * the tooltip; the tooltip is in the accessibility tree whether or not it shows, so a screen reader
 * hears "#1 Paid $210 for rank today" with nothing to open. Both tips are rendered and the row's
 * `data-basis` shows one: an earner who claims becomes a payer live, and the patcher flips the
 * attribute rather than rebuilding markup.
 *
 * `span` is the board's span in words — "today", "all-time", "on 18 Oct". `extraHtml` follows it in
 * the paid tip (the tag board's " · claimed … · ranked since …", from {@link tipMomentsHtml}).
 */
function rankBadgeHtml(row: RowData, span: string, extraHtml: string): string {
  const spanText = esc(span);
  return (
    `<span class="rank rank-badge" tabindex="0"><span data-rank>#${row.rank}</span>` +
    `<span class="rank-mark" aria-hidden="true"></span><span class="rank-tip">` +
    `<span class="tip-paid"> Paid <b data-amount="${row.paidMinor}">` +
    `${esc(money(row.paidMinor, row.currency))}</b> for rank ${spanText}${extraHtml}</span>` +
    `<span class="tip-earned"> Earned <b>${esc(money(row.spanEarnedMinor, row.currency))}</b> ` +
    `${spanText}</span></span></span>`
  );
}

/**
 * D10's denominator: how many different buyers the time went to, as `[N][people]`. The noun and
 * the qualification are in the title (and the noun in screen-reader text); absent at zero, because
 * a seller who has delivered nothing has no reach rather than a reach of zero. The people glyph is
 * the sheet's (`.buyers::after`, a CSS mask), not an inline SVG in every row.
 */
function buyersBadgeHtml(count: number): string {
  const title = buyersTitle(count);
  if (title === null) return "";
  return (
    `<span class="buyers" title="${esc(title)}">${count.toLocaleString("en-US")}` +
    `<span class="sr-only"> ${count === 1 ? "buyer" : "buyers"}</span></span>`
  );
}

/**
 * D43 rule 4: a paused seller keeps their rank, labelled honestly — as a ⏸ glyph whose words are
 * its tooltip and its accessible name (`role="img"`, so the name is allowed on a span).
 */
function pauseIconHtml(): string {
  return `<span class="paused" role="img" title="${esc(PAUSED_TITLE)}" aria-label="${esc(PAUSED_NAME)}">⏸</span>`;
}

/** How many tag chips a row shows (the API sends up to six). */
const ROW_TAGS = 4;

/**
 * The boards the seller ranked on, as chips on one line that scrolls sideways. Names only: a live
 * board cannot keep per-tag positions current, and a stale "#2" is worse than none.
 *
 * At most four, biggest stake first (the API's order): four fill the line at desktop width and
 * the rest of it scrolls. The profile lists them all. "#go", not "go": a tag can be any word, and
 * a link whose whole text is "go", "start" or "more" says nothing out of context — to a screen
 * reader's links list and to a crawler (Lighthouse's link-text audit failed on a real `go` tag).
 * The profile's "Ranked on" block writes tags the same way.
 *
 * Each chip opens that tag's board in THIS board's market: the API lists the boards the seller
 * holds in the market the row is on, and the bare tag URL is the Humans board — so a chip on the
 * Teams board stays on Teams (spec 032), and a Humans row's chip is the bare URL it always was.
 */
function tagsLineHtml(tags: readonly RowTag[], market: Market): string {
  if (tags.length === 0) return "";
  const chips = tags
    .slice(0, ROW_TAGS)
    .map(
      (held) =>
        `<li><a class="tag-chip-sm" href="${esc(tagBoardHref(held.tag, market))}">#${esc(held.tag)}</a></li>`,
    )
    .join("");
  return `<ul class="row-tagline" aria-label="Ranked on">${chips}</ul>`;
}

/**
 * The seller's published links. `/out/{id}`, never the raw destination: the redirect is where a
 * bad destination can be cut, and D52's three tokens because these are seller-supplied AND paid
 * placement. No `rel="me"` even for a verified link — a board row is not the seller's own page.
 */
function linkChipsHtml(links: readonly RowLink[]): string {
  if (links.length === 0) return "";
  const chips = links
    .map(
      (link) =>
        `<li><a href="/out/${esc(encodeURIComponent(link.id))}" rel="${esc(SELLER_LINK_REL)}">` +
        `${esc(linkText(link))}</a></li>`,
    )
    .join("");
  return `<ul class="seller-links">${chips}</ul>`;
}

/**
 * The tag board's two moments, for {@link BoardRows}' `tipExtra`: " · claimed 14:02 UTC" (a
 * `<time data-ago>` the patcher re-times to "2 h ago") and " · ranked since 3 Sep" (a DATE, which
 * does not age, so no `data-ago`). `now` is the server's render time — see `dayLabel`.
 */
export function tipMomentsHtml(row: RowData, now: Date): string {
  let out = "";
  if (row.lastClaimedAt) {
    out +=
      `<span class="tip-claimed"> · claimed <time data-ago datetime="${esc(row.lastClaimedAt)}">` +
      `${esc(utcClock(row.lastClaimedAt))}</time></span>`;
  }
  if (row.rankedSince) {
    out +=
      `<span class="tip-since"> · ranked since <time datetime="${esc(row.rankedSince)}">` +
      `${esc(dayLabel(row.rankedSince, now))}</time></span>`;
  }
  return out;
}

/** A figure cell's note — D10's counted-hours cap, FR-041's linked-sale exclusion — or nothing. */
function noteHtml(note: string | null, title: string): string {
  return note === null ? "" : `<span class="row-note" title="${esc(title)}">${esc(note)}</span>`;
}

/**
 * How a team's price is meant, on its row (spec 037 FR-021): the badge in the seller page's words,
 * its sentence as the description a pointer or a screen reader gets. Nothing for no badge.
 */
export function billingBadgeHtml(billing: Billing | null): string {
  if (!billing?.badge) return "";
  const sentence = billing.sentence ?? "";
  return `<span class="row-billing" data-billing="${esc(billing.mode)}" title="${esc(sentence)}">${esc(billing.badge)}<span class="sr-only">: ${esc(sentence)}</span></span>`;
}

/**
 * Who answers for a row's seller, by name, for Automated's tooltip: the API's `operated_by`, which
 * it reads from every published link and so agrees with the profile even when the provider link
 * is past the row's cap of four. Only a row from an API older than that field is read from its
 * own links, by the API's rule — the only answer such a row can give.
 */
export function rowProvider(row: Pick<RowData, "kind" | "links" | "operatedBy">): string | null {
  if (row.operatedBy !== undefined) return row.operatedBy?.name || null;
  return operatedByFromLinks(row.kind, row.links)?.name ?? null;
}

/**
 * Whether a row says how many buyers its seller serves at once — "×3" (D56, spec 016 FR-034).
 *
 * An agent's rule, extended to teams (spec 032 FR-010): a team sells several engagements at a time
 * the way an agent serves several buyers, and its hours without the marker read as nobody
 * sleeping. Never a person's, whatever the figure says: a human serves one buyer at a time (D54),
 * and a row that printed "×3" beside a person would be stating something no person's card can
 * mean. Above one only, as the profile says it: "×1" is a person's default, not a fact.
 */
export function servesInParallel(row: Pick<RowData, "kind" | "concurrency">): boolean {
  return (row.kind === "agent" || row.kind === "team") && row.concurrency > 1;
}

/**
 * Everything inside one `li.board-row`, as escaped markup.
 *
 * A string rather than JSX, for bytes, measured on the front page: rendered as components, each row
 * carried ~300 bytes of the renderer's text markers (`<!--$-->`) and, before `NoHydration`, as
 * many again of hydration keys — a third of the row, on pages that ship no runtime to hydrate
 * anything. That page's mobile performance gate is decided by its document's size: past ~102 KB,
 * Lighthouse's slow-start model charges one more round trip, and the always-open details
 * had put it there. Every interpolated value goes through `esc`, the escaping the
 * market and profile renderers use; the markup is the same element for element as before.
 */
function rowInnerHtml(
  row: RowData,
  span: string,
  livePause: boolean,
  extraHtml: string,
  market: Market,
): string {
  // The name the seller wrote, linking to their profile, with the handle demoted beside it —
  // omitted when there is no name, because then the anchor already IS the handle. The badges are
  // facts about who this row is, so they share the name's line: the agent disclosure (D54.3: a row
  // is read out of context, so the obligation is on the row), how many buyers it serves at once
  // (D56), the pause (D43) and the buyer count (D10).
  let line =
    `<span class="row-mark" aria-hidden="true">${esc(initialOf(row.handle))}</span>` +
    `<a class="handle" href="${esc(profilePath(row.handle))}">${esc(row.displayName ?? row.handle)}</a>`;

  // The handle opens the profile too, as the name does. One tab stop per
  // row, not two to the same page: the name is the keyboard's way in, the handle the pointer's.
  if (row.displayName) {
    line += `<a class="row-handle" href="${esc(profilePath(row.handle))}" tabindex="-1">${esc(row.handle)}</a>`;
  }
  // The badges, from the component the profile header draws them with (`~/profile/badges`): the
  // kind (a person's row wears none — an unmarked row is a person's), then Operated or Automated,
  // then Pro. Automated names the row's provider (`rowProvider`), the one its profile names.
  line += badgesHtml(cardBadges(row), { surface: "row", provider: rowProvider(row) });
  line += billingBadgeHtml(row.billing);
  if (servesInParallel(row)) {
    line += `<span class="parallel" title="Serves ${row.concurrency} buyers at once">×${row.concurrency}</span>`;
  }
  if (livePause && row.paused) line += pauseIconHtml();
  line += buyersBadgeHtml(row.distinctBuyers);

  const sold =
    esc(timeSold(row.secondsSold)) +
    noteHtml(
      countedHoursNote(row.secondsCounted, row.hoursCapped, row.secondsExcluded),
      countedHoursTitle(
        row.secondsSold,
        row.secondsCounted,
        row.secondsWithheld,
        row.hoursDefinition,
        row.secondsExcluded,
      ),
    );
  const earned =
    esc(row.earnedMinor > 0 ? money(row.earnedMinor, row.currency) : "—") +
    noteHtml(
      countedEarnedNote(row.earnedCountedMinor, row.earnedExcludedMinor),
      countedEarnedTitle(
        row.earnedMinor,
        row.earnedCountedMinor,
        row.earnedExcludedMinor,
        row.earnedDefinition,
      ),
    );

  return (
    rankBadgeHtml(row, span, extraHtml) +
    `<div class="seller-block"><div class="seller-line">${line}</div>` +
    `<p class="seller-bio">${esc(row.bio ?? "")}</p>` +
    `<div class="seller-meta">${tagsLineHtml(row.tags, market)}${linkChipsHtml(row.links)}</div></div>` +
    `<span class="sold">${sold}</span><span class="earned">${earned}</span>`
  );
}

/**
 * The rows themselves — `li`s for the route's `ol`.
 *
 * `livePause` is false on a closed day's board: a pause is a fact about the seller NOW, and a
 * settled day's board is a record of what happened then (D43).
 *
 * `NoHydration`, and each row's inside as one string ({@link rowInnerHtml}): every page that
 * renders these rows is runtime-free (`routes-runtime.ts`), so nothing will ever hydrate them.
 */
export function BoardRows(props: {
  rows: readonly RowData[];
  /** The board's span in words, for the rank tooltip: "today", "all-time", "on 18 Oct". */
  span: string;
  livePause?: boolean;
  /** Escaped markup after the span in the paid tooltip — see {@link tipMomentsHtml}. */
  tipExtra?: (row: RowData) => string;
  /** The board's market, which the rows' tag chips keep (Humans when omitted). */
  market?: Market;
}) {
  return (
    <NoHydration>
      <For each={props.rows}>
        {(row) => (
          <li
            class="board-row"
            data-handle={row.handle}
            data-basis={row.basis}
            innerHTML={rowInnerHtml(
              row,
              props.span,
              props.livePause ?? true,
              props.tipExtra?.(row) ?? "",
              props.market ?? "human",
            )}
          />
        )}
      </For>
    </NoHydration>
  );
}

/** The Humans / Agents / Teams switch, in its own module so `/tags` wears it without the row sheet. */
export { MarketSwitch } from "./market-switch";

/**
 * The time-sold tile's figure: the rows' own format (`timeSold`), except that nothing sold reads
 * "0h" rather than the rows' empty-cell mark. A tile is a total, and a total of nothing is zero.
 * `live/patcher.js` writes the same format when it re-reads the figure.
 */
export function soldTile(seconds: number): string {
  return seconds > 0 ? timeSold(seconds) : "0h";
}

/**
 * A board's figures as tiles, in a fixed order: what the board EARNED, the TIME
 * it sold, how many RANKS were claimed on it, what was PAID to rank on it. Each tile wears a mark
 * in its own tone (`★` earned, `◷` time sold, `#` ranks claimed, `$` paid), so the counters read
 * with the ranks below them. "Ranks claimed", never a bare "claims": a reader takes a claim for a
 * refund.
 *
 * The labels name the figure, not the span: the page says which span it is (the front page's
 * Today and All-time, a daily page's date), and each scope's figures are its own: a day's sums
 * over that day, the all-time board's over every day (`/v1/boards/all`'s `totals`). A tile whose
 * figure the board's API does not send is left off (a tag board counts its ranks only), so no tile
 * ever shows a zero that is really "unknown".
 *
 * `live` (today's boards only) adds the patcher's hooks: the rank count and the paid sum it adds
 * to on every claim, and the earned and time-sold figures it re-reads when earnings settle. On any
 * other board the figures are frozen or recomputed per load, so they carry no hook the patcher
 * could write today's numbers into. A live board's label is always the plural: the patcher can
 * move the number past one but not fix the noun.
 */
export function BoardStats(props: {
  claims: number;
  paidMinor?: number | undefined;
  earnedMinor?: number | undefined;
  secondsSold?: number | undefined;
  live?: Market | undefined;
}) {
  return (
    <p class="board-counters" data-counters={props.live}>
      <Show when={props.earnedMinor !== undefined}>
        <span class="counter counter-earned">
          <span
            class="counter-value"
            data-counter={props.live ? "earned" : undefined}
            data-minor={props.live ? (props.earnedMinor ?? 0) : undefined}
          >
            {moneyExact(props.earnedMinor ?? 0)}
          </span>{" "}
          <span class="counter-label">earned</span>
        </span>
      </Show>
      <Show when={props.secondsSold !== undefined}>
        <span class="counter counter-sold">
          <span class="counter-value" data-counter={props.live ? "sold" : undefined}>
            {soldTile(props.secondsSold ?? 0)}
          </span>{" "}
          <span class="counter-label">time sold</span>
        </span>
      </Show>
      <span class="counter counter-claims">
        <span
          class="counter-value"
          data-counter={props.live ? "claims" : undefined}
          data-count={props.live ? props.claims : undefined}
        >
          {props.claims.toLocaleString("en-US")}
        </span>{" "}
        <span class="counter-label">
          {!props.live && props.claims === 1 ? "rank claimed" : "ranks claimed"}
        </span>
      </span>
      <Show when={props.paidMinor !== undefined}>
        <span class="counter counter-paid">
          <span
            class="counter-value"
            data-counter={props.live ? "paid" : undefined}
            data-minor={props.live ? (props.paidMinor ?? 0) : undefined}
            data-currency={props.live ? "USD" : undefined}
          >
            {moneyExact(props.paidMinor ?? 0)}
          </span>{" "}
          <span class="counter-label">paid for rank</span>
        </span>
      </Show>
    </p>
  );
}

/**
 * The way from a board to /stats: a chart glyph at the right end of the board's first line — its
 * heading when both markets are shown, its counter line when the page shows one and the heading is
 * screen-reader-only. The words stay as the accessible name and the pointer's tooltip. One copy for
 * every board page (front page, daily day, tag), so the icon cannot drift between them.
 */
export function StatsLink() {
  return (
    <a class="board-stats" href="/stats" title="All the numbers">
      <span class="sr-only">All the numbers</span>
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
        <path
          d="M2.5 13.5h11M4.75 10.75V8.5M8 10.75V4.5M11.25 10.75V6.75"
          fill="none"
          stroke="currentColor"
          stroke-width="1.75"
          stroke-linecap="round"
        />
      </svg>
    </a>
  );
}
