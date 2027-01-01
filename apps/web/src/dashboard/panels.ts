// SPDX-License-Identifier: Apache-2.0
/**
 * What a dashboard panel is a PAGE of, said in words the person whose rows they are can read.
 *
 * # Why a page says it is a page
 *
 * Sales, Purchases and Bids are capped at fifty rows by `crates/api/src/my.rs::PANEL_LIMIT`. A
 * capped panel that says nothing about it shows a seller with a hundred and thirty-seven sales
 * fifty rows and no way to learn from the page that eighty-seven are missing. That is their own
 * money history: not a missing feature but a wrong number, shown to the one person who can tell it
 * is wrong and cannot prove it from the page.
 *
 * `my.rs::board_hours_of` carries a note about the same hazard — it refuses to derive the seller's
 * counted hours from the sales panel *because the panel is capped*.
 *
 * # Why the total, and not just "there are more"
 *
 * "There are more" and "there are 137" are different sentences, and only the second lets a reader
 * tell a page that is nearly their whole history from one showing a third of it. A seller deciding
 * whether the dashboard is worth trusting for their own accounting needs the second.
 *
 * # The sentence stops at the count, because there is now a control beside it
 *
 * It does not end "Older sales are not reachable from this page yet": `next` and
 * {@link panelHref} carry a reader to the page after this one. Prose that describes a
 * limitation the product does not have is worse than no prose — a reader believes it
 * and stops looking for the link that is right there.
 */

/** One panel's paging facts, exactly as `/v1/my/overview` sends them under `panels`. */
export type PanelPage = {
  /** Rows in this payload. */
  readonly shown: number;
  /** Rows there are in total. Never below `shown` — the API clamps it, because a count and a
   * page are two reads and a row can vanish between them. */
  readonly total: number;
  /** The server's cap, sent so no client holds a second copy of it. */
  readonly limit: number;
  /** Whether rows were withheld. Derived server-side for the same reason. */
  readonly truncated: boolean;
  /**
   * Where to resume for the page AFTER this one, or `null` at the end of the history.
   *
   * 🛑 Not the same fact as {@link PanelPage.truncated}, and they disagree on the last page of a
   * long history: 137 sales, the third page showing 37, `truncated` still true because this page
   * is not the whole story, `next` rightly absent because there is nothing after it. A surface
   * that derived one from the other would offer a link to an empty page exactly there.
   */
  readonly next: string | null;
};

/** The cursor to resume each panel at, as `overview()` takes them. */
export type PanelCursors = {
  readonly sales?: string | undefined;
  readonly purchases?: string | undefined;
  readonly bids?: string | undefined;
};

/** The three panels that page, named once so a caller cannot invent a fourth. */
export const PANEL_NAMES = ["sales", "purchases", "bids"] as const;

/** One of the three. */
export type PanelName = (typeof PANEL_NAMES)[number];

/**
 * The dashboard URL that shows one panel resumed at `cursor` — or its newest page when `null`.
 *
 * The view is carried too, because the dashboard shows one panel at a time: a link that moved the
 * cursor and dropped the view would send a seller back to the overview, having paged something
 * they can no longer see.
 */
export function panelHref(view: PanelName, cursor: string | null): string {
  const params = new URLSearchParams({ view });
  if (cursor) params.set(`${view}_before`, cursor);
  return `?${params}`;
}

/** The Sales view with its trial requests resumed at `before`, or at the newest when `null`. */
export function trialRequestsHref(before: string | null): string {
  const params = new URLSearchParams({ view: "sales" });
  if (before) params.set("trials_before", before);
  return `?${params}#trial-requests`;
}

/**
 * The sentence a panel puts under its heading, or `null` when there is nothing to say.
 *
 * `null` on a complete panel deliberately: a page showing everything should say nothing, because a
 * note on every panel is a note nobody reads, and this one has to be noticed exactly when it is
 * true. `null` for a missing `panels` object too — an older payload, or a build that predates the
 * field — since inventing "showing all of them" from a field that is not there would be the same
 * false completeness this module exists to end.
 *
 * @param panel the panel's paging facts, or `null`/`undefined` when the payload carries none
 * @param noun what one row is, singular — "sale", "purchase", "bid"
 */
export function panelNote(panel: PanelPage | null | undefined, noun: string): string | null {
  // One condition for two different silences, deliberately: a complete panel and a payload with no
  // panel facts at all both say nothing, because inventing "showing all of them" from a field that
  // is not there is the same false completeness as the cap's original silence.
  if (!panel?.truncated) return null;
  return `Showing ${panel.shown} of your ${panel.total} ${noun}s.`;
}
