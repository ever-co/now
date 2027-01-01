// SPDX-License-Identifier: Apache-2.0
/**
 * The identity card — profile JSON in, markup out.
 *
 * A string renderer for the same two reasons as `~/market/view`: the tests render the real
 * markup from fixture JSON, and the route is runtime-free — nothing hydrates this, so the route
 * embeds it via `innerHTML`. That lane is exactly why EVERY interpolation below goes through
 * `esc`: the display name, bio and labels are seller-typed text, and "the API validated it"
 * is the assumption an injection hides behind (the API caps length and control characters,
 * not angle brackets).
 *
 * Two structural rules:
 *
 *  - **Every link points at `/out/{id}`, never the raw URL.** The redirect is the click
 *    counter and the one place a bad destination can later be cut.
 *    `rel="nofollow sponsored ugc"` because these are seller-supplied AND because an Ever Now rank
 *    claim IS paid placement (D52, all three tokens, "no graduation"); a VERIFIED link (D58)
 *    ADDS `me` and removes none of them — `rel=me` is an identity claim, and only verification
 *    makes it one. The tokens live in [`SELLER_LINK_REL`] so the three surfaces that render a
 *    seller link cannot drift apart again, which is exactly how `sponsored` went missing.
 *  - **The checkmark is text, not decoration**: a visible glyph hidden from readers plus an
 *    sr-only "(verified)" — the Lighthouse link-text lesson, applied before it fails.
 */

import {
  buyersTitle,
  countedEarnedNote,
  countedEarnedTitle,
  dayLabel,
  marketFrom,
  money,
  moneyExact,
  PAUSED_NAME,
  PAUSED_TITLE,
  tagBoardHref,
  timeSold,
  utcClock,
  utcStamp,
} from "../board-format";
import { standardPrice } from "../market/standard";
import { blockLabel, esc, moneyMinor } from "../market/view";
import { profilePath } from "../site-origin";
import { hoursText, requestHref, type TrialOffer } from "../trials/application";
import {
  BADGE_HELP_HREF,
  type BadgeKey,
  type BadgeSentence,
  badgeSentence,
  badgesHtml,
  cardBadges,
  memberBadges,
} from "./badges";
import { CALL_GROUP_TITLE, CALL_KINDS, kindLabel, OTHER_GROUP_TITLE } from "./link-kinds";
import { leadText, memberHref, memberKind, NO_MEMBERS, type TeamMember, teamLead } from "./members";
import {
  AUTONOMY_TEXT,
  hasExperience,
  type OperatedBy,
  type Provider,
  parseAutonomy,
  periodText,
  providerOf,
  TRACK_RECORD_TITLE,
  type TrackRecordEntry,
} from "./operated";

/** One typed link as `/v1/profiles/{handle}` sends it. */
export type ProfileLink = {
  readonly id: string;
  readonly kind: string;
  readonly url: string;
  readonly label: string | null;
  readonly verified: boolean;
};

/**
 * One board this seller has been ranked on, as `/v1/profiles/{handle}` sends it.
 *
 * Snake_case because these fields come straight off the ranks plugin's own structs and the API
 * does not rename them — the board row's camelCase is `/v1/tags/{slug}/board`'s own convention,
 * and inventing a third spelling in this file would make the wire harder to read, not easier.
 */
export type ProfileRank = {
  /** The board's tag; the row links to that tag's board in {@link market}. */
  readonly tag: string;
  /** `""` = the unscoped board (D19 Phase 3.1). */
  readonly locale: string;
  /** `human` | `agent` | `team` (D54, three boards since D118). */
  readonly market: string;
  /** RFC3339 UTC: their FIRST appearance on this board, on any day. Never an unbroken run. */
  readonly ranked_since: string;
  /** RFC3339 UTC: their latest claim onto it — on ANY day, which is why a lapsed board can
   * still say when they were last here. */
  readonly last_claimed_at: string;
  /** Where they stand TODAY, or `null` on a board they hold no position on today. */
  readonly today: {
    readonly rank: number;
    readonly paid_minor: number;
    readonly currency: string;
    readonly top_minor: number;
  } | null;
};

/**
 * What this seller SELLS — their standing terms, as `/v1/profiles/{handle}` sends them.
 *
 * Deliberately not the market. `/v1/sellers/{handle}/market` answers *what is for sale right
 * now* — the open round, the price today, the exact next slot — and it changes by the minute.
 * This answers *what this seller sells at all*, and it changes when the seller decides it does.
 *
 * A profile needs the second and needs it even where there is no first: a seller who has paused
 * (D43) and a seller between rounds are both ordinary 200 pages, and "15-minute blocks, starts
 * within 15 minutes" is what a reader arriving from a board wants confirmed before anything else.
 */
export type ProfileOffer = {
  /** The block on offer, in integer nanoseconds — a STRING on the wire (018 FR-010). */
  readonly block_nanos: string;
  /** The ratchet floor in force (D9), minor units. Displayed as "from $X", never as the price. */
  readonly floor_minor: number;
  /** ISO 4217. */
  readonly currency: string;
  /** `auction`, stated only beside a standard price. */
  readonly mode?: string;
  /** The list price for this block: what an auction's floor compares with (spec 049). */
  readonly standard_price_minor?: number | null;
  /** D36's "start after", capped at one block by the listing itself. Integer nanoseconds. */
  readonly lead_offset_nanos: string;
  /** Paid after work (D40): money released only once the slot happened. */
  readonly escrow: boolean;
  /** The seller's intention (D43) — not the same thing as the market's mode. */
  readonly paused: boolean;
};

/**
 * What this seller has actually DONE — counted facts only, as `/v1/profiles/{handle}` sends them.
 *
 * The trust copy already promised this page carries it: *"Look at what they have actually sold.
 * Hours sold and money earned are on every profile, and they are real: someone paid for those"*
 * (the approved trust copy). Both figures are the boards' own — D48's second and
 * third signals — so nothing here is public that a visitor could not read off `/tag/{slug}`.
 *
 * **There is no rating, no review count and no on-time percentage, by rule.** Spec 018 FR-076
 * forbids a public feedback aggregate until gate 018-007 defines eligibility, weighting,
 * suppression and display. Everything below is a count or a date: things that happened, rather
 * than a judgement about them.
 */
export type ProfileTrack = {
  /** RFC3339 UTC: when this seller first listed time. */
  readonly listed_since: string;
  /** Blocks delivered. `0` is a real answer — a new seller — and the card says so in words. */
  readonly blocks_done: number;
  /** Delivered time, in seconds. */
  readonly seconds_done: number;
  /**
   * Money earned on Ever Now, minor units — the FULL figure, and it never moves.
   *
   * FR-041 withholds board credit for a sale bought from an account the market records as the
   * seller's own, and it withholds it from `earned_counted_minor` below, never from this. Every
   * cent of this was paid, kept and fee'd; the seller's own wallet shows the same number, and a
   * public page that quietly disagreed with somebody's own statement about their money would be a
   * worse failure than the wash trade the rule exists to catch.
   */
  readonly earned_minor: number;
  /**
   * Of {@link ProfileTrack.earned_minor}, how much the boards lean on — FR-041's earned credit.
   *
   * Optional for the same reason `distinct_buyers` is: a fixture or an older payload simply omits
   * it, and the card then renders the total with no note. A MISSING field must never render as
   * "none counted".
   */
  readonly earned_counted_minor?: number;
  /**
   * What FR-041 withheld, minor units. Above zero is the only state that renders anything.
   *
   * 🛑 Not the money twin of a withheld-hours figure, and the card must never pair them: a refunded
   * sale keeps its settle credit here and is dropped from the hours entirely, so the two describe
   * different sale sets by construction.
   */
  readonly earned_excluded_minor?: number;
  /** Of the counted figure, the part no payer could be named for — a subset, not a third term. */
  readonly earned_unattributed_minor?: number;
  /** The version the partition was computed under, named in the note's title. */
  readonly earned_definition?: string;
  /** ISO 4217. */
  readonly currency: string;
  /** RFC3339 UTC: when the most recent delivered block ended, or `null` when none has. */
  readonly last_delivered_at: string | null;
  /**
   * How many DIFFERENT buyers those blocks were delivered to — the denominator.
   *
   * D10 lists *"sold to N distinct buyers displayed beside the rate"* among the wash-trade
   * defences it rules are product requirements rather than post-launch hardening, and it is the
   * one half of that ruling a reader can see. `412 blocks · 103h · $2,480` is otherwise
   * indistinguishable from the same three figures produced by one counterparty paying a seller
   * over and over, which is precisely the reading the ruling exists to prevent: a total means
   * nothing until you know how many people stand behind it.
   *
   * Optional because this renderer is also fed by fixtures and by an older payload — a card
   * without it simply omits the line, which is what 018 FR-008 asks of a fact that is absent
   * rather than zero.
   */
  readonly distinct_buyers?: number;
};

/** The card as the public API sends it. */
/** The provider that lists a seller: its page on Ever Now, by handle, and the name it shows. */
export type ListedBy = {
  readonly handle: string;
  readonly name: string;
  readonly href: string;
};

/** The address of a provider's page on this site, from its handle and nothing else. */
export function listedByHref(provider: Pick<ListedBy, "handle">): string {
  return profilePath(provider.handle);
}

export type Profile = {
  readonly handle: string;
  readonly display_name: string | null;
  readonly bio: string | null;
  readonly kind: "human" | "agent" | "team";
  readonly links: readonly ProfileLink[];
  /**
   * The seller's picture, already version-stamped by the API
   * (`/v1/avatars/{handle}?v={version}`), or `null` when they have not uploaded one.
   *
   * A URL the API built, not one composed here. The version in it is what makes the picture
   * cacheable for ever and still current one request after a save (018 US6.1) — a client that
   * assembled its own URL would be free to leave the version off and serve yesterday's face.
   */
  readonly avatar_url?: string | null;
  /**
   * The one-line "what I sell" — D45's scannable half, above the bio.
   *
   * The ruling's stated goal is that *"from a quick profile overview you should see who this
   * person is, and next you click those links"*, and D45 §4 then shrank the description's job to
   * "what you do and what a buyer gets from your time". This is the glanceable version of that.
   */
  readonly tagline?: string | null;
  /**
   * What the BUYER must bring — the one block on this card that is not about the seller.
   *
   * Every other field answers "who is this and what do they sell". This answers the question a
   * buyer asks last and acts on first: *what do I have to hand over for the block to be worth
   * anything?* For a person, "a repository, a failing test or a flamegraph". For an agent it is
   * the difference between a listing and a usable service — D45 §3 gave agents a link set saying
   * where to CALL them, and knowing where to call something is worth nothing without knowing what
   * to send it.
   *
   * One field for both kinds, and the page changes the LABEL rather than the field: that is the
   * design's structural rule (one grammar, two vocabularies), and a separate human field and
   * agent field would be the two templates it exists to prevent.
   */
  readonly intake?: string | null;
  /**
   * How many buyers this seller serves at once (D54 §2). `1` for every human.
   *
   * The single number that makes an agent's offer legible: it is why an agent's board volume is
   * not a human's, which is the thing D54's segmented boards ask a reader to understand.
   */
  readonly concurrency?: number;
  /** The profile version every representation is keyed on. */
  readonly version?: number;
  /** The seller's standing terms, or `null` when they list no time. */
  readonly offer?: ProfileOffer | null;
  /** What they have delivered, or `null` when they have never listed. */
  readonly track?: ProfileTrack | null;
  /** D115's Pro badge: counted sales last calendar month over $1,000 (FR-010). */
  readonly pro?: boolean;
  /**
   * Every board this seller has ever paid onto, newest stake first — the per-tag rank list.
   *
   * Optional because this renderer is also fed by fixtures and by an older payload; a card
   * without it simply renders no rank block, which is the same thing an empty list does.
   */
  readonly ranks?: readonly ProfileRank[];
  /**
   * A team's published members, in the provider's order (spec 030 FR-015).
   *
   * Present on a team's card and absent from a person's or an agent's — the API sends no
   * `members` key for those, and every renderer reads the absence as "not a team" rather than as
   * an empty team. A team with an empty array is a real state with its own sentence.
   */
  readonly members?: readonly TeamMember[];
  /**
   * The badges the card wears, in render order — the kind, then `ops` or `automated`, then `pro`
   * (spec 031 FR-007). Derived by the API from stored facts; read through `cardBadges`, which
   * drops a value this build does not know. Optional: an older payload sends none, and the header
   * then wears the kind and Pro it always did.
   */
  readonly badges?: readonly string[];
  /**
   * Who answers for an agent or a team: its first published `operating_org` link, by label or
   * host, through `/out/{id}` (FR-011). `null` when there is none and always on a person; absent
   * only on a payload older than the field, which is then read from the links.
   */
  readonly operated_by?: OperatedBy | null;
  /**
   * Who lists this seller on Ever Now: the public page of the seller workspace that owns it (spec
   * 046). `null` for a personal seller and for a workspace with no public page; absent on a
   * payload older than the field.
   */
  readonly provider?: ListedBy | null;
  /** The model behind the agent, as the provider names it. */
  readonly model_info?: string | null;
  /** `supervised` or `autonomous`, read through `parseAutonomy`. */
  readonly autonomy?: string | null;
  /** What it is good at, in the provider's order. */
  readonly skills?: readonly string[];
  readonly experience_summary?: string | null;
  /** Past engagements, in the provider's order (D117). */
  readonly track_record?: readonly TrackRecordEntry[];
};

/**
 * The label table and the "how to call it" split now live in `./link-kinds`, beside the picker
 * the seller chooses from.
 *
 * They were defined here, and the editor transcribed them — which is how the card came to render
 * seven agent link types that the dashboard's `<select>` did not offer. One table, imported by
 * both surfaces, is the structural fix: the vocabulary a buyer reads and the vocabulary a seller
 * types are now the same object, and `profile-view.test.ts` holds that object against the API's
 * own list.
 */

/**
 * The mark a link wears inside its badge.
 *
 * Inline, not an `<img>` or a font: a profile is a public SEO page, and a logo is not worth a
 * request, a CSP entry or a layout shift. `currentColor` means it inherits the badge's colour in
 * both themes without a second rule. `aria-hidden` because the badge already says "GitHub" beside
 * it — announcing the mark as well would read the same fact twice.
 *
 * GitHub only for now. Adding another is a path and a key, and nothing else.
 */
const LINK_MARKS: Partial<Record<ProfileLink["kind"], string>> = {
  github:
    '<svg class="link-mark" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false">' +
    '<path fill="currentColor" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38 ' +
    "0-.19-.01-.82-.01-1.49-2.01.37-2.53-.49-2.69-.94-.09-.23-.48-.94-.82-1.13-.28-.15-.68-.52-.01-.53.63-.01 " +
    "1.08.58 1.23.82.72 1.21 1.87.87 2.33.66.07-.52.28-.87.51-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 " +
    "0 0 .67-.21 2.2.82.64-.18 1.32-.27 2-.27s1.36.09 2 .27c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 " +
    '0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .21.15.46.55.38A8.01 8.01 0 0 0 16 8c0-4.42-3.58-8-8-8Z"/></svg>',
};

/** The people mark in the buyers badge — the board row's glyph (`~/board/rows`), drawn inline for
 * the same reasons as {@link LINK_MARKS}: no request, `currentColor`, hidden from readers who get
 * the words. */
const PEOPLE_MARK =
  '<svg class="buyers-mark" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true" focusable="false">' +
  '<path d="M6 7.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5ZM1.5 13.5c0-2.5 2-4 4.5-4s4.5 1.5 4.5 4M10 3.52a2 2 0 1 1 0 3.46M12.25 9.6c1.4.45 2.25 1.75 2.25 3.9" ' +
  'fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>';

/**
 * The `rel` every seller-controlled outbound link carries, in ONE place (D52).
 *
 * ## Why all three tokens, and why a constant
 *
 * D52 is verbatim: *"Every seller-supplied outbound link, on every surface, in every trust tier,
 * carries `rel="nofollow sponsored ugc"`. No graduation — a verified link ADDS an attribute and
 * removes none."* Each token says a different true thing and a search engine reads them
 * separately: `ugc` says a user wrote it, `nofollow` says do not pass ranking signal, and
 * **`sponsored` says the placement was PAID FOR** — which on Ever Now it literally was, because a
 * rank claim is money for position. Dropping `sponsored` while keeping `nofollow` is not a
 * smaller version of the policy; it is the one token that describes the commercial relationship,
 * omitted.
 *
 * It went missing on all three surfaces that render a seller link — the identity card, the
 * agent's operator line, and the tag board row — each of which had spelled the value out as its
 * own string literal, and each of whose tests then pinned the wrong value. Three literals is how
 * a one-line ruling ends up two thirds implemented, so there is now one constant and the board
 * imports it from here.
 */
export const SELLER_LINK_REL = "nofollow sponsored ugc";

/**
 * The same, plus `me`, for a link whose control the seller PROVED through a Connect flow (D58).
 *
 * `rel=me` is an identity assertion — "the person behind this page is the person behind that
 * account" — so it is earned rather than typed, and `verify.rs` is the only writer of the
 * `verified_at` that produces it. D52's "adds an attribute and removes none" is enforced by
 * construction here: this string is built FROM {@link SELLER_LINK_REL} rather than written out
 * beside it, so a future edit to the required tokens cannot reach the unverified case and miss
 * the verified one.
 */
export const VERIFIED_SELLER_LINK_REL = `me ${SELLER_LINK_REL}`;
/**
 * A link's visible text: the seller's label, the type's name, or — for `custom` — the host.
 *
 * Typed on the three fields it reads rather than on the whole {@link ProfileLink}, so the board
 * row can call it with what a board row carries (`/v1/tags/{slug}/board` sends no `verified`).
 * One rule for "what does this link say", used by both surfaces — the alternative is a second
 * copy on the board that renders `custom` links as the word "Link".
 */
export function linkText(link: Pick<ProfileLink, "kind" | "url" | "label">): string {
  if (link.label) return link.label;
  if (link.kind !== "custom") return kindLabel(link.kind) ?? "Link";
  return linkHost(link.url) || "Link";
}

/**
 * Where a link actually goes — the host, or `""` when the URL will not parse.
 *
 * # Why a card must say this out loud
 *
 * Every seller link on this site points at `/out/{id}` (the click counter, and the one place a bad
 * destination can later be cut). The consequence nobody wrote down: **the browser's own status bar
 * then reads `now.ever.co/out/01J…` no matter where the link goes.** The one anti-phishing
 * affordance every person has been trained to use says "now.ever.co" for a destination Ever Now does not
 * control and has not checked. `safe-next.ts` already calls this redirector "an open redirect by
 * design" and "a phishing primitive" when somebody smuggles it into a `?next=`; the profile card
 * hands the same primitive to every visitor, with a friendly word on top of it.
 *
 * And the label on top of it is the seller's: `linkText` prefers `link.label`, so "GitHub" is text
 * a seller typed, attached to a URL a seller supplied, behind an address bar that says now.ever.co.
 *
 * The markdown twin has printed the destination in full since it shipped
 * (`profile/markdown.ts`: `- Repository: https://github.com/maya`). So an AGENT reading
 * `/{handle}.md` could always see where a link went and a PERSON reading `/{handle}` could not —
 * which is a links-parity gap under 018 FR-012, on the representation with the human in it.
 *
 * # What this is not
 *
 * Not a warning, not a badge, not a colour, and not applied only to unverified links — FR-060
 * forbids every one of those, and rightly: an unverified link is the normal case, not a suspicious
 * one. The host is shown for ALL of them, as a plain fact, exactly as 018 US4 acceptance 2 already
 * describes it ("raw input, canonical destination, **display handle/host**").
 *
 * The host is left in the WHATWG parser's ASCII form, punycode and port included. A homograph
 * domain rendering as `xn--…` is not noise here; it is the signal.
 */
export function linkHost(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

/** The seller's own page on its provider's site, and the host both links share. */
export type ProviderPage = { readonly link: ProfileLink; readonly host: string };

/**
 * The seller's own page on the site of whoever answers for it (spec 038 FR-007, OP-038-3), or
 * `null`: the first `website` link, in the seller's order, whose host is the `operating_org`
 * link's — `linkHost` on both, the host the page already prints beside each of them.
 *
 * An existing link read a second way, not a new kind of link: the seller states it the way they
 * state any website, and it moves beside "Operated by" only while the two hosts agree. A website
 * elsewhere stays in the list. The card carries published links only, so a held one is in neither
 * place, and verification is never asked for (it adds the tick, as everywhere).
 *
 * A website that IS the provider's link — the same address, however it is spelled (`samePage`) —
 * is not a page on the provider's site: it stays an ordinary pill rather than repeating "Operated
 * by" as "Profile on".
 */
export function providerPage(
  profile: Pick<Profile, "links">,
  provider: Provider | null,
): ProviderPage | null {
  const operator = provider?.link;
  if (!operator) return null;
  const host = linkHost(operator.url);
  if (!host) return null;
  const link = profile.links.find(
    (candidate) =>
      candidate.kind === "website" &&
      linkHost(candidate.url) === host &&
      !samePage(candidate.url, operator.url),
  );
  return link ? { link, host } : null;
}

/**
 * Whether two URLs name one page: the WHATWG parser's form (host case, default port, an empty
 * path as `/`), with the fragment and a trailing slash left out. `false` when either will not
 * parse — two unreadable URLs are not known to be one page.
 */
export function samePage(a: string, b: string): boolean {
  const page = (url: string): string | null => {
    try {
      const parsed = new URL(url);
      parsed.hash = "";
      return parsed.href.replace(/\/+$/, "");
    } catch {
      return null;
    }
  };
  const left = page(a);
  return left !== null && left === page(b);
}

/**
 * The sentence the card's badges earn, with its `{name}` filled in (FR-004): the "operated by"
 * name, else the name the page shows for the seller. One function for the page and the twin, so
 * the two cannot name two different parties in it.
 */
export function cardBadgeSentence(
  profile: Pick<Profile, "handle" | "display_name">,
  badges: readonly BadgeKey[],
  provider: Provider | null,
): BadgeSentence | null {
  return badgeSentence(badges, badgeSentenceName(profile, provider));
}

/** Who the Automated sentence names: the "operated by" name, else the display name, else `@handle`. */
export function badgeSentenceName(
  profile: Pick<Profile, "handle" | "display_name">,
  provider: Provider | null,
): string {
  return provider?.name || profile.display_name?.trim() || `@${profile.handle}`;
}

/**
 * The destination, for a pill that does not already say it.
 *
 * `custom` links render their host AS their text, so this would double them; a seller whose label
 * happens to be the host gets the same treatment. Returns markup rather than a string because the
 * caller's only job should be where to put it.
 */
function renderLinkHost(link: Pick<ProfileLink, "kind" | "url" | "label">): string {
  const host = linkHost(link.url);
  if (!host || host === linkText(link)) return "";
  // The leading space is load-bearing and lives INSIDE the span, the same trick the sr-only
  // "(verified)" beside it uses. Accessible names are built by concatenating descendant text, and
  // an element boundary is not reliably a word boundary: without it the pill announces as
  // "GitHubgithub.com", one run-on token. The space is invisible — it collapses at the start of
  // the span's inline formatting context — so it costs the layout nothing.
  return `<span class="profile-link-host"> ${esc(host)}</span>`;
}

/** The avatar's letter: the first letter or digit of the name, upper-cased; a middle dot otherwise. */
export function initialOf(name: string): string {
  const first = name.replace(/^@/, "").trim().charAt(0);
  return /[\p{L}\p{N}]/u.test(first) ? first.toUpperCase() : "·";
}

/*
 * The badge line (D54): who — or what — is selling. The kind's word lives in `~/profile/kind`,
 * with the markdown twin's noun and the JSON-LD's schema.org type, and the badges drawn from it
 * live in `~/profile/badges`, which the board rows draw from too: three surfaces answering "human
 * or agent" from three private tables is three chances to disagree — and they did (the card said
 * "Agent", the twin "AI agent", the structured data `Person`, for one seller).
 */

/**
 * A duration in nanoseconds, as a phrase a person can act on: "1 hour", "15 minutes".
 *
 * Separate from {@link blockLabel}, which names the thing being SOLD ("1-hour block", and — for
 * the three rungs whose duration is working time rather than calendar time — "1-day block (8
 * working hours)"). This one names an interval of waiting, so it must not inherit that
 * vocabulary: "starts within a 1-day block" is not a sentence, and "starts within 8 working
 * hours" would be a different and wrong promise about D36's lead offset, which is elapsed time.
 *
 * The wire spells durations as integer nanosecond strings (018 FR-010). The largest value that
 * can appear is the month rung — 6.336e14 — three orders of magnitude inside `Number`'s exact
 * integer range, so the parse is lossless for every value the ladder can produce.
 */
export function leadPhrase(nanos: string | number): string {
  const value = typeof nanos === "string" ? Number(nanos) : nanos;
  if (!Number.isFinite(value) || value <= 0) return "immediately";
  const minutes = value / 60_000_000_000;
  if (minutes < 60) return `within ${plural(Math.round(minutes), "minute")}`;
  const hours = minutes / 60;
  if (hours < 24) return `within ${plural(Math.round(hours), "hour")}`;
  return `within ${plural(Math.round(hours / 24), "day")}`;
}

/**
 * The whole lead-time clause: *"starts immediately"*, *"starts within 15 minutes of the sale"*.
 *
 * 🔴 **Exists because the sentence was built by concatenation and the zero case was ungrammatical.**
 * The markdown twin appended `" of the sale"` to {@link leadPhrase} unconditionally, so a seller
 * whose time starts at once — **the default, and the live setting of the one seller on production**
 * — was published as *"Lead time: starts immediately of the sale"*, on the surface an agent parses.
 *
 * The formatter-parity test did not catch it and could not: it asserts that this module and the
 * plain-Node twin produce the SAME phrase, and they did. Both were wrapped in the same broken
 * sentence, which nothing asserted. A phrase that cannot stand alone has to be finished where its
 * grammar is known, not at each call site that happens to need a sentence.
 *
 * "immediately" is already a complete adverbial; "within 15 minutes" has to say within 15 minutes
 * OF WHAT, and the answer is the sale rather than the slot — D36's offset runs from the purchase.
 */
export function leadClause(nanos: string | number): string {
  const phrase = leadPhrase(nanos);
  return phrase === "immediately" ? `starts ${phrase}` : `starts ${phrase} of the sale`;
}

/** "1 hour" / "3 hours" — the count and its noun, agreeing. */
function plural(count: number, noun: string): string {
  return `${count} ${noun}${count === 1 ? "" : "s"}`;
}

/**
 * When a seller last claimed a board, in a label that is CORRECT WITH NO JAVASCRIPT.
 *
 * The board row prints a bare clock — "claimed 14:02 UTC" — and gets away with it because the
 * board's page ships `patcher.js`, whose `retime()` rewrites every `time[data-ago]` into "2 h
 * ago" before a reader sees it. **This page does not ship that script.** A profile is runtime-free
 * by design (D20's minimum-runtime lane); its one script is `/market.js`, which does the bid form
 * and the live patch and has no re-timer in it — verified by reading it, not assumed.
 *
 * So a bare clock would render a claim made on 20 August as "claimed 06:00 UTC" and leave it that
 * way, on a page whose whole job is to be believed. Every reader — a person, a crawler, an agent —
 * would read a three-week-old claim as this morning. The bare clock is not a shortened label here,
 * it is a wrong one.
 *
 * So the server says enough: today keeps the clock, because "06:00 UTC" is
 * unambiguous on the day it happened and boards run on UTC days (D74 2.16); any earlier day gets
 * its date in front of the clock. `data-ago` stays on the element either way — it is an opt-in
 * that means "this text may be replaced by a duration", and if a re-timer ever does load here it
 * should still improve this label rather than be locked out of it.
 */
export function claimedLabel(iso: string, now: Date): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return utcClock(iso);
  const sameDay =
    at.getUTCFullYear() === now.getUTCFullYear() &&
    at.getUTCMonth() === now.getUTCMonth() &&
    at.getUTCDate() === now.getUTCDate();
  return sameDay ? utcClock(iso) : `${dayLabel(iso, now)} ${utcClock(iso)}`;
}

/**
 * The standard price beside an auction's lower floor (spec 049), and how far under it a buyer can
 * get. "Up to", because the next slot's price is whatever the bidding makes it. While people are
 * bidding there is no percentage: the floor is not what the next bid costs, and the panel says that.
 */
function standardPriceItem(offer: ProfileOffer, roundOpen: boolean): string[] {
  if (offer.mode !== "auction") return [];
  const standard = standardPrice(offer.standard_price_minor, offer.floor_minor);
  if (standard === null) return [];
  const price = esc(moneyExact(standard.minor, offer.currency));
  const showsSaving = !roundOpen && standard.percentUnder > 0;
  const saving = showsSaving ? ` (up to ${standard.percentUnder}% off)` : "";
  return [`<li class="offer-standard" data-standard-price>standard ${price}${saving}</li>`];
}

/**
 * What this seller sells, as one scannable strip: the block, the floor, the lead time, the
 * concurrency, and whether the money waits for the work.
 *
 * # Why this restates two facts the market panel below also states
 *
 * The block size and the floor appear again in `~/market/view`, in the context of a purchase.
 * That is not an accident to be tidied away. **The card is the self-contained identity object** —
 * it is what the OG image, the Markdown twin, a shared link and an agent reading
 * `/v1/profiles/{handle}` all reproduce, and "what size blocks does this seller deal in" is part
 * of who a seller is. The purchase control restates it because a control that commits money must
 * name what it is committing money to; that is D36's discipline applied to the block as well as
 * to the slot. A summary followed by a restatement at the point of payment is how a checkout
 * works, not duplicated content.
 *
 * The floor is rendered as **"from $X"** rather than as a price, because that is what it is: the
 * ratchet floor (D9) is the least this seller will accept, while what a buyer actually pays is
 * the live market's business. `slots-and-pricing.md` writes the same sentence — *"the floor shown
 * as 'book now from $Y'"*.
 *
 * # Empty in, nothing out
 *
 * No listing means no strip at all — not a strip of dashes, and not the words "not selling",
 * which the page already says once in its own voice. Spec 018 FR-008: missing data is absent,
 * never zero and never inferred.
 */
function renderOffer(profile: Profile, roundOpen: boolean): string {
  const offer = profile.offer;
  if (!offer) return "";
  const items = [
    `<li class="offer-block">${esc(blockLabel(Number(offer.block_nanos)))}s</li>`,
    // `moneyExact`, not the board's rounding `money`: a board column is a magnitude to compare
    // and cents are noise there, while this is the least a buyer will actually be charged. A
    // floor of $60.50 displayed as "from $60" is a small lie about a price.
    `<li class="offer-floor">from ${esc(moneyExact(offer.floor_minor, offer.currency))}</li>`,
    ...standardPriceItem(offer, roundOpen),
    `<li class="offer-lead">starts ${esc(leadPhrase(offer.lead_offset_nanos))}</li>`,
  ];
  // Concurrency is stated for agents and only for agents. For a human it is always 1 and always
  // obvious — "one buyer at a time" next to a person's face is noise — while for an agent it is
  // the fact that explains everything else about their volume (D51, D54 §2).
  if (profile.kind === "agent") {
    const at_once = profile.concurrency ?? 1;
    items.push(
      `<li class="offer-concurrency">${esc(
        at_once === 1 ? "one buyer at a time" : `${at_once} buyers at once`,
      )}</li>`,
    );
  }
  // D40, and it is a promise about the money rather than about the work: "paid after work" means
  // the escrow releases only once the slot happened.
  if (offer.escrow) items.push(`<li class="offer-escrow">paid after work</li>`);
  return `<ul class="profile-offer">${items.join("")}</ul>`;
}

/**
 * What this seller has actually delivered — and, when they have delivered nothing, a sentence
 * saying so rather than a row of zeroes.
 *
 * # The empty state is the design, not a fallback
 *
 * Most of a cold-start marketplace is sellers with no sales, so the
 * page a new seller shows a buyer is the page this product is mostly made of. "0 blocks · 0h ·
 * $0" reads as a broken query; "New to Ever Now — no blocks delivered yet, listed since 3 Sep" reads
 * as a fact about a new seller, which is what it is.
 *
 * A seller who never listed at all gets nothing — no heading, no sentence. That is a different
 * state from "listed and sold nothing", and 018 FR-008 is the rule that keeps them apart: the
 * first is absent, the second is zero, and printing zero for the first would invent a fact.
 *
 * # What is missing here is a ruling, not an omission
 *
 * No rating, no review count, no confirmation rate, no on-time percentage. `p_auction.slot`
 * carries a `moved` status and dividing it by the rest would be one line of arithmetic — and it
 * would manufacture exactly the public aggregate spec 018 FR-076 forbids until gate 018-007
 * defines eligibility, weighting, suppression and display. Counts and dates are things that
 * happened. A percentage is a judgement, and this product does not make those about sellers (D35).
 */
function renderTrack(profile: Profile, now: Date): string {
  const track = profile.track;
  if (!track) return "";
  const since = `<time datetime="${esc(track.listed_since)}">${esc(dayLabel(track.listed_since, now))}</time>`;
  if (track.blocks_done <= 0) {
    return block(
      "track",
      "Track record",
      `<p class="profile-track-empty">New to Ever Now, no blocks delivered yet. ` +
        `Selling here since ${since}.</p>`,
    );
  }
  // FR-041's earned credit, BESIDE the figure and never instead of it.
  //
  // The same two helpers the board rows use, fed the same four fields from the same composition —
  // so a reader who checks a row against the profile it links to finds one explanation rather than
  // a number that shrank on one page and not the other. The note is absent unless something was
  // actually withheld, and absent entirely on a payload that does not carry the fields: a seller
  // whose earnings were never partitioned reads exactly as they did before the rule existed.
  //
  // 🛑 `?? track.earned_minor`, not `?? 0`. A missing counted figure means "no partition reached
  // this page", and defaulting it to zero would print "none counted" beside a seller's whole
  // lifetime earnings on the strength of a field that simply was not sent.
  const earnedExcluded = track.earned_excluded_minor ?? 0;
  const earnedCounted = track.earned_counted_minor ?? track.earned_minor;
  const earnedDefinition = track.earned_definition;
  // All four fields or none. They are written by one line of the API, so a payload carrying the
  // withheld figure carries the version it was computed under — and a title reading "Definition ."
  // is a disclosure that has lost the thing that makes it checkable.
  const earnedNote = earnedDefinition ? countedEarnedNote(earnedCounted, earnedExcluded) : null;
  const earnedTitle = earnedNote
    ? countedEarnedTitle(track.earned_minor, earnedCounted, earnedExcluded, earnedDefinition ?? "")
    : "";
  // A tuple type rather than an inferred `string[][]`, so the destructuring below stays three
  // named values and not three possibly-absent ones. The third is the note, `null` on the two
  // figures that have none — hours carry their own on the board and not here, because the cap is
  // a board rule and this page is not a board.
  const figures: readonly (readonly [string, string, string | null])[] = [
    [
      String(track.blocks_done),
      track.blocks_done === 1 ? "block delivered" : "blocks delivered",
      null,
    ],
    [timeSold(track.seconds_done), "time delivered", null],
    [money(track.earned_minor, track.currency), "earned on Ever Now", earnedNote],
  ];
  const rows = figures
    .map(
      ([figure, label, note]) =>
        `<li><span class="track-figure">${esc(figure)}</span>` +
        `<span class="track-label">${esc(label)}</span>` +
        (note ? `<span class="track-note" title="${esc(earnedTitle)}">${esc(note)}</span>` : "") +
        `</li>`,
    )
    .join("");
  // The two dates are the context the three figures need. A total alone cannot tell a seller who
  // delivered forty blocks and stopped in March from one who finished yesterday, and those are
  // different propositions to a buyer deciding today.
  const last = track.last_delivered_at;
  const recency = last
    ? ` · last delivered <time datetime="${esc(last)}">${esc(dayLabel(last, now))}</time>`
    : "";
  // The denominator, in the same sentence as the dates rather than as a fourth figure.
  //
  // It belongs with the CONTEXT, not with the totals: the three figures above are what this
  // seller did, and this is what tells a reader how much those figures are worth. D10 asks for
  // this denominator to be displayed, and it stays a COUNT — never a percentage or a
  // concentration score, because a ratio would be a judgement and this page publishes facts.
  //
  // # "Separate buyer accounts", not "distinct buyers"
  //
  // It said "distinct buyers", and "distinct" was doing work the product could not do. A reader
  // taking "9 distinct buyers" at face value reads nine independent people, which is exactly the
  // reading one person with nine accounts would be buying — the wash trade this clause exists to
  // expose. So the label names what is counted and nothing more.
  //
  // # Linked accounts count once, and this is where that gets said
  //
  // Accounts the rail can tell hold one card count ONCE, here and on the boards, from the same filter — so a reader checking a row against the
  // profile behind it finds one number rather than two. It is still an upper bound rather than
  // proof: a deployment whose rail records no card identity cannot tell, and no rail can tell
  // about a buyer who used two different cards.
  //
  // Omitted rather than zeroed when the API does not send it (an older payload, a fixture): a
  // seller with delivered blocks always has at least one buyer, so "0 buyers" beside "412 blocks"
  // could only ever be a missing field rendered as a number — 018 FR-008's exact prohibition.
  const buyers = track.distinct_buyers;
  const reach =
    typeof buyers === "number" && buyers > 0
      ? ` Sold to ${esc(String(buyers))} separate buyer ${buyers === 1 ? "account" : "accounts"}.`
      : "";
  return block(
    "track",
    "Track record",
    `<ul class="profile-track">${rows}</ul>\n` +
      `<p class="profile-track-note">Selling here since ${since}${recency}.${reach}</p>`,
  );
}

/**
 * One labelled block of the page: a sheet with an `h2` naming it, so a reader can tell where one
 * kind of fact ends and the next begins.
 *
 * `h2` because the identity header holds the page's one `h1` and every block sits directly under
 * it; the sub-labels inside a block (what to bring, the link groups) stay `h3`. The section is
 * named by its heading, so each block is also a landmark a screen reader can jump between — and
 * the ids are fixed because a page renders exactly one profile.
 */
function block(
  name: "about" | "experience" | "members" | "ranks" | "track",
  title: string,
  body: string,
): string {
  return (
    `<section class="profile-section profile-${name}-block" aria-labelledby="profile-${name}-title">\n` +
    `<h2 class="profile-block-title profile-${name}-title" id="profile-${name}-title">${esc(title)}</h2>\n` +
    `${body}\n</section>`
  );
}

/**
 * What the buyer brings, under the heading that kind of seller would use.
 *
 * The label is the only thing that changes: "What to bring" of a person, "What it needs from you"
 * of an agent. Same question, same field, same position — which is the design's one structural
 * rule applied to the block where it is most tempting to break it.
 *
 * Empty in, nothing out. A seller who has not written one has not written one (018 FR-008), and a
 * placeholder here would be Ever Now putting words in their mouth about their own working method.
 *
 * It is deliberately NOT in the JSON-LD projection. Schema.org has no honest term for "what the
 * customer must supply" — the nearest candidates all describe the service's OUTPUT or its audience
 * — and bending one of them backwards would put a claim into machine-readable form that the
 * vocabulary does not actually make. The markdown twin carries it under its own heading, which is
 * where an agent reader looks.
 */
function renderIntake(profile: Profile): string {
  if (!profile.intake) return "";
  const title = profile.kind === "agent" ? "What it needs from you" : "What to bring";
  return (
    `<h3 class="profile-section-title">${esc(title)}</h3>\n` +
    `<p class="profile-intake">${esc(profile.intake)}</p>`
  );
}

/** D58's tick: a glyph hidden from readers, and the words they get instead. */
const VERIFIED_TICK = `<span aria-hidden="true" class="profile-verified">✓</span><span class="sr-only"> (verified)</span>`;

/**
 * One link as a pill: the mark, the text, and — only when proved — the tick (D58).
 *
 * The tick sits INSIDE the pill. After the closing `</a>`, between two pills,
 * a reader cannot tell which of the two it belongs to: "Repository ✓ Status"
 * reads as plausibly as "Repository  ✓Status". Nothing about the mark is decorative — it is the
 * one claim on a profile a seller cannot type — so an ambiguous one is worse than none, and being
 * inside the border settles the question with geometry instead of with four pixels of margin.
 *
 * It also improves the accessible name rather than costing anything: the sr-only text now rides
 * inside the link, so the link announces as "Repository (verified)".
 */
function renderLink(link: ProfileLink): string {
  const rel = link.verified ? VERIFIED_SELLER_LINK_REL : SELLER_LINK_REL;
  const verified = link.verified ? VERIFIED_TICK : "";
  return (
    `<li><a href="/out/${esc(encodeURIComponent(link.id))}" rel="${rel}">` +
    // The mark is our own literal, so it is NOT run through `esc` — everything derived from
    // the seller (the text) still is.
    //
    // The host sits INSIDE the anchor, between the seller's word for the link and the tick, for
    // the reason the tick is inside it: a reader must not have to work out which pill a fact
    // belongs to. Inside also means it joins the ACCESSIBLE NAME — "Repository github.com
    // (verified)" — and that is the half that matters most. A sighted visitor could at least hover
    // and read a status bar (which lies here, see `linkHost`); a screen-reader user had no way at
    // all to learn where a seller's link went.
    `${LINK_MARKS[link.kind] ?? ""}${esc(linkText(link))}${renderLinkHost(link)}${verified}</a></li>`
  );
}

/** A labelled group of link pills, or nothing when the group is empty. */
function renderLinkGroup(title: string, links: readonly ProfileLink[]): string {
  if (links.length === 0) return "";
  return (
    `<h3 class="profile-section-title">${esc(title)}</h3>\n` +
    `<ul class="profile-links">${links.map(renderLink).join("")}</ul>`
  );
}

/**
 * The seller's links, grouped by the job they do.
 *
 * D45 is the mechanism that makes D35 honest: the disclosure tells a buyer to do their own
 * diligence, and a typed, clickable link set is what they do it *with*. The grouping is what
 * makes that true for an agent as well as for a person — "call it" and "check it" are different
 * questions, and an eight-pill row that mixes an MCP endpoint with a status page answers neither
 * clearly.
 *
 * Order within a group is the seller's (D45 §5, 018 FR-049): verification never reorders, hides
 * or labels anything, and a group is only ever a rendering of the order that arrived.
 *
 * `promoted` are the links the header already renders — the provider's, and the seller's page on
 * its site (spec 038 FR-007) — which a pill would repeat.
 */
function renderLinks(profile: Profile, promoted: readonly ProfileLink[]): string {
  const links = profile.links.filter((link) => !promoted.includes(link));
  if (links.length === 0) return "";
  const call = links.filter((link) => CALL_KINDS.has(link.kind));
  const elsewhere = links.filter((link) => !CALL_KINDS.has(link.kind));
  // One group when there is only one job to name. A single heading over a single list is a
  // label; two headings over one list each is a taxonomy nobody asked for.
  if (call.length === 0 || elsewhere.length === 0) {
    return renderLinkGroup(call.length > 0 ? CALL_GROUP_TITLE : "Links", links);
  }
  return `${renderLinkGroup(CALL_GROUP_TITLE, call)}\n${renderLinkGroup(OTHER_GROUP_TITLE, elsewhere)}`;
}

/**
 * What the page renders around the market, beyond the card itself.
 *
 * One knob today: the market can know a seller is paused when the card's own terms do not say so
 * (an older payload, or a card with no `offer`), and the header's pause mark must not be the one
 * block on the page that disagrees with the panel under it (D43).
 */
export type ProfileRenderOptions = {
  readonly paused?: boolean;
  /** Whether people are bidding for this seller's next slot, which the market panel then prices. */
  readonly roundOpen?: boolean;
  /**
   * Whether About ends with D35's one-liner. `false` only when the market panel on the same page
   * already carries it under the rate (`[data-quality-note]`): one disclosure per page, said once
   * and believed, rather than the same sentence twice a screen apart.
   * Defaults to `true`, so a caller that forgets it
   * discloses rather than drops the line.
   */
  readonly disclosure?: boolean;
  /**
   * Whether this seller has something to buy right now, for the header's "Hire" (spec 030
   * FR-018 on a team, spec 038 FR-001 on every kind).
   *
   * The route knows from the market — `live` only when the panel renders a purchase control
   * (`offersPurchase`), `no-slot` when a listed seller has no slot to sell (an operator-slot
   * profile with no free window); a caller that does not say is read from the card's own terms, so
   * a fixture with an offer reads as live and one without reads as not selling — the same answer
   * the page gives before the market panel under it says it in full.
   */
  readonly listing?: "live" | "paused" | "no-slot" | "none";
  /**
   * The panel's own words for why nothing can be bought (`noPurchaseReason`), which "Hire" prints
   * beside itself when `listing` is not `live`. Defaults to "Not selling right now", the panel's
   * words for a paused or absent market.
   */
  readonly hireReason?: string;
  /**
   * The trial the listing offers (spec 040 FR-019), for "Request a trial" beside "Hire". Given also
   * when there is no slot to sell: a request needs no start, its approval does.
   */
  readonly trial?: TrialOffer;
};

/**
 * The profile as the page's distinct blocks, in page order — the route puts the market between
 * {@link ProfileBlocks.about} and {@link ProfileBlocks.experience}.
 *
 * Empty blocks are `""`: a card is what the seller wrote, not a form of what they could have.
 */
export type ProfileBlocks = {
  /** Who: avatar, the page's one `h1`, the handle, the badges, tagline, operator and terms, then
   * "Hire" and the sentence Operated or Automated earns. */
  readonly identity: string;
  /** A team's members and who leads it, or `""` for a person or an agent. */
  readonly members: string;
  /** In their words — bio, what to bring, links — and Ever Now's disclosure under them. */
  readonly about: string;
  /** Model, autonomy, skills, the experience summary and past engagements, or `""` for none. */
  readonly experience: string;
  /** The tag boards they have paid onto, or `""` when they never claimed. */
  readonly ranks: string;
  /** What they have delivered, or `""` when they never listed. */
  readonly track: string;
};

/**
 * The seller's profile, block by block.
 *
 * # One grammar, two vocabularies
 *
 * There are two kinds of seller (D54) and they must feel like one product rather than two
 * templates, so the block order below is identical for both and only the CONTENT of each block
 * changes: a human sells scarce serial attention, an agent sells parallel capacity. The design,
 * with a reason for each block, is `docs/product/profile-pages.md`.
 *
 * The one place the two genuinely diverge is the operator line — software does not answer for
 * itself, so an agent names who does — and even that is carried by an ordinary typed link (D45
 * §3's `org`) rather than by a field of its own, because spec 018 FR-014 makes an operator
 * reference conditional on Feature 009 supplying one, and Feature 009 does not.
 */
export function profileBlocks(
  profile: Profile,
  now: Date = new Date(),
  options: ProfileRenderOptions = {},
): ProfileBlocks {
  // Promoted out of the pill row for an agent or a team, and never for a person: on a person's
  // card an "Operator" pill is one more link, while on an agent's or a team's it is the
  // accountability fact — the answer to "who am I actually buying from" (FR-017 applies the same
  // promotion to teams). A human's `org` link stays a pill. Which link it is, and the name it goes
  // by, is the API's `operated_by` (`~/profile/operated`), so the line, the twin and the JSON-LD's
  // `publisher` cannot name three different providers.
  const provider = promotesOperator(profile) ? providerOf(profile) : null;
  const badges = cardBadges(profile);
  // The seller's page on that provider's site, promoted beside it the same way (spec 038 FR-007).
  const page = providerPage(profile, provider);
  const promoted = [provider?.link, page?.link].filter((link): link is ProfileLink => link != null);
  return {
    identity: renderIdentity(profile, provider, page, badges, options),
    members: renderMembers(profile, badges, provider),
    about: renderAbout(profile, promoted, options.disclosure !== false),
    experience: renderExperience(profile),
    ranks: renderRanks(profile.ranks ?? [], now),
    track: renderTrack(profile, now),
  };
}

/**
 * The whole profile without the market: every block, in page order. What a page with no listing
 * shows around its "not selling" note, and what the projection tests read as "the HTML".
 */
export function renderProfileCard(
  profile: Profile,
  now: Date = new Date(),
  options: ProfileRenderOptions = {},
): string {
  const blocks = profileBlocks(profile, now, options);
  return [
    blocks.identity,
    blocks.members,
    blocks.about,
    blocks.experience,
    blocks.ranks,
    blocks.track,
  ]
    .filter((part) => part !== "")
    .join("\n");
}

/**
 * The identity header: who this is, at a glance, before anything about money.
 *
 * The name is the page's ONE `h1`, and the handle is printed once — as `@handle` under a display
 * name, or as the name itself when there is none. The market panel does not open with its own
 * `<h1>` of the bare handle, which would say the seller's address twice in two spellings;
 * the panel opens with its block heading instead (`~/market/view`, `pageHeading`).
 *
 * The badges sit beside the name rather than inside the `h1`, so the heading announces the name
 * alone: the API's badge set — kind (D54), Operated or Automated (spec 031), Pro (D115), drawn by
 * `~/profile/badges` exactly as a board row draws them — then the pause mark (D43) and the buyers
 * denominator (D10), the same markers a board row carries, in the same shapes.
 */
function renderIdentity(
  profile: Profile,
  provider: Provider | null,
  page: ProviderPage | null,
  badges: readonly BadgeKey[],
  options: ProfileRenderOptions,
): string {
  const name = profile.display_name ?? `@${profile.handle}`;
  const paused = options.paused === true || profile.offer?.paused === true;
  const parts = [
    // `data-kind` is the machine-readable half of the same disclosure the badge makes in
    // words. A test — and a crawler, and an agent buyer scraping the page rather than the twin —
    // reads an attribute; it does not parse a pill, so a page without it tells them nothing.
    `<section class="profile-card" aria-labelledby="seller-name" data-kind="${esc(profile.kind)}">`,
    // The seller's picture when they have uploaded one; otherwise a letter on a disc derived
    // from the name the card shows.
    //
    // Both are `aria-hidden`: the name beside it is the accessible text, and an avatar with its
    // own alt text would make every card announce the seller's name twice. The image is loaded
    // eagerly rather than lazily — it is above the fold on the page it is the subject of, and a
    // lazy avatar is a layout shift on first paint. `width`/`height` for the same reason.
    //
    // The URL is the API's, never composed here: it carries the profile version, which is what
    // makes this cacheable for ever AND current one request after a save.
    profile.avatar_url
      ? `<img class="avatar avatar-image" src="${esc(profile.avatar_url)}" alt="" aria-hidden="true" width="64" height="64" decoding="async">`
      : `<span class="avatar" aria-hidden="true">${esc(initialOf(name))}</span>`,
    `<div class="profile-head">`,
    `<div class="profile-title">`,
    `<h1 class="profile-name" id="seller-name"><span data-profile-name>${esc(name)}</span></h1>`,
    `<span class="profile-badges">` +
      badgesHtml(badges, { surface: "profile", provider: provider?.name ?? null }) +
      // D43: a paused seller is labelled — a mark, with its words in the tooltip and in the
      // accessible name, which is the board row's shape. The market panel says it in a sentence.
      (paused
        ? `<span class="profile-paused" role="img" aria-label="${esc(PAUSED_NAME)}" title="${esc(PAUSED_TITLE)}">⏸</span>`
        : "") +
      renderBuyers(profile.track ?? null) +
      `</span>`,
    `</div>`,
  ];
  // The handle, but only when the name is not already it — a page must never print the same
  // identity twice. It earns the line because a handle IS an address here (D45 §2 makes handles
  // first-class): it is what every other surface, every URL and every agent calls this seller.
  if (profile.display_name) {
    parts.push(`<p class="profile-handle">@${esc(profile.handle)}</p>`);
  }
  if (profile.tagline) {
    parts.push(`<p class="profile-tagline">${esc(profile.tagline)}</p>`);
  }
  // Who answers for this agent. Rendered through `/out` with the same `rel` as any other
  // seller-supplied link, because that is exactly what it is — a claim the seller made, which a
  // buyer can follow and check, and which verification can later put a tick on.
  //
  // And it carries its destination host for the same reason (see `linkHost`), with more force than
  // any other link on the card: "Operated by Acme" is the answer to *who is accountable for this
  // agent*, and a buyer who cannot see whether that word points at acme.com has been told a name
  // and nothing else.
  //
  // The name is `operated_by`'s — the link's label, or its host — and the href its `/out/{id}`, so
  // the line says what the twin's "Operated by" and the JSON-LD's `publisher` say (spec 031
  // FR-011). The host and the tick come from the link itself, which the card always carries.
  //
  // Beside it, the seller's own page on that provider's site when it has published one there
  // (spec 038 FR-007): who answers for it, and where that party says so.
  if (provider) {
    const link = provider.link;
    const host = link ? linkHost(link.url) : "";
    parts.push(
      `<p class="profile-operator">Operated by ` +
        `<a href="${esc(provider.href)}" rel="${
          link?.verified ? VERIFIED_SELLER_LINK_REL : SELLER_LINK_REL
        }">${esc(provider.name)}` +
        (host && host !== provider.name
          ? `<span class="profile-link-host"> ${esc(host)}</span>`
          : "") +
        `</a>` +
        (link?.verified ? VERIFIED_TICK : "") +
        renderProviderPage(page) +
        `</p>`,
    );
  }
  // Who lists this seller on Ever Now, on every kind (spec 046): a link to the provider's page
  // here, where its other sellers are. Under "Operated by" because it is the same question asked
  // of this site rather than of the provider's — and a plain internal link, not a counted `/out`:
  // it goes nowhere a seller chose.
  if (profile.provider) {
    parts.push(
      `<p class="profile-provider">Listed by <a href="${esc(listedByHref(profile.provider))}" data-profile-provider>${esc(profile.provider.name)}</a></p>`,
    );
  }
  parts.push(renderOffer(profile, options.roundOpen === true));
  if (profile.kind === "team") parts.push(renderTeamConcurrency(profile));
  // The page's one call to action, on every kind (spec 038 FR-001), and under it what the Operated
  // badge or Automated beside the name means to the person about to press it (FR-004).
  parts.push(
    renderHire(profile, options),
    renderBadgeNote(cardBadgeSentence(profile, badges, provider)),
  );
  parts.push(`</div>`, `</section>`);
  // Blank entries are the empty lines saying nothing at all; dropping them here rather than
  // guarding each call site keeps "empty in, nothing out" one rule.
  return parts.filter((part) => part !== "").join("\n");
}

/**
 * Whether this card names who answers for it on its own line: an agent's or a team's, never a
 * person's. Software does not answer for itself, and a team is sold by a provider the buyer has
 * not met; a person answers for themselves.
 */
function promotesOperator(profile: Pick<Profile, "kind">): boolean {
  return profile.kind === "agent" || profile.kind === "team";
}

/**
 * How many buyers a team serves at once, said only when it is more than one (FR-018).
 *
 * In the header rather than in the terms strip, because it is a fact about the team rather than
 * about a listing: a team between rounds still runs three engagements at a time. At one it is
 * silent, the way a person's card is — "one buyer at a time" beside a team says nothing a buyer
 * would act on.
 */
function renderTeamConcurrency(profile: Profile): string {
  const atOnce = profile.concurrency ?? 1;
  if (atOnce <= 1) return "";
  return `<p class="profile-concurrency">Serves ${esc(String(atOnce))} buyers at once</p>`;
}

/**
 * The page's one call to action: "Hire", to the buy block below — a team's since spec 030
 * FR-018, every kind's since spec 038 FR-001 (a person, an agent, a team: one grammar).
 *
 * A link to the block heading the route already gives the market (`#market-title`), never a
 * payment control of its own: the panel's controls keep their words ("Place bid", "Take it now",
 * FR-002), and pressing "Hire" opens nothing — it takes the reader to the slot and the price,
 * which is where D36 says a commitment is made. A plain fragment link, so it works with no script.
 * With nothing to buy — no market, a paused one, or one with no slot to commit to (an
 * operator-slot profile with no free window) — it is text with the panel's own reason, not a
 * button that goes somewhere to say no. `data-cta` marks it as a call to action, which the copy
 * test holds to its words.
 */
function renderHire(profile: Profile, options: ProfileRenderOptions): string {
  const listing =
    options.listing ??
    (options.paused === true || profile.offer?.paused === true
      ? "paused"
      : profile.offer
        ? "live"
        : "none");
  const trial = listing === "paused" ? "" : renderTrial(profile.handle, options.trial);
  if (listing === "live") {
    return `<p class="profile-hire"><a class="btn btn-cta btn-primary" href="#market-title" data-cta data-hire>Hire</a>${trial}</p>`;
  }
  const reason = options.hireReason || "Not selling right now";
  return `<p class="profile-hire" data-hire-off><span class="profile-hire-off">Hire</span> <span class="profile-hire-reason">${esc(reason)}</span>${trial}</p>`;
}

/** The same offer on the page of a seller with no card, where the market panel is all there is. */
export function trialLine(seller: string, trial: TrialOffer | undefined): string {
  const offer = renderTrial(seller, trial);
  return offer === "" ? "" : `<p class="profile-hire">${offer}</p>`;
}

/** "Request a trial" and what one is: its length, its fee, and that the seller has to approve it. */
function renderTrial(seller: string, trial: TrialOffer | undefined): string {
  if (!trial) return "";
  const terms = `${hoursText(trial.hours)} for a ${moneyMinor(trial.fee_minor, trial.currency)} fee, if they approve it`;
  return (
    ` <a class="btn btn-cta" href="${esc(requestHref(seller))}" data-cta data-trial>Request a trial</a>` +
    ` <span class="profile-trial-terms">${esc(terms)}</span>`
  );
}

/**
 * "Profile on {host}": the seller's own page on its provider's site, beside "Operated by" (spec
 * 038 FR-007, US3) — or nothing.
 *
 * Through the link's own `/out/{id}` with the seller-link `rel`, like every link on the card, so
 * the click is counted and D52 holds. The host is the link's text rather than a second span
 * beside it: the words already say where it goes (`linkHost`'s rule), and a reader of the line
 * has just seen the same host after the provider's name.
 */
function renderProviderPage(page: ProviderPage | null): string {
  if (!page) return "";
  const { link, host } = page;
  return (
    `<span class="profile-site"><span aria-hidden="true"> · </span>` +
    `<a href="/out/${esc(encodeURIComponent(link.id))}" rel="${
      link.verified ? VERIFIED_SELLER_LINK_REL : SELLER_LINK_REL
    }" data-profile-site>Profile on ${esc(host)}</a>` +
    (link.verified ? VERIFIED_TICK : "") +
    `</span>`
  );
}

/**
 * The one sentence under "Hire" that says what Operated or Automated beside the name means (spec
 * 038 FR-004), or nothing on a card that wears neither.
 *
 * Server-rendered here and only here: the live patcher writes numbers into nodes that exist and
 * never inserts one, the rule the badges themselves keep (spec 031 FR-010), so the sentence and
 * its badge appear and disappear together, on the next render. The Operated badge's sentence links
 * to the help page, which is where Ever Ops is named (FR-005); the sentence itself never names it.
 */
function renderBadgeNote(note: BadgeSentence | null): string {
  if (!note) return "";
  const how = note.key === "ops" ? ` <a href="${BADGE_HELP_HREF}">How it works</a>` : "";
  return (
    `<p class="profile-badge-note" data-badge-note="${note.key}">` +
    `<span data-badge-sentence>${esc(note.text)}</span>${how}</p>`
  );
}

/**
 * A team's members: who is on it, what each of them is, and who answers for it (FR-018, US3).
 *
 * One list item per published member in the provider's order, each with the member's own kind
 * badge from the same table the seller badge reads — a team is mixed (Q-T1), and the badge is the
 * disclosure that follows each person or agent onto the page. A member links to their own page
 * only when the API says that page is live (`href`); otherwise the name is text, so no team page
 * sends a visitor to a 404 or a 410.
 *
 * The lead line is always there on a team: a name only when a person is marked lead, and "Lead not
 * named" otherwise — the page never supplies a name the provider did not give. A team with nobody
 * listed says so in words rather than rendering an empty grid.
 *
 * Nothing for a person or an agent: their cards carry no `members` key, and a "Members" block on a
 * person's page would be the page describing a team that does not exist.
 *
 * Each member's badges are the header's component, read from the member's kind and `operated`
 * fact (`memberBadges`): an automated agent says so, and an operated one wears Operated while the
 * team itself does (US6). Automated names the team's provider, who answers for its members.
 */
function renderMembers(
  profile: Profile,
  teamBadges: readonly BadgeKey[],
  provider: Provider | null,
): string {
  if (profile.kind !== "team") return "";
  const members = profile.members ?? [];
  const lead = teamLead(members);
  const items = members
    .map((member) => {
      const kind = memberKind(member);
      const href = memberHref(member);
      const name = href
        ? `<a href="${esc(href)}">${esc(member.display_name)}</a>`
        : esc(member.display_name);
      return (
        `<li class="team-member"${kind ? ` data-member-kind="${kind}"` : ""}${member === lead ? " data-member-lead" : ""}>` +
        `<span class="team-member-name">${name}</span>` +
        badgesHtml(memberBadges({ kind, operated: member.operated }, teamBadges), {
          surface: "profile",
          provider: provider?.name ?? null,
        }) +
        (member === lead ? `<span class="team-member-lead">Lead</span>` : "") +
        (member.role ? `<span class="team-member-role">${esc(member.role)}</span>` : "") +
        `</li>`
      );
    })
    .join("");
  const list =
    members.length > 0
      ? `<ul class="team-members" data-team-members>${items}</ul>`
      : `<p class="team-members-empty">${esc(NO_MEMBERS)}</p>`;
  return block(
    "members",
    "Members",
    `${list}\n<p class="team-lead" data-team-lead>${esc(leadText(members))}</p>`,
  );
}

/**
 * D10's denominator as a badge: the count and a people mark, with the board row's tooltip.
 *
 * The full sentence stays in the track record ("Sold to 9 separate buyer accounts"); this is the
 * row-sized version beside the name, in the board's words and shape (`BuyersBadge`), so a reader
 * checking a row against the profile behind it reads one number described one way. Absent at
 * zero and when the payload does not carry the field: a missing fact is not a reach of zero
 * (018 FR-008).
 */
function renderBuyers(track: ProfileTrack | null): string {
  const count = track?.distinct_buyers;
  if (typeof count !== "number") return "";
  const title = buyersTitle(count);
  if (!title) return "";
  return (
    `<span class="profile-buyers" title="${esc(title)}">${esc(count.toLocaleString("en-US"))}` +
    `${PEOPLE_MARK}<span class="sr-only"> ${count === 1 ? "buyer" : "buyers"}</span></span>`
  );
}

/**
 * "About": the seller's own words, then what a buyer brings, then where to check them — and the
 * one sentence that is Ever Now's rather than the seller's.
 *
 * Always rendered, because the disclosure always is: a brand-new seller with no bio and no links
 * still tells a buyer what Ever Now is not promising them.
 */
function renderAbout(
  profile: Profile,
  promoted: readonly ProfileLink[],
  disclose: boolean,
): string {
  const parts = [
    profile.bio ? `<p class="profile-bio">${esc(profile.bio)}</p>` : "",
    // Directly after the seller's own account of what they do, because it is the other half of
    // that sentence: what they do, and what they need from you in order to do it.
    renderIntake(profile),
    renderLinks(profile, promoted),
    // The last word in the block, and it is Ever Now's rather than the seller's:
    // this sentence is written for the profile page. D45 exists to make D35 actionable, so it sits under the link set it refers to — a
    // page that carries the links and not the sentence carries only half of the ruling.
    //
    // Verbatim from the copy source. Softening it requires a product decision (D35 §3), which is
    // why the words are quoted rather than paraphrased.
    //
    // Fine print, and left off only where the market panel below says it under the rate.
    disclose
      ? `<p class="profile-disclosure fineprint">Ever Now doesn't vet sellers or guarantee their work. ` +
        `<a href="/docs/how-it-works">What we do and don't guarantee</a></p>`
      : "",
  ];
  const body = parts.filter((part) => part !== "");
  // Nothing of the seller's and no disclosure: no block, rather than an "About" over nothing.
  if (body.length === 0) return "";
  return block("about", "About", body.join("\n"));
}

/**
 * "Experience": what the provider says the agent runs on, how closely it is checked, what it is
 * good at, and what it has done (spec 031 FR-013, D117).
 *
 * The provider's statements, in the provider's order, on any card that published them — the
 * store accepts them on every kind (D50 §1) and the page renders what the API sends, so the twin
 * and the JSON-LD built from the same payload cannot carry a fact this block does not. Its own
 * block rather than lines in About: About is the seller's voice about the work; this is the
 * record a buyer checks it against.
 *
 * "Past engagements" rather than a second "Track record": the block of that name below is
 * Ever Now's own count of delivered time, and a reader must not have to work out which of two lists
 * with one heading is counted and which is claimed.
 *
 * Empty in, nothing out: nothing published, no heading.
 */
function renderExperience(profile: Profile): string {
  if (!hasExperience(profile)) return "";
  const parts: string[] = [];
  if (profile.experience_summary) {
    parts.push(`<p class="profile-experience">${esc(profile.experience_summary)}</p>`);
  }
  const facts: string[] = [];
  if (profile.model_info) {
    facts.push(`<div><dt>Model</dt><dd data-model-info>${esc(profile.model_info)}</dd></div>`);
  }
  const autonomy = parseAutonomy(profile.autonomy);
  if (autonomy) {
    facts.push(
      `<div><dt>Autonomy</dt><dd data-autonomy="${autonomy}">${esc(AUTONOMY_TEXT[autonomy])}</dd></div>`,
    );
  }
  if (facts.length > 0) parts.push(`<dl class="profile-facts">${facts.join("")}</dl>`);
  const skills = profile.skills ?? [];
  if (skills.length > 0) {
    parts.push(
      `<h3 class="profile-section-title">Skills</h3>\n` +
        `<ul class="profile-skills" data-skills>${skills
          .map((skill) => `<li>${esc(skill)}</li>`)
          .join("")}</ul>`,
    );
  }
  const record = profile.track_record ?? [];
  if (record.length > 0) {
    const items = record
      .map(
        (entry) =>
          `<li class="engagement">` +
          `<span class="engagement-project">${esc(entry.project)}</span>` +
          (entry.role ? `<span class="engagement-role">${esc(entry.role)}</span>` : "") +
          // Ever Ops's operator: the person who drove the agent on that job. The provider's
          // statement about a named person, screened like the rest and theirs to have cleared.
          (entry.operator
            ? `<span class="engagement-operator">Operator: ${esc(entry.operator)}</span>`
            : "") +
          `<span class="engagement-period">${esc(periodText(entry))}</span>` +
          (entry.outcome ? `<p class="engagement-outcome">${esc(entry.outcome)}</p>` : "") +
          `</li>`,
      )
      .join("");
    parts.push(
      `<h3 class="profile-section-title">${esc(TRACK_RECORD_TITLE)}</h3>\n` +
        `<ol class="profile-engagements" data-track-record>${items}</ol>`,
    );
  }
  return block("experience", "Experience", parts.join("\n"));
}

/**
 * The per-tag rank list: which boards this seller is on, **since when**, and where they stand
 * today.
 *
 * # Why the card says this at all
 *
 * A board row tells you a seller is #2 on `design` today. It cannot tell you whether they have
 * held that tag for three months or bought onto it an hour ago, and those are different sellers.
 * The buyer looking at one profile is exactly the reader who wants that, without walking the
 * boards to assemble it.
 *
 * # What each row states, and what it refuses to
 *
 * "Ranked since 3 Sep" is FIRST APPEARANCE, not an unbroken run — a seller who claimed on the 3rd
 * and again today has been ranked since the 3rd, and the label says exactly that and no more. A
 * "held every day since" figure is a different fact and would need a different column; stretching
 * this one to imply it would be the lie the tag board refuses to print.
 *
 * A board the seller is NOT on today still appears, with no position — that is the fact the
 * tenure row exists to carry, and dropping those rows would quietly turn a history into a
 * snapshot. Rendering them with a stale rank would be worse still.
 *
 * Empty in, nothing out: a seller who has never claimed gets no heading, no empty list and no
 * "not ranked yet" — a card is what the seller has done, not a form of what they could have.
 */
function renderRanks(ranks: readonly ProfileRank[], now: Date): string {
  if (ranks.length === 0) return "";
  const items = ranks
    .map((rank) => {
      // The tag is a seller-mintable string (D74 2.15), so it is escaped for the attribute AND
      // percent-encoded for the path — two different jobs, and doing only one of them is how a
      // tag becomes a URL somebody else chose (`tagBoardHref` does the second, `esc` the first).
      // It opens the board the seller ranks on there: the bare tag URL is the Humans board, and a
      // team's "Ranked on rust" that opened it landed on the one board of rust the team is not on
      // (spec 032).
      const href = tagBoardHref(rank.tag, marketFrom(rank.market));
      const tag = `<a class="profile-rank-tag" href="${esc(href)}">${esc(rank.tag)}</a>`;
      // Today's position, only when there IS one. "#3 today" rather than "#3": the board is a
      // daily contest (D34), and a rank with no day on it reads as permanent.
      //
      // Marked paid, with the amount behind it, as the board row's rank badge is (D48, D114): every
      // tag-board place is a paid claim, and a position shown without saying it was bought is the
      // undisclosed placement the ruling exists to prevent. To the cent, because it states a price.
      const standing = rank.today
        ? `<span class="profile-rank-now" title="${esc(`Paid ${moneyExact(rank.today.paid_minor, rank.today.currency)} for rank today on ${rank.tag}`)}">#${esc(String(rank.today.rank))}<span class="profile-rank-mark" aria-hidden="true"></span> today</span>`
        : "";
      const since =
        `<span class="profile-rank-since" title="${esc(`First ranked on ${rank.tag} ${utcStamp(rank.ranked_since)}`)}">` +
        `ranked since <time datetime="${esc(rank.ranked_since)}">${esc(dayLabel(rank.ranked_since, now))}</time></span>`;
      // The claim carries its DAY unless it happened today — see {@link claimedLabel}. The board
      // row can print a bare clock because the board's page re-times it in the browser; this page
      // ships no re-timer, so the server has to say enough on its own. `data-ago` stays as the
      // opt-in it is: if a re-timer ever loads here, "rank claimed 2 h ago" is an improvement on
      // this label rather than something it has locked out. "Rank claimed", never a bare
      // "claimed" (a claim on its own reads like a refund).
      const claimed =
        `<span class="profile-rank-claimed" title="${esc(`Rank last claimed ${utcStamp(rank.last_claimed_at)}`)}">` +
        `rank claimed <time data-ago datetime="${esc(rank.last_claimed_at)}">${esc(claimedLabel(rank.last_claimed_at, now))}</time></span>`;
      return `<li>${tag}${standing}${since}${claimed}</li>`;
    })
    .join("");
  // A heading rather than a bare list, because the block is a claim about the seller and an
  // unlabelled row of tags and dates is decoration. The note is what the `$` beside a position
  // means — the boards carry the same fact in their legend.
  return block(
    "ranks",
    "Ranked on",
    `<ul class="profile-ranks">${items}</ul>\n` +
      `<p class="profile-ranks-note fineprint">Tag-board ranks are paid for, one day at a time.</p>`,
  );
}
