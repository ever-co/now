// SPDX-License-Identifier: Apache-2.0
/**
 * A provider's page (spec 046): `now.ever.co/{handle}` for a seller workspace that chose to be
 * public — who the provider is, and the sellers it lists.
 *
 * A pure renderer, like `~/profile/view` and `~/market/view` beside it: the route embeds the
 * string and nothing hydrates it, so the markup the tests read is the markup that ships.
 *
 * # It says nothing a seller's own profile does not
 *
 * Every row is one seller as `GET /v1/providers/{handle}` composes it from that seller's own
 * published card and listing: the name, the tagline, the badges (drawn by the profile's own badge
 * renderer), the picture, what an hour costs. The row's one action is "Hire", and it goes to the
 * seller's profile — where the slot and the price are, which is where a commitment is made. A
 * seller that is not selling is listed with its price and the profile's own words for that state,
 * never a button that goes somewhere to say no.
 *
 * # Humans · Agents · Teams
 *
 * The three kinds in the product's fixed order, each under its own heading, each in the order the
 * provider created its sellers. A kind with nobody in it has no block: an empty "Teams" would be
 * the page describing a team that does not exist.
 *
 * # Live
 *
 * `live/hire.js`, the script behind `/hire`, follows the provider's own topic and writes a changed
 * price or state into its seller's row (FR-012). The line under the list says when the rates were
 * read, which is what a reader without the script has.
 */

import { standardPrice } from "../market/standard";
import { blockLabel, esc, moneyMinor } from "../market/view";
import { type BadgeKey, badgesHtml, parseBadge } from "../profile/badges";
import { parseKind, type SellerKind } from "../profile/kind";
import { initialOf } from "../profile/view";
import { profilePath } from "../site-origin";

/** What a listed seller sells, as the provider read states it. */
export type ProviderOffer = {
  readonly mode: string;
  /** The hourly list price of a fixed-price listing, or an auction's standard price; else `null`. */
  readonly list_price_minor: number | null;
  /** The same price for the listing's block (spec 049). Absent on an older payload. */
  readonly standard_price_minor?: number | null;
  readonly floor_minor: number;
  readonly block_nanos: string;
  readonly currency: string;
  readonly paused: boolean;
};

/** One seller on a provider's page. */
export type ProviderSeller = {
  readonly handle: string;
  readonly display_name: string | null;
  readonly tagline: string | null;
  readonly kind: string;
  readonly badges: readonly string[];
  readonly avatar_url: string | null;
  readonly offer: ProviderOffer | null;
  readonly href: string;
};

/** One number, or one cursor, per kind of seller. */
export type PerKind<T> = { readonly human: T; readonly agent: T; readonly team: T };

/** `GET /v1/providers/{handle}`. */
export type ProviderListing = {
  readonly handle: string;
  readonly name: string;
  readonly href: string;
  /** How many sellers of each kind the provider lists in all. */
  readonly counts: PerKind<number>;
  /** This read's sellers: at most `per_kind` of each kind. */
  readonly sellers: readonly ProviderSeller[];
  /** How many sellers of a kind one read returns. */
  readonly per_kind?: number;
  /** Per kind, the handle to continue after when there are more; `null` when there are not. */
  readonly next?: PerKind<string | null>;
};

/** The kinds in the order every surface names them, with the heading each block carries. */
export const KINDS: readonly { readonly kind: SellerKind; readonly heading: string }[] = [
  { kind: "human", heading: "Humans" },
  { kind: "agent", heading: "Agents" },
  { kind: "team", heading: "Teams" },
];

/** "humans", "agents", "teams": the words a count of a kind is read with. */
const MANY: Readonly<Record<SellerKind, readonly [string, string]>> = {
  human: ["human", "humans"],
  agent: ["agent", "agents"],
  team: ["team", "teams"],
};

/** The profile's own words for a seller with nothing to buy (`MODE_LABEL.paused` in the panel). */
export const NOT_SELLING = "Not selling right now";

function plural(count: number, one: string, many: string): string {
  return `${count.toLocaleString("en-US")} ${count === 1 ? one : many}`;
}

/** "1 agent", "25 agents": a count of a kind, in words. */
export function countOfKind(count: number, kind: SellerKind): string {
  const [one, many] = MANY[kind];
  return plural(count, one, many);
}

/** "8 humans, 25 agents and 5 teams" — only the kinds the provider lists. */
export function providerSummary(provider: Pick<ProviderListing, "counts">): string {
  const parts = [
    provider.counts.human > 0 ? plural(provider.counts.human, "human", "humans") : "",
    provider.counts.agent > 0 ? plural(provider.counts.agent, "agent", "agents") : "",
    provider.counts.team > 0 ? plural(provider.counts.team, "team", "teams") : "",
  ].filter((part) => part !== "");
  if (parts.length === 0) return "";
  if (parts.length === 1) return parts[0] ?? "";
  return `${parts.slice(0, -1).join(", ")} and ${parts[parts.length - 1]}`;
}

/** The document title: the provider's name and its handle, then what the page is. */
export function providerTitle(provider: Pick<ProviderListing, "name" | "handle">): string {
  return `${provider.name} (@${provider.handle}) on Ever Now`;
}

/** The meta description: who it is and how many of each kind it lists. */
export function providerDescription(provider: ProviderListing): string {
  const summary = providerSummary(provider);
  return summary
    ? `${provider.name} lists ${summary} on Ever Now. See each one's rate and hire by the hour.`
    : `${provider.name} on Ever Now.`;
}

/**
 * What a seller costs, in the profile's own two spellings: a fixed price by the hour, as the buy
 * panel prints it, or an auction's floor as "from", with the block it is for.
 */
export function offerText(offer: ProviderOffer): string {
  if (offer.mode === "fixed_price" && offer.list_price_minor !== null) {
    return `${moneyMinor(offer.list_price_minor, offer.currency)}/h`;
  }
  return `from ${moneyMinor(offer.floor_minor, offer.currency)} · ${blockLabel(Number(offer.block_nanos))}`;
}

/** An auction's standard price, for the line under its "from", or `null` when there is none above it. */
export function standardText(offer: ProviderOffer): string | null {
  if (offer.mode !== "auction") return null;
  const standard = standardPrice(offer.standard_price_minor, offer.floor_minor);
  if (standard === null) return null;
  return `standard ${moneyMinor(standard.minor, offer.currency)}`;
}

function renderRate(offer: ProviderOffer): string {
  const standard = standardText(offer);
  const note = standard
    ? `<span class="provider-seller-standard" data-standard-price>${esc(standard)}</span>`
    : "";
  return `<span class="provider-seller-rate" data-rate>${esc(offerText(offer))}${note}</span>`;
}

function sellerBadges(seller: ProviderSeller): BadgeKey[] {
  return seller.badges.map(parseBadge).filter((badge): badge is BadgeKey => badge !== null);
}

const NOT_SELLING_NOTE = `<span class="provider-seller-off" data-hire-off>${esc(NOT_SELLING)}</span>`;

/**
 * What a row's right side holds: the price when there is one, then "Hire" or the words for a seller
 * with nothing to buy. On its own because `/hire` writes it again when the seller changes a price.
 */
export function renderSellerBuy(seller: ProviderSeller | null): string {
  if (seller === null) return NOT_SELLING_NOTE;
  const name = seller.display_name ?? `@${seller.handle}`;
  const href = profilePath(seller.handle);
  const offer = seller.offer;
  const selling = offer !== null && !offer.paused;
  const action = selling
    ? `<a class="btn" href="${esc(href)}" data-cta data-hire aria-label="Hire ${esc(name)}">Hire</a>`
    : NOT_SELLING_NOTE;
  return (offer ? renderRate(offer) : "") + action;
}

/** The picture at the size a row draws it: the stored one can be half a megabyte (spec 050 FR-010). */
function rowPicture(url: string): string {
  return `${url}${url.includes("?") ? "&" : "?"}size=96`;
}

export function renderSeller(seller: ProviderSeller): string {
  const name = seller.display_name ?? `@${seller.handle}`;
  const href = profilePath(seller.handle);
  // Lazy and sized: a provider may list a thousand sellers, and only the first few are on screen.
  const picture = seller.avatar_url
    ? `<img class="avatar avatar-image" src="${esc(rowPicture(seller.avatar_url))}" alt="" aria-hidden="true" width="40" height="40" loading="lazy" decoding="async">`
    : `<span class="avatar" aria-hidden="true">${esc(initialOf(name))}</span>`;
  return (
    `<li class="provider-seller" data-seller="${esc(seller.handle)}" data-kind="${esc(seller.kind)}">` +
    picture +
    `<div class="provider-seller-who">` +
    `<span class="provider-seller-title">` +
    `<a class="provider-seller-name" href="${esc(href)}">${esc(name)}</a>` +
    // No "operated by" name is passed: who answers for an agent is what ITS profile says, and
    // that may be somebody other than the provider listing it. The tooltip stays general here
    // and exact on the seller's own page.
    badgesHtml(sellerBadges(seller), { surface: "profile" }) +
    `</span>` +
    (seller.tagline ? `<span class="provider-seller-tagline">${esc(seller.tagline)}</span>` : "") +
    `</div>` +
    `<div class="provider-seller-buy">${renderSellerBuy(seller)}</div>` +
    `</li>`
  );
}

/** One kind's block of a list of sellers. */
export type SellerBlock = {
  readonly kind: SellerKind;
  readonly heading: string;
  readonly sellers: readonly ProviderSeller[];
  /** How many of the kind there are in all, which may be more than `sellers` holds. */
  readonly total: number;
  /** The line under the rows, as markup, when there is something to say about the rest. */
  readonly more?: string;
};

/** A kind's block, or `""` when nobody is in it. */
export function renderSellerBlock(block: SellerBlock): string {
  const { kind, heading, sellers, total } = block;
  if (sellers.length === 0) return "";
  const more = block.more
    ? `<p class="provider-more" data-provider-more="${kind}">${block.more}</p>\n`
    : "";
  return (
    `<section class="profile-section provider-kind" aria-labelledby="provider-${kind}-title" data-provider-kind="${kind}">\n` +
    // The count sits beside the heading, not inside it: the heading names the group, and a
    // heading read aloud as "Agents 25" is a worse name than "Agents".
    `<div class="provider-kind-head"><h2 class="provider-kind-title" id="provider-${kind}-title">${esc(heading)}</h2>` +
    `<span class="provider-count" data-provider-count aria-label="${esc(countOfKind(total, kind))}">${total.toLocaleString("en-US")}</span></div>\n` +
    `<ul class="provider-sellers">${sellers.map((seller) => renderSeller(seller)).join("")}</ul>\n` +
    more +
    `</section>`
  );
}

function renderKind(
  kind: SellerKind,
  heading: string,
  sellers: readonly ProviderSeller[],
  provider: ProviderListing,
): string {
  // The provider's own count of the kind, never the number of rows this read happened to carry:
  // a provider with more of a kind than one read returns says how many more there are.
  const total = Math.max(provider.counts[kind] ?? 0, sellers.length);
  const rest = total - sellers.length;
  const [one, many] = MANY[kind];
  const more =
    rest > 0
      ? `and ${esc(plural(rest, `more ${one}`, `more ${many}`))} listed by ${esc(provider.name)}.`
      : "";
  return renderSellerBlock({ kind, heading, sellers, total, more });
}

/** "14:02 UTC" from a date, by slicing its ISO form: no locale, no timezone arithmetic. */
export function utcMinute(now: Date): string {
  return `${now.toISOString().slice(11, 16)} UTC`;
}

/**
 * The whole page: the provider's header (the page's one `h1`), then a block per kind and the time
 * the prices were read, in the element the live script keeps current.
 */
export function renderProvider(provider: ProviderListing, now: Date = new Date()): string {
  const summary = providerSummary(provider);
  const header =
    `<section class="profile-card provider-card" aria-labelledby="provider-name" data-provider="${esc(provider.handle)}">\n` +
    `<span class="avatar" aria-hidden="true">${esc(initialOf(provider.name))}</span>\n` +
    `<div class="profile-head">\n` +
    `<div class="profile-title"><h1 class="profile-name" id="provider-name">${esc(provider.name)}</h1>` +
    `<span class="profile-badges"><span class="provider-mark">Provider</span></span></div>\n` +
    `<p class="profile-handle">@${esc(provider.handle)}</p>\n` +
    (summary
      ? `<p class="profile-tagline" data-provider-summary>${esc(summary)}, hired by the hour.</p>\n`
      : `<p class="profile-tagline" data-provider-summary>No sellers listed yet.</p>\n`) +
    `</div>\n</section>`;
  const blocks = KINDS.map(({ kind, heading }) =>
    renderKind(
      kind,
      heading,
      provider.sellers.filter((seller) => parseKind(seller.kind) === kind),
      provider,
    ),
  ).filter((block) => block !== "");
  if (provider.sellers.length === 0) return header;
  const asOf = `<p class="provider-as-of" data-as-of>Rates as of ${esc(utcMinute(now))}, updated here as they change. Each seller's page has the next start.</p>`;
  const topic = esc(`provider/${provider.handle}`);
  const list = [...blocks, asOf].join("\n");
  return `${header}\n<div class="board-live" data-provider-live data-live-topics="${topic}">\n${list}\n</div>`;
}
