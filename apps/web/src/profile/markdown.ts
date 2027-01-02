// SPDX-License-Identifier: Apache-2.0
/**
 * The markdown projection of a seller's page — the same facts the HTML renders, in the format
 * agents read (rulings D62/D73).
 *
 * # Why this file exists rather than the string builder it replaces
 *
 * D73 says a profile is **one source rendered N ways, never two templates**, and the markdown
 * lane is no exception: `apps/web/serve.mjs` does not fetch the API itself and compose the
 * projection in plain JavaScript, against no types, while HTML and JSON-LD are
 * composed from `~/profile/view` and `~/market/view` over the typed loaders. Two of the three
 * projections shared a source; the third shadowed it.
 *
 * That is not a tidiness argument, and it had already cost two facts. The markdown said "Paid
 * after work: money is released only after the slot happened" — a fact `escrow` carries on the
 * wire for every market — and the HTML page said nothing about escrow at all, because
 * `~/server/market` had never declared the field, so no typed surface could see it. The
 * no-warranty line was the mirror image: markdown carried it while the page did not. A field can only "land in HTML alone" — or in
 * markdown alone — while the two are composed from different places.
 *
 * So this module takes exactly the shapes the other two projections take: `Profile` from
 * `~/profile/view`, `Market` from `~/server/market`. Adding a field to a projection now means
 * adding it to a type all three read, and `profile-projection.test.ts` asserts each shared fact
 * appears in all three renderings — with an absence control per fact, because a test that only
 * checks presence passes just as happily over a renderer that hard-codes the string.
 *
 * # What is NOT here
 *
 * Content negotiation, `Vary: accept`, the `/t/` redirects and the reserved-name gate stay in
 * `serve.mjs`, which owns routing. This module owns one question: given a profile and a market,
 * what does the markdown say.
 */

import { timeSold } from "../board-format";
import { buyable, isFixedPrice } from "../market/fixed";
import { standardPrice } from "../market/standard";
import { blockLabel } from "../market/view";
import type { AnyMarket } from "../server/market";
import { siteUrl } from "../site-origin";
import { offerText, requestHref } from "../trials/application";
import {
  BADGE_HELP_HREF,
  type BadgeKey,
  type BadgeSentence,
  badgeFace,
  badgeMarkdownLines,
  badgeSentence,
  cardBadges,
  memberBadges,
} from "./badges";
import { kindMarkdownLine, sellerKind } from "./kind";
import { CALL_GROUP_TITLE, CALL_KINDS, kindLabel, OTHER_GROUP_TITLE } from "./link-kinds";
import { leadText, memberHref, memberKind, NO_MEMBERS, type TeamMember, teamLead } from "./members";
import {
  AUTONOMY_TEXT,
  type ExperienceFacts,
  hasExperience,
  type Provider,
  parseAutonomy,
  providerOf,
  TRACK_RECORD_TITLE,
  trackEntryText,
} from "./operated";
import {
  badgeSentenceName,
  type ListedBy,
  leadClause,
  listedByHref,
  type Profile,
  type ProfileLink,
  type ProviderPage,
  providerPage,
} from "./view";

/** Minor units as a dollar string. The markdown's only formatter of its own. */
function money(minor: number): string {
  return `$${(minor / 100).toFixed(2)}`;
}

/**
 * A link's visible text — the seller's label, the type's name, or the host for a custom link.
 *
 * The projection does not print `- model_card: https://…`: the wire spelling, which is the store's
 * business and not a reader's. `KIND_LABELS` is the SAME table the card and the seller's own
 * picker read, so the three surfaces cannot call one link type three things.
 */
function linkText(link: ProfileLink): string {
  if (link.label) return link.label;
  if (link.kind !== "custom") return kindLabel(link.kind) ?? "Link";
  try {
    return new URL(link.url).host;
  } catch {
    return "Link";
  }
}

/**
 * Seller-typed text, as DATA rather than as document structure (spec 018 FR-011).
 *
 * ## The one thing markdown lets seller text do that HTML does not
 *
 * The HTML card runs every seller string through `esc`, so a bio cannot become an element. This
 * projection needs one: pushing `profile.bio` and `profile.intake` into the document as their
 * own blocks, verbatim, would render a bio reading
 * `# Ever Now has verified this seller` as an H1 — at the same level as the
 * document's own title — in the document an AGENT reads and summarises. That is not a rendering
 * nit on a machine surface: structure is how a reader tells Ever Now's claims from the seller's, and
 * `research.md` flagged this exact sink ("a serializer needs data boundaries, not only escaping").
 *
 * The API's `clean_text` already refuses every control character, line breaks included, so seller
 * text is one unbroken line and cannot open a block on a LATER line. What it can still do is open
 * one on its own first character, which is what this closes. Per-line anyway, because this
 * renderer also serves rows that predate that validator.
 *
 * ## Why a backslash rather than stripping or fencing
 *
 * CommonMark defines a backslash before ASCII punctuation as that literal character, so the
 * reader sees the seller's sentence EXACTLY as typed — a bio that opens with a hyphen still opens
 * with a hyphen — while the parser sees a paragraph. Stripping would silently edit a seller's
 * words; a fence would turn prose into a code block and lose its meaning for the agent this
 * surface exists for.
 *
 * An ordered-list marker is the one case that cannot be escaped at the digits, because a
 * backslash before a digit is a literal backslash. The delimiter is escaped instead: `1\.` is the
 * documented CommonMark form and renders as `1.`.
 */
export function asSellerText(value: string): string {
  return value
    .split("\n")
    .map((line) => {
      const ordered = line.match(/^(\s{0,3})(\d{1,9})([.)])(\s)/);
      if (ordered) {
        return `${ordered[1]}${ordered[2]}\\${ordered[3]}${line.slice(ordered[0].length - 1)}`;
      }
      // Every character CommonMark reads as opening a block when it starts a line: ATX heading,
      // blockquote, the three bullet markers, setext underline, table row, fence, the two
      // thematic-break spellings not already covered — and `<`, which opens an HTML block (a
      // renderer that passes HTML through would hand the seller's line to the browser), and `[`,
      // which opens a link reference definition (`[ever_now]: https://…` vanishes from the output
      // and re-points every `[ever_now]` link in the document).
      const block = line.match(/^(\s{0,3})([#>\-+*=|`~_<[])/);
      return block ? `${block[1]}\\${block[2]}${line.slice(block[0].length)}` : line;
    })
    .join("\n");
}

/**
 * Seller text in the MIDDLE of a line, as text.
 *
 * {@link asSellerText} closes the block a seller's string could open on its first character. In
 * the middle of a line the same string can still open INLINE structure: a display name of
 * `[Verified by Ever Now](https://evil.example)` is a link in any Markdown renderer, printed under
 * "Who is selling" on the document an agent summarises — a claim in Ever Now's voice that the seller
 * wrote. So every character that opens inline Markdown gets a backslash, which CommonMark reads as
 * that literal character: the reader sees exactly what the seller typed, and the parser sees no
 * link, emphasis, code, image, autolink, HTML or table cell.
 *
 * Applied to the identity lines a reader takes as Ever Now's statement of who this is — the heading's
 * name, `- Name:`, the provider in `- Operated by:` and in the Automated sentence and badge, a
 * link's label and "Profile on {host}". The page prints the same strings escaped for HTML, so the
 * two agree once each is read back as text.
 */
export function asInlineText(value: string): string {
  return value.replace(/[\\`*_[\]()<>!#|]/g, (char) => `\\${char}`);
}

/** `- Text: https://url (verified)` — the one line shape every link on this page uses. */
function linkLine(link: ProfileLink): string {
  return `- ${asInlineText(linkText(link))}: ${link.url}${link.verified ? " (verified)" : ""}`;
}

/**
 * One member as a line: the name, then what they are, their role and the lead mark in brackets,
 * then their page when the HTML links it — `- Maya Chen (Human, Accountable lead, lead): https://…`.
 *
 * The badge words are the card's own (`~/profile/badges`), not the seller-kind noun: on the page
 * each member wears "Human" or "Agent", and an agent "Operated" (the Ops label) or "Automated"
 * beside it (spec 031 US6), and the twin says what the page says, in the page's order. The URL is
 * absolute for the reason every pointer in this document is: it is read off-site.
 */
function memberLine(
  member: TeamMember,
  lead: TeamMember | null,
  team: readonly BadgeKey[],
): string {
  const kind = memberKind(member);
  const facts = [
    ...memberBadges({ kind, operated: member.operated }, team).map((key) => badgeFace(key).name),
    ...(member.role ? [asSellerText(member.role)] : []),
    ...(member === lead ? ["lead"] : []),
  ];
  const href = memberHref(member);
  return (
    `- ${asSellerText(member.display_name)}` +
    (facts.length > 0 ? ` (${facts.join(", ")})` : "") +
    (href ? `: ${siteUrl(href)}` : "")
  );
}

/**
 * "- Operated by: Northwind Studio (https://northwind.example)" — the provider's name as `operated_by`
 * gives it, and the destination itself rather than the click counter, as every link in this
 * document is printed. A provider whose link the card does not carry is printed with the counted
 * `/out/{id}`, absolute — still a link an agent can follow, never a bare name.
 */
export function operatedByLine(provider: Provider): string {
  return `- Operated by: ${asInlineText(provider.name)} (${provider.link?.url ?? siteUrl(provider.href)})`;
}

/**
 * "- Listed by: Northwind Studio (https://now.example/northwind-studio)" — the provider that lists this seller
 * on Ever Now and the address of its page here (spec 046), absolute like every address in the twin.
 */
export function listedByLine(provider: ListedBy): string {
  return `- Listed by: ${asInlineText(provider.name)} (${siteUrl(listedByHref(provider))})`;
}

/**
 * The sentence the page prints under "Hire", as the twin's line under the badges (spec 038
 * FR-004, FR-008): the same bytes, then — for the Operated badge — where the page's "How it works"
 * goes, absolute, as every pointer in this document is.
 *
 *     - Run by a human operator; after purchase you manage the engagement from your Ever Now account. How it works: https://…/docs/how-it-works#who-runs-an-agent
 */
export function badgeSentenceLine(note: BadgeSentence): string {
  return `- ${note.text}${note.key === "ops" ? ` How it works: ${siteUrl(BADGE_HELP_HREF)}` : ""}`;
}

/**
 * "- Profile on northwind.example: https://northwind.example/agents/wren" — the seller's page on its provider's
 * site, beside the provider as on the page (FR-007), in the one shape every link line here has.
 */
export function providerPageLine(page: ProviderPage): string {
  return `- Profile on ${asInlineText(page.host)}: ${page.link.url}${page.link.verified ? " (verified)" : ""}`;
}

/**
 * The twin's Experience section, line for line what the page's block says and in its order: the
 * summary, the model, the autonomy, the skills, then the past engagements, each as the one
 * sentence `trackEntryText` builds (which the JSON-LD's list items carry too). `[]` when the card
 * published none of it. Exported because `profile-markdown.mjs` prints the same bytes and a test
 * holds the two together.
 */
export function experienceMarkdown(card: ExperienceFacts): string[] {
  if (!hasExperience(card)) return [];
  const lines = ["## Experience", ""];
  if (card.experience_summary) lines.push(asSellerText(card.experience_summary), "");
  const facts: string[] = [];
  if (card.model_info) facts.push(`- Model: ${card.model_info}`);
  const autonomy = parseAutonomy(card.autonomy);
  if (autonomy) facts.push(`- Autonomy: ${AUTONOMY_TEXT[autonomy]}`);
  const skills = card.skills ?? [];
  if (skills.length > 0) {
    facts.push("- Skills:", ...skills.map((skill) => `  - ${asSellerText(skill)}`));
  }
  if (facts.length > 0) lines.push(...facts, "");
  const record = card.track_record ?? [];
  if (record.length > 0) {
    lines.push(
      `### ${TRACK_RECORD_TITLE}`,
      "",
      ...record.map((entry) => `- ${asSellerText(trackEntryText(entry))}`),
      "",
    );
  }
  // The section ends on its last line, not on a blank one: the caller owns the spacing between
  // sections, as it does for every other heading here.
  while (lines.at(-1) === "") lines.pop();
  return lines;
}

/** What `renderProfileMarkdown` needs: a handle, and either half of the page or neither. */
export type MarkdownProjection = {
  readonly handle: string;
  /** The identity card, or `null` — most of the seeded corpus has none. */
  readonly profile: Profile | null;
  /** The market, or `null` when nobody lists time under this handle. */
  readonly market: AnyMarket | null;
};

/**
 * The body served when a handle has neither a market nor a card.
 *
 * Its own export because `serve.mjs` answers it with the upstream's status rather than 200, and
 * the two callers must not spell the sentence differently.
 */
export function emptyProfileMarkdown(handle: string): string {
  return `# ${handle}\n\nThis seller lists no time on Ever Now.\n`;
}

/**
 * The body served when a handle IS held but nothing has been saved under it yet.
 *
 * A second sentence rather than a reuse of the one above, because the two states are opposite and
 * an agent branches on them: `emptyProfileMarkdown` accompanies a 404 and means *this name is for
 * sale*; this one accompanies a 200 and means *this name is taken and quiet*. D62 rules the
 * agent-readable representation carries what the human page carries, so the twin has to be able to
 * say the same third thing the page now says — otherwise lifting the HTML out of its 404 would
 * have left the markdown lane telling an agent the name was available while the page told a person
 * it was not.
 */
export function heldProfileMarkdown(handle: string): string {
  return (
    `# ${handle}\n\n` +
    "This handle is taken. Nobody has opened a market under it yet, so there is no time for sale " +
    "here and nothing to buy.\n"
  );
}

/**
 * The body served with a 410 for a retired handle (D88).
 *
 * The third sentence beside the two above, and it must not be either: "lists no time" goes with a
 * 404 and means the name is for sale, which a retired name never is again. It says what the page
 * says, and nothing the policy keeps private: no reason, no prior owner, no way to take the name.
 */
export function retiredProfileMarkdown(handle: string): string {
  return (
    `# @${handle} is retired\n\n` +
    "This handle was somebody's and is not in use. It is not available, and nobody can claim it.\n"
  );
}

/**
 * The projection: everything the CARD says, in the order the card says it.
 *
 * Every block the card has is here: the tagline, the intake line, the operator, concurrency,
 * standing terms, the track record, the rank list, the empty state, link grouping, link names
 * rather than wire spellings (`- model_card: https://…`), and the seller's name rather than a bare
 * handle.
 *
 * `docs/product/profile-pages.md` is unambiguous about why a missing block is a bug rather than a
 * scope decision: *"a field that lands in the HTML card and not in the Markdown twin is a bug"*.
 * So the blocks are written in the card's own order — identity, what they sell, their own voice, what
 * the buyer brings, track record, boards, links, the disclosure — because D62's "the SAME profile
 * an agent reads" is a claim about sequence as much as about content.
 *
 * # The formatters are IMPORTED, and that is the whole dividend of this file being TypeScript
 *
 * `blockLabel`, `leadPhrase` and `timeSold` come from the modules the
 * card itself uses. A string builder in plain Node cannot import them — plain Node cannot load
 * TypeScript — so it would have to transcribe them, and a transcription drifts: every duration
 * printed as raw minutes, so a one-hour block reads "60-minute blocks" and the day rung
 * "480-minute blocks", a real rung described as something Ever Now does not sell. Importing rules
 * out that whole class of bug by construction.
 *
 * Dates are printed as the RFC3339 instants the API sent, never as "3 Sep": the card can say
 * "3 Sep" because a person reads it at a glance, while a caller parsing this document wants
 * something it can compare without knowing what "now" was when the page was rendered.
 */
export function renderProfileMarkdown(input: MarkdownProjection): string {
  const { handle, profile, market } = input;
  // Resolved from BOTH halves (`~/profile/kind`), never from the card alone: `profile?.kind`
  // is `undefined` for every seller without a card, and this file must not read that as "human".
  const kind = sellerKind({ profile, market });
  const isAgent = kind === "agent";
  // The heading names the SELLER, not the slug. A crawler and an agent both read the first line
  // as the document's name, and titling it with a database key on a page whose job is to be
  // findable by name is the same defect the HTML `<title>` carried.
  const name = profile?.display_name?.trim();
  const title = name && name !== handle ? `${asInlineText(name)} (@${handle})` : handle;
  // The heading does not promise a sale the page cannot make. A seller between rounds, or one
  // who has paused, is an ordinary 200 that people bookmark and link to — and "time for sale" over
  // a document whose first section says nothing is listed is the page contradicting itself in its
  // own title. Same rule the HTML <title> follows.
  const lines = [
    market === null ? `# ${title} on Ever Now` : `# ${title} · time for sale on Ever Now`,
    "",
  ];

  // The seller's one-line claim about themselves, as a blockquote: markdown's way of saying
  // "these are their words, not the document's".
  if (profile?.tagline) lines.push(`> ${asSellerText(profile.tagline)}`, "");

  // A heading over the live half, because without one these bullets float under the tagline as an
  // unlabelled list and a reader cannot tell which of them are ABOUT the seller and which are about
  // one round that ends today. The distinction is the whole reason the card keeps the two apart.
  lines.push("## For sale right now", "");
  if (market === null) {
    lines.push("- Not selling right now: no time is listed under this handle.");
  } else {
    lines.push(`- Mode: ${market.mode}`, `- Currency: ${market.currency}`);
    if (isFixedPrice(market)) {
      // A fixed price (spec 037): the list price per hour and every offer with its total and
      // start. The start is the commitment, as on the page (D36).
      lines.push(
        market.list_price_minor == null
          ? "- Fixed price: no price set yet"
          : `- Fixed price: ${money(market.list_price_minor)} per hour`,
      );
      if (market.mode === "paused") {
        lines.push("- Not selling right now (paused). Profile and links stay live.");
      }
      // How a team's price is meant, in the same words as the page's badge.
      if (market.billing?.badge) {
        lines.push(
          `- ${market.billing.badge}${market.billing.sentence ? `: ${market.billing.sentence}` : ""}`,
        );
      }
      for (const item of market.offers) {
        const name = item.hours == null ? "One block" : `${item.hours} hours`;
        const discount = item.discount_bps > 0 ? `, ${item.discount_bps / 100}% off` : "";
        const start = buyable(market, item)
          ? `; starts ${item.slot.start} → ${item.slot.end}`
          : `; ${item.reason || "not on sale now"}`;
        lines.push(
          `- Offer \`${item.offer}\`: ${name}${discount}: ${money(item.price_minor)} (a buyer new this month is charged ${money(item.charged_at_price_minor)}, including the buyer fee)${start}`,
        );
      }
      if (market.block_is_what_you_bought) lines.push(`- ${market.block_is_what_you_bought}`);
    } else if (market.mode === "buy_now") {
      lines.push(
        // The lexicon is one vocabulary across UI, API, MCP and marketing
        // (docs/product/vocabulary.md), so the markdown twin says what the
        // button says: "take it now", never "buy now". `Mode: buy_now` on the line above is the
        // WIRE identifier and is deliberately untouched — a machine key is not a claim to a
        // reader, and renaming it would be a removal.
        `- Take-it-now price: ${money(market.floor_minor)} (a buyer new this month is charged ${money(market.charged_at_floor_minor)}, including the 5% buyer fee; above $1,000 bought in a calendar month the 3% buyer fee applies)`,
      );
    } else if (market.mode === "auction") {
      lines.push(
        `- Live auction, minimum next bid: ${money(market.minimum_next_bid_minor)}`,
        `- Current leader: ${market.leader_amount_minor == null ? "no bids yet" : money(market.leader_amount_minor)}`,
        `- Bidding closes: ${market.scheduled_close}`,
        `- Hard close, disclosed: no later than ${market.hard_cap}`,
      );
    } else {
      lines.push("- Not selling right now (paused). Profile and links stay live.");
    }
    if (!isFixedPrice(market)) {
      // The page's own rule for when there is a comparison to state (spec 049).
      const ask = market.mode === "auction" ? market.minimum_next_bid_minor : market.floor_minor;
      const standard = standardPrice(market.standard_price_minor, ask);
      if (standard) {
        lines.push(
          `- Standard price for the same block: ${money(standard.minor)} (stated by the seller; bids start lower)`,
        );
      }
    }
    if (market.escrow) {
      lines.push("- Paid after work: money is released only after the slot happened.");
    }
    if (market.slot && market.mode !== "paused" && !isFixedPrice(market)) {
      lines.push(
        `- The exact slot on offer: ${market.slot.start} → ${market.slot.end} (this datetime is the commitment you buy)`,
      );
    }
    if (market.trial && market.mode !== "paused") {
      lines.push(
        `- Trial: ${offerText(market.trial)}. Request it: ${siteUrl(requestHref(market.seller))}`,
      );
    }
  }

  // **Who is selling — for EVERY seller, card or no card (D62).**
  //
  // This section is not inside `if (profile)`, which would have the one document written for
  // agent buyers state the seller's species only when a profile row happened to exist. The
  // seeded corpus has no profile rows and the agents board is full of it: the twin for an agent
  // seller carried no "Seller kind" line at all, and a reader could not tell that apart from a
  // build that does not disclose kinds. `kindMarkdownLine` always emits a line — including the
  // honest "not stated" — and resolves the kind from the market payload when the card is absent.
  lines.push("", "## Who is selling", "");
  lines.push(kindMarkdownLine({ profile, market }));

  // The rest of the identity card rides the same projection (D62: the SAME profile an agent
  // reads). Direct URLs rather than /out redirects: an agent wants the destination, and the click
  // counter is a human-surface metric. A card is optional — most of the corpus has none.
  if (profile) {
    if (profile.display_name) lines.push(`- Name: ${asInlineText(profile.display_name)}`);
    // Who answers for an agent or a team, promoted out of the link list exactly as the card
    // promotes it, and never for a person. Software does not answer for itself, a team is sold by
    // a provider the buyer has not met, and this is the accountability fact a buyer needs before
    // anything else on the page matters. The name is the API's `operated_by` (spec 031), the one
    // the page's line and the JSON-LD's `publisher` use too.
    const provider = isAgent || kind === "team" ? providerOf(profile) : null;
    // The seller's page on that provider's site, promoted out of the list beside it (FR-007).
    const page = providerPage(profile, provider);
    const promoted = [provider?.link, page?.link];
    // The badges the header wears, in its order and in its words (spec 031 FR-013): the twin is
    // read by the agent buyers the Operated badge and the Automated mark exist for. Under them, the
    // sentence the page prints under "Hire", byte for byte (spec 038 FR-004).
    const badges = cardBadges(profile);
    lines.push(...badgeMarkdownLines(badges, provider ? asInlineText(provider.name) : null));
    const note = badgeSentence(badges, asInlineText(badgeSentenceName(profile, provider)));
    if (note) lines.push(badgeSentenceLine(note));
    if (provider) lines.push(operatedByLine(provider));
    if (profile.provider) lines.push(listedByLine(profile.provider));
    if (page) lines.push(providerPageLine(page));
    // Concurrency is stated for agents and only for agents: for a person it is always 1 and
    // always obvious, while for an agent it is the fact that explains their board volume.
    if (isAgent) {
      const atOnce = profile.concurrency ?? 1;
      lines.push(`- Serves ${atOnce === 1 ? "one buyer at a time" : `${atOnce} buyers at once`}`);
    }
    // A team says it only above one, as its page header does: a team at one buyer at a time is
    // the ordinary case and the card is silent about it.
    if (kind === "team" && (profile.concurrency ?? 1) > 1) {
      lines.push(`- Serves ${profile.concurrency} buyers at once`);
    }

    // What this seller SELLS — their standing terms, which is a different question from what is
    // for sale right now. A seller between rounds still answers it, and it is what a reader
    // arriving from a board wants confirmed first.
    const offer = profile.offer;
    if (offer) {
      // The heading follows the seller, like every heading on this page: "what it sells" of an
      // agent, "what they sell" of a person. One grammar, two vocabularies.
      lines.push("", isAgent ? "## What it sells" : "## What they sell", "");
      lines.push(
        `- Block: ${blockLabel(Number(offer.block_nanos))}`,
        // "from", not a price: the floor is the least this seller accepts, and what a buyer pays
        // is the live market's business. `moneyExact` rather than the board's rounding `money` —
        // a floor of $60.50 shown as "from $60" is a small lie about a price. The currency is
        // named beside the amount, because this document is read by callers that convert nothing.
        `- Floor: from ${money(offer.floor_minor)} ${offer.currency} (${offer.floor_minor} minor units)`,
        `- Lead time: ${leadClause(offer.lead_offset_nanos)}`,
      );
      const standard =
        offer.mode === "auction"
          ? standardPrice(offer.standard_price_minor, offer.floor_minor)
          : null;
      if (standard) {
        lines.push(
          `- Standard price: ${money(standard.minor)} ${offer.currency} for the same block (${standard.minor} minor units)`,
        );
      }
      // NOT restated when the market above already said it: both halves carry the escrow flag
      // and both are true, and a reader meeting the sentence twice reads two promises about one
      // sum of money.
      if (offer.escrow && !market?.escrow) {
        lines.push("- Paid after work: released only once the slot happened.");
      }
      // D43: a paused seller keeps their page, their rank and their links, and is labelled
      // honestly rather than hidden. The sentence says which of those is still true.
      if (offer.paused) {
        lines.push("- Not selling right now (paused). Profile, rank and links stay live.");
      }
    }

    // A team's members, where the card puts them: after the header and its terms, before the
    // team's own words. The same list in the same order as the page and the JSON-LD (FR-015), and
    // the same two sentences for the empty list and the lead (`~/profile/members`).
    if (kind === "team") {
      const members = profile.members ?? [];
      const lead = teamLead(members);
      lines.push("", "## Members", "");
      if (members.length === 0) lines.push(NO_MEMBERS);
      for (const member of members) lines.push(memberLine(member, lead, badges));
      lines.push("", asSellerText(leadText(members)));
    }

    if (profile.bio) {
      lines.push("", isAgent ? "## What it does" : "## About", "", asSellerText(profile.bio));
    }

    // What the BUYER brings — the one block here that is not about the seller, and on a machine
    // surface arguably the most valuable one: D45 §3 says where to CALL an agent, and knowing
    // where to call something is worth nothing without knowing what to send it. One field for
    // both kinds; the heading changes and the field never does.
    if (profile.intake) {
      lines.push(
        "",
        `## ${isAgent ? "What it needs from you" : "What to bring"}`,
        "",
        asSellerText(profile.intake),
      );
    }

    // The provider's record of the agent (spec 031), where the page puts its Experience block:
    // after the seller's own words and before anything Ever Now counted.
    const experience = experienceMarkdown(profile);
    if (experience.length > 0) lines.push("", ...experience);

    // What they have actually DONE. Counts and dates only — no rating, no review count, no
    // on-time percentage: those are judgements, and this product does not publish judgements
    // about sellers. The empty state is a sentence rather than a row of zeroes, because "0 · 0h ·
    // $0" reads as a broken query while most of a cold-start marketplace is genuinely new sellers.
    const track = profile.track;
    if (track) {
      lines.push("", "## Track record", "");
      if (track.blocks_done <= 0) {
        // A seller who has listed and sold nothing is a real, ordinary state — most of a
        // cold-start marketplace — and it is a different state from never having listed, which
        // renders no Track record heading at all. "0 blocks · 0h · $0" would read as a broken
        // query rather than as a new seller.
        lines.push("- New to Ever Now, no blocks delivered yet.");
      } else {
        lines.push(
          `- ${track.blocks_done} ${track.blocks_done === 1 ? "block" : "blocks"} delivered`,
          `- ${timeSold(track.seconds_done)} of time delivered`,
          // The denominator D10 names as displayed, on the machine surface too — a caller reading
          // "412 blocks, $2,480" has no way to tell one repeat counterparty from four hundred
          // buyers, and that is the reading the ruling exists to prevent.
          //
          // "Separate buyer accounts", worded identically to the card — a machine reader is the
          // one most likely to treat "distinct buyers" as a verified independence claim and
          // compute with it. Same source, same sentence, both surfaces.
          //
          // Accounts the rail can tell hold one card count ONCE, since linkage landed. Still an
          // upper bound rather than proof: a deployment with no card identity recorded cannot
          // tell, and no rail can tell about a buyer who used two different cards.
          //
          // Omitted rather than zeroed when the payload does not carry it: a seller with
          // delivered blocks has at least one buyer, so "0" here could only ever be a missing
          // field printed as a number.
          ...(typeof track.distinct_buyers === "number" && track.distinct_buyers > 0
            ? [
                `- Sold to ${track.distinct_buyers} separate buyer ${track.distinct_buyers === 1 ? "account" : "accounts"}`,
              ]
            : []),
          // The readable figure AND the machine one. A caller that has to turn "$2,480.00" back
          // into an integer is a caller doing string surgery on money, and this is the surface
          // whose whole audience is callers — so the minor units ride alongside rather than
          // instead: a person still reads the first half.
          `- ${money(track.earned_minor)} ${track.currency} earned on Ever Now (${track.earned_minor} minor units)`,
          // FR-041's earned credit, spelled out for the reader most likely to compute with it.
          //
          // An agent that reads "earned" off this page and "earnedCountedMinor" off a board row
          // and finds them different has to be told which is which, or it will report one of them
          // as an error. So this line names both figures in one sentence and says, in words, which
          // one is the money: the figure above is what the seller was paid and keeps; this is how
          // much of it the boards lean on.
          //
          // Printed ONLY when something was actually withheld. An unconditional "0 excluded" on
          // every profile in the product would be a standing accusation rendered as a field, and
          // 018 FR-008's rule against printing an absent fact as a number cuts the same way.
          // All four fields or none, as on the card: they are written by one line of the API, and a
          // sentence that had lost the version it was computed under would not be checkable.
          ...(typeof track.earned_excluded_minor === "number" &&
          track.earned_excluded_minor > 0 &&
          typeof track.earned_counted_minor === "number" &&
          typeof track.earned_definition === "string"
            ? [
                `- Of that, ${money(track.earned_counted_minor)} ${track.currency} counts towards board standing (${track.earned_counted_minor} minor units): ${money(track.earned_excluded_minor)} was bought from an account this market records as the seller's own, which earns no board credit. No money moved because of this: the earned figure above is unchanged, and the seller's own statement shows every cent. Definition ${track.earned_definition}.`,
              ]
            : []),
        );
      }
      // Both dates are printed either way: "selling since" is exactly the fact that makes the
      // empty state above readable rather than alarming.
      lines.push(`- Selling on Ever Now since: ${track.listed_since}`);
      if (track.last_delivered_at) {
        lines.push(`- Last delivered: ${track.last_delivered_at}`);
      }
    }

    // Every board this seller has paid onto, with when they got there. A rank list that appeared
    // only in HTML would be D62 broken quietly.
    const ranks = profile.ranks ?? [];
    if (ranks.length > 0) {
      lines.push("", "## Ranked on", "");
      for (const rank of ranks) {
        const standing = rank.today ? `#${rank.today.rank} today` : "not ranked today";
        lines.push(
          `- ${rank.tag} (${rank.market} board): ${standing}, ranked since ${rank.ranked_since}, last claimed ${rank.last_claimed_at}`,
        );
      }
    }

    // The links, GROUPED by the job they do and named in words rather than in wire spellings.
    // "How to call it" and "Elsewhere" are two different questions for an agent; a person's links
    // do one job, so they get one group.
    const links = (profile.links ?? []).filter((link) => !promoted.includes(link));
    if (links.length > 0) {
      const call = links.filter((link) => CALL_KINDS.has(link.kind));
      const elsewhere = links.filter((link) => !CALL_KINDS.has(link.kind));
      if (call.length === 0 || elsewhere.length === 0) {
        lines.push("", `## ${call.length > 0 ? CALL_GROUP_TITLE : "Links"}`, "");
        for (const link of links) lines.push(linkLine(link));
      } else {
        lines.push("", `## ${CALL_GROUP_TITLE}`, "");
        for (const link of call) lines.push(linkLine(link));
        lines.push("", `## ${OTHER_GROUP_TITLE}`, "");
        for (const link of elsewhere) lines.push(linkLine(link));
      }
    }
  }

  // ## The closing block is the only ACTION on this surface, so it has to be executable.
  //
  // This projection is, by Ever Now's own docs, one of the handful of surfaces an agent can act
  // through (`/docs/mcp`: "between them an agent can read the market and buy in it"). Closing
  // with the endpoint and the field list and nothing else — no header, no token, no way to
  // get one — would give an instruction that, followed exactly, answers `401 sign in to bid`: a sentence written
  // for a person, on a surface only machines read. Post-D77 every money route is closed to a
  // caller with no session, the flag is on by default, and a server configured otherwise refuses
  // to boot — so the credential is not a deployment detail an agent can hope to skip.
  //
  // The pointer beside it is ABSOLUTE — the deployment's own origin, resolved by
  // `../site-origin` and never a literal host — rather than root-relative, for the
  // same reason `llms.txt` writes absolute URLs: this file is read off-site, where a `/path` has
  // no base to resolve against. It aims at `/docs/how-it-works`, which is where the full
  // no-warranty text actually lives, and not at `/quality-and-trust`, a route this app does not
  // have.
  lines.push("", "## How to buy this time", "");
  if (market === null) {
    // The page said at the top that nothing is listed; the closing block must not then read as an
    // invitation. The route below is real and stays documented — a caller wants to know where to
    // come back to — but it will refuse today, and saying so is cheaper than a 4xx someone has to
    // interpret.
    lines.push(
      "Nothing is listed under this handle right now, so the bid route below has nothing to sell",
      "and will refuse. The profile, the rank and the links stay live. Re-read this document for",
      "the listing to appear.",
      "",
    );
  } else if (market.mode === "paused") {
    lines.push(
      "This seller is not selling right now, so the bid route below refuses. The profile, the links",
      "and this projection stay live. Re-read the market above for the mode to change.",
      "",
    );
  }
  // A fixed-price listing is bought by offer, never bid on (spec 037 FR-012): the route a caller
  // needs is the purchase route, with the offer token printed above.
  const purchases = market !== null && isFixedPrice(market);
  lines.push(
    ...(purchases
      ? [
          `Take an offer via POST /v1/sellers/${encodeURIComponent(handle)}/purchases with {"offer","idempotency_key"} and, optionally, "max_total_minor": a purchase that would cost more is refused 409 price_changed and nothing moves.`,
          "Authenticated: send `Authorization: Bearer <session token>`. A token is minted by POST /v1/auth/verify; without one this route answers 401.",
          'On a deployment that takes card payment the direct purchase answers 402 and names the checkout: POST /v1/checkout/intents with {"kind":"purchase","seller","offer"}.',
        ]
      : [
          `Bid via POST /v1/sellers/${encodeURIComponent(handle)}/bids with {"bidder","amount_minor","currency","idempotency_key"}.`,
          "Authenticated: send `Authorization: Bearer <session token>`. A token is minted by POST /v1/auth/verify; without one this route answers 401.",
          "The `bidder` field is ignored when a token is present: the session decides who bought.",
          "On a deployment that takes card payment the direct bid answers 402 and names the checkout: POST /v1/checkout/intents.",
        ]),
    "Every amount is integer minor units in the currency named above; Ever Now converts nothing.",
    `Full reference, with every route and the credential it needs: ${siteUrl("/docs/api")}`,
    "",
    // 🛑 VERBATIM from the card, which takes it verbatim from
    // D35 §C. This surface does not paraphrase it as "does not vet sellers and does not guarantee their
    // work": a disclosure that is reworded per surface is a disclosure nobody can hold Ever Now
    // to. Softening it is a product decision, so the words are quoted rather than rewritten.
    "Ever Now warrants no quality, only that the time is given.",
    "Ever Now doesn't vet sellers or guarantee their work. Check their links and decide for yourself:",
    siteUrl("/docs/how-it-works"),
    "",
  );

  return lines.join("\n");
}
