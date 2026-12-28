// SPDX-License-Identifier: Apache-2.0
/**
 * Board filters on the web (spec 036, phase B): the `~/board-filter` door onto the one reading in
 * `../board-filter.mjs`, and what the pages build on it — which board offers which facet, the
 * links that keep a filter, what a filtered request sends the API, and the sentences a filtered
 * board says.
 *
 * Client-safe, like `board-format.ts`: the board routes import it statically for the filter bar
 * and for every link that keeps a filter, and `~/server/*` imports it for the read. It never
 * fetches.
 *
 * The reading itself — the vocabularies, the trim, the host normaliser, the canonical query — is
 * NOT here: `serve.mjs` answers a non-canonical filtered request `308` before the app renders, and
 * it must read the filter with the very function the app reads it with (see the `.mjs` header).
 *
 * Where this side and the API could disagree, the API decides. A query this side refuses is sent
 * as the reader typed it and the page says the API's sentence; one it accepts that the API refuses
 * says the API's sentence too. The web never writes a refusal of its own for a board that reads
 * filters, and never falls back to the unfiltered board in silence.
 */

import { getRequestEvent } from "solid-js/web";

import {
  type BoardFilter,
  canonicalFilter,
  type Facet,
  filterPairs,
  isFacet,
  parseFilter,
  trim,
} from "../board-filter.mjs";

export type { BoardFilter, Facet } from "../board-filter.mjs";
export {
  BILLING,
  canonicalFilter,
  canonicalSearch,
  FACETS,
  filterPairs,
  filterRedirect,
  isBidiHost,
  isFacet,
  linkHost,
  MAX_OPERATOR_HOST,
  MAX_OPERATOR_TEXT,
  MAX_RAW_TOKEN,
  MAX_TOKEN,
  operatorHost,
  parseFilter,
  RATE,
  RUN,
  STARTS,
} from "../board-filter.mjs";

/** What a filtered board searched (FR-010): the bound, the rows inside it, the rows that matched. */
export type Population = {
  readonly bound: number;
  readonly searched: number;
  readonly matched: number;
};

/** Whether no facet is set: the unfiltered board. */
export function isUnfiltered(filter: BoardFilter): boolean {
  return filterPairs(filter).length === 0;
}

/**
 * A board URL with a filter on it. The facets come LAST in a canonical board URL, after the
 * board's own coordinates (market, scope, sort, pages), so every href builder a board already has
 * stays the one it was and this appends.
 */
export function withFilter(href: string, filter: BoardFilter): string {
  const query = canonicalFilter(filter);
  if (query === "") return href;
  return `${href}${href.includes("?") ? "&" : "?"}${query}`;
}

/** The boards a filter can be on. The web's `Market` is a subset until the Teams board lands. */
export type FilterMarket = "human" | "agent" | "team";

/**
 * Which facets each board offers (FR-003, OP-036-1). How an agent or a team is run, and who runs
 * it, are not facts about a person, so the people's board has neither; `billing` is on no board
 * until a team can choose how it bills (spec 037). The bar offers exactly these, and the API refuses
 * the rest with a sentence.
 */
export const OFFERED: Readonly<Record<FilterMarket, readonly Facet[]>> = {
  human: ["rate", "starts"],
  agent: ["operated_by", "rate", "run", "starts"],
  team: ["operated_by", "rate", "run", "starts"],
};

/** The part of `filter` a board offers: what a link to that board keeps. */
export function offeredOn(market: FilterMarket, filter: BoardFilter): BoardFilter {
  return Object.fromEntries(
    filterPairs(filter).filter(([facet]) => OFFERED[market].includes(facet)),
  );
}

/** How long a refused value may be, in UTF-8 bytes, to be sent exactly as it was typed. */
const SENT_AS_TYPED = 512;

/** How many code points of a longer one are sent: past every bound the API holds a value to. */
const SENT_CUT = 320;

const bytes = (text: string) => new TextEncoder().encode(text).length;

/**
 * A value this side refused, as the API is sent it: exactly as typed when it is short, so the API
 * meets the very value; otherwise cut, but only in a way that keeps it refused. A closed value is
 * cut raw — 320 code points are past its 64-byte raw bound whatever they are. A host is trimmed
 * first (the API trims it before its bound), and only a trimmed host past this bound is cut and
 * closed with a `!`, so the cut can neither fall under the 300-byte bound nor end in a space the
 * API would trim back into a name. No sentence quotes a value, so the one the API answers is the
 * one the value as typed would have had.
 */
function sentAsTyped(name: string, value: string): string {
  if (bytes(value) <= SENT_AS_TYPED) return value;
  if (name !== "operated_by") return [...value].slice(0, SENT_CUT).join("");
  const text = trim(value);
  return bytes(text) <= SENT_AS_TYPED ? text : `${[...text].slice(0, SENT_CUT).join("")}!`;
}

/** What a board request asked for by way of a filter. */
export type FilterAsk = {
  /** Whether the query names a facet at all, even an empty one: the page is a filtered view. */
  readonly present: boolean;
  /** The canonical filter; `null` when this side's reading refused the query. */
  readonly filter: BoardFilter | null;
  /** The first value typed for each facet, as typed — what the bar shows back when refused. */
  readonly typed: Readonly<Partial<Record<Facet, string>>>;
  /**
   * The facet pairs the API is asked with: the canonical set; or, when refused, the facets the
   * reader typed up to and including the refused one, so the API meets the same refusal first.
   */
  readonly send: readonly (readonly [string, string])[];
};

/**
 * The filter a request's query names (`location.search`, `?` and all).
 *
 * A refused query is sent to the API rather than answered here, so the sentence the reader sees
 * is the API's — each value as typed, or cut where it is too long to send ({@link sentAsTyped}),
 * which bounds the URL the web builds however long the value was.
 */
export function askFilter(search: string): FilterAsk {
  const pairs = [...new URLSearchParams(search)];
  const typed: Partial<Record<Facet, string>> = {};
  for (const [name, value] of pairs) {
    if (isFacet(name) && typed[name] === undefined) typed[name] = value;
  }
  const present = pairs.some(([name]) => isFacet(name));
  const read = parseFilter(pairs);
  if (read.ok) return { present, filter: read.filter, typed, send: filterPairs(read.filter) };
  const send = pairs
    .slice(0, read.at + 1)
    .filter(([name]) => isFacet(name))
    .map(([name, value]): [string, string] => [name, sentAsTyped(name, value)]);
  return { present, filter: null, typed, send };
}

/**
 * The refusal a board that reads no filter gives — the all-time board here; the day archive reads
 * none either (OP-036-3) — `board_filter::refuse_any`, word for word. The web never sends such a
 * board a filter, and never drops one in silence: it says the sentence the API would. `null` when
 * no facet has a value, since an empty one is no filter, as everywhere.
 */
export function unfilteredBoardRefusal(search: string): string | null {
  for (const [name, value] of new URLSearchParams(search)) {
    if (isFacet(name) && trim(value) !== "") {
      return [
        "filters are offered on today's board and tag boards only, and `",
        name,
        "` was given here",
      ].join("");
    }
  }
  return null;
}

/**
 * A board request's filter coordinate: its facet parameters exactly as the URL spells them, in
 * their order, and nothing else (`""` for none). It is what a board loader is keyed and sent by —
 * spec 016 FR-061's "normalized filter" beside the market, span, ordering and page — so a board's
 * other spellings (`?market=team` and `?market=teams`, an unknown parameter) stay one cache entry,
 * while two filters never share one. Every filtered read has already been answered `308` unless
 * its facets were canonical, so on a read this IS the canonical filter string.
 */
export function filterKey(search: string): string {
  return search
    .replace(/^[?]/, "")
    .split("&")
    .filter((segment) => {
      if (segment === "") return false;
      const [name] = [...new URLSearchParams(segment)][0] ?? [""];
      return isFacet(name);
    })
    .join("&");
}

/**
 * The request being answered, as a URL — or `null` outside one. A board loader decides FR-002's
 * redirect from it rather than from an argument, so what it redirects to is always built from the
 * page's own address (`canonicalSearch` keeps everything but the filter as it arrived).
 */
export function requestUrl(): URL | null {
  const event = getRequestEvent();
  if (!event) return null;
  try {
    return new URL(event.request.url);
  } catch {
    return null;
  }
}

/** The request's query string, `?` and all — `""` outside a request. */
export function requestSearch(): string {
  return requestUrl()?.search ?? "";
}

/** The pairs as the tail of an API query string: `&name=value…`, each part encoded. */
export function filterQuery(pairs: readonly (readonly [string, string])[]): string {
  return pairs
    .map(([name, value]) => `&${encodeURIComponent(name)}=${encodeURIComponent(value)}`)
    .join("");
}

/** The API refused a board's filter (`422`): the sentence the page shows in the board's place. */
export class FilterRefused extends Error {
  readonly sentence: string;

  constructor(sentence: string) {
    super(sentence);
    this.name = "FilterRefused";
    this.sentence = sentence;
  }
}

/** A loader's answer when the filter was refused, in place of a board. */
export type Refused = { readonly refused: string };

/** The market's word in a sentence: "No team on this board matches these filters." */
const NOUN: Readonly<Record<FilterMarket, string>> = {
  human: "human",
  agent: "agent",
  team: "team",
};

/** `1,000`. */
const figure = (n: number) => n.toLocaleString("en-US");

/** FR-037's disclosure, said whenever the search stopped at the bound rather than at the board's end. */
function boundNote(population: Population): string {
  return population.searched >= population.bound
    ? ` The filter looked at the top ${figure(population.bound)} by paid rank.`
    : "";
}

/**
 * How much of the board a filtered view is (FR-010, US 1.1): "3 of 12 teams on this board match."
 *
 * `total` is the whole board's size when the page knows it (a tag board's claims). When the search
 * stopped at the bound the sentence says so, and says the whole board's size only if it has it —
 * never the bound in its place, which would call a board of 1,200 a board of 1,000.
 */
export function populationSentence(
  market: FilterMarket,
  population: Population,
  total?: number,
): string {
  const noun = NOUN[market];
  const verb = population.matched === 1 ? "matches" : "match";
  const bounded = population.searched >= population.bound;
  const of = bounded ? total : population.searched;
  const count =
    of === undefined || of < population.searched
      ? `${figure(population.matched)} ${population.matched === 1 ? noun : `${noun}s`}`
      : `${figure(population.matched)} of ${figure(of)} ${of === 1 ? noun : `${noun}s`}`;
  return `${count} on this board ${verb}.${boundNote(population)}`;
}

/** The empty filtered board (US 1.3): a sentence, never a blank and never a 404. */
export function noMatchSentence(market: FilterMarket, population?: Population): string {
  return `No ${NOUN[market]} on this board matches these filters.${population ? boundNote(population) : ""}`;
}
