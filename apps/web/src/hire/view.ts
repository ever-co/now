// SPDX-License-Identifier: Apache-2.0
/**
 * Everyone for hire (spec 050): `now.ever.co/hire`, and the home page's first few of them.
 *
 * The boards rank who paid or earned a place today; this list is the market's sellers, whoever owns
 * them, in an order nobody can buy (D130). A row is the provider page's own (`~/provider/view`), so
 * a seller looks the same wherever it is listed.
 *
 * Pure renderers and pure functions of the address: the route embeds the string, nothing hydrates
 * it, and `live/hire.js` writes a changed price into it.
 */

import { type Market, marketFrom } from "../board-format";
import { esc } from "../market/view";
import { parseKind, type SellerKind } from "../profile/kind";
import {
  countOfKind,
  KINDS,
  type PerKind,
  type ProviderSeller,
  providerSummary,
  renderSellerBlock,
  utcMinute,
} from "../provider/view";

/** `GET /v1/sellers`. */
export type SellerList = {
  /** How many of each kind there are in all; `null` for a kind the read did not ask about. */
  readonly counts: PerKind<number | null>;
  readonly sellers: readonly ProviderSeller[];
  readonly per_kind: number;
  /** Per kind with more, the cursor that continues it. */
  readonly next: PerKind<string | null>;
};

/** How many of each kind the page shows before anybody picks one: 30 rows is one live stream. */
export const OVERVIEW_ROWS = 10;
/** How many a page of one kind shows, and so how many topics it follows (the stream takes 32). */
export const KIND_ROWS = 30;
/** How many the home page shows under its board. */
export const HOME_ROWS = 5;

/** What an address of `/hire` asks for: one kind, from where; or all three. */
export type HireView = { readonly kind: SellerKind | null; readonly after: string | null };

const MARKET_WORD: Readonly<Record<SellerKind, string>> = {
  human: "humans",
  agent: "agents",
  team: "teams",
};

/** A cursor as the API writes one. Anything else is a mistyped address, and reads as none. */
const CURSOR = /^(?:selling|paused)\.[a-z][a-z0-9-]{2,29}$/;

function firstOf(value: string | string[] | undefined): string {
  const text = Array.isArray(value) ? value[0] : value;
  return text ?? "";
}

/** The view an address names. A `market` this page does not know is all three, never an error. */
export function hireViewFrom(query: Record<string, string | string[] | undefined>): HireView {
  const market = firstOf(query.market);
  const known = marketFrom(market);
  const isNamed = known !== "human" || market === "human" || market === "humans";
  if (!isNamed) return { kind: null, after: null };
  const after = firstOf(query.after);
  return { kind: known, after: CURSOR.test(after) ? after : null };
}

/** The address of a view. */
export function hireHref(kind: Market | null, after: string | null = null): string {
  if (kind === null) return "/hire";
  const base = `/hire?market=${MARKET_WORD[kind]}`;
  return after === null ? base : `${base}&after=${encodeURIComponent(after)}`;
}

/** The page's one `h1`, which is also what its title opens with. */
export function hireHeading(kind: SellerKind | null): string {
  if (kind === null) return "Everyone for hire";
  const heading = KINDS.find((known) => known.kind === kind)?.heading ?? "";
  return `${heading} for hire`;
}

/** "7 humans, 25 agents and 5 teams, hired by the hour.", or `""` when no count was read. */
export function hireSummary(list: SellerList): string {
  const counts = {
    human: list.counts.human ?? 0,
    agent: list.counts.agent ?? 0,
    team: list.counts.team ?? 0,
  };
  const summary = providerSummary({ counts });
  return summary === "" ? "" : `${summary}, hired by the hour.`;
}

/** The stream's topics for the rows on the page, as `/rt/sse?topics=` takes them. */
export function hireTopics(list: SellerList): string {
  return list.sellers.map((seller) => `seller/${seller.handle}`).join(",");
}

const link = (href: string, text: string) => `<a href="${esc(href)}">${esc(text)}</a>`;

/** The line under a kind's rows: to all of it, to its next page, or back to its first. */
function moreOf(kind: SellerKind, view: HireView, total: number, list: SellerList): string {
  const next = list.next[kind];
  if (view.kind === null) {
    return next === null ? "" : link(hireHref(kind), `See all ${countOfKind(total, kind)}`);
  }
  const links = [
    view.after === null ? "" : link(hireHref(kind), "Back to the first"),
    next === null ? "" : link(hireHref(kind, next), `More ${MARKET_WORD[kind]}`),
  ];
  return links.filter((part) => part !== "").join(" · ");
}

function nobody(view: HireView): string {
  if (view.kind === null) {
    return `<p class="hire-none" data-hire-none>Nobody is for hire yet. ${link("/sell", "Sell your time")}</p>`;
  }
  const words = MARKET_WORD[view.kind];
  if (view.after !== null) {
    return `<p class="hire-none" data-hire-none>No more ${words} in this list. ${link(hireHref(view.kind), "Back to the first")}</p>`;
  }
  return `<p class="hire-none" data-hire-none>No ${words} for hire yet. ${link("/hire", "See everyone")}</p>`;
}

/** The list: a block per kind that has anybody, or the words for nobody. */
export function renderHire(list: SellerList, view: HireView): string {
  if (list.sellers.length === 0) return nobody(view);
  return KINDS.map(({ kind, heading }) => {
    const sellers = list.sellers.filter((seller) => parseKind(seller.kind) === kind);
    const total = Math.max(list.counts[kind] ?? 0, sellers.length);
    return renderSellerBlock({
      kind,
      heading,
      sellers,
      total,
      more: moreOf(kind, view, total, list),
    });
  })
    .filter((block) => block !== "")
    .join("\n");
}

/**
 * The home page's block: the first few of the market its board shows, or `""` when there are none.
 *
 * Not live, because the board's script has no room for it (OP-050-1), so it says when its rates
 * were read, as a provider's page does.
 */
export function renderHomeHire(list: SellerList, market: Market, now: Date): string {
  const sellers = list.sellers.filter((seller) => parseKind(seller.kind) === market);
  const total = Math.max(list.counts[market] ?? 0, sellers.length);
  const all =
    list.next[market] === null
      ? link("/hire", "See everyone for hire")
      : link(hireHref(market), `See all ${countOfKind(total, market)}`);
  return renderSellerBlock({
    kind: market,
    heading: hireHeading(market),
    sellers,
    total,
    more: `${all} · Rates as of ${esc(utcMinute(now))}`,
  });
}
