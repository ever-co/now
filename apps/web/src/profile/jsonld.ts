// SPDX-License-Identifier: Apache-2.0
/**
 * The JSON-LD projection of a seller (ruling D73).
 *
 * ## Why this is a module and not four lines inside the route
 *
 * D73's operative sentence is not "ship JSON-LD" — it is **"JSON-LD is emitted from the same
 * `PublicProfile` projection as the other three surfaces; a new field cannot land in HTML alone"**.
 * The ruling's whole cost argument rests on there being ONE type behind HTML, Markdown, MCP and
 * REST, with JSON-LD as a fourth projection of it rather than a fifth thing to maintain.
 *
 * A block built inline in `routes/[handle].tsx` from the MARKET payload alone, inside the market
 * branch, fails D73 in two ways:
 *
 *  1. A seller with a card and no listing — a real, ordinary state, and a 200 page — would emit
 *     **no structured data at all**, because the block would live under `Show when={market()}`.
 *  2. Everything the identity card actually says (the display name, whether this is a person or an
 *     agent, the bio, the verified links) would be **absent from the JSON-LD**, while the markdown
 *     projection carries all of it. Two surfaces, one profile, different content — which is
 *     exactly what "a new field cannot land in HTML alone" forbids.
 *
 * So the shape is derived here, from the same `Profile` the card renders and the same `Market` the
 * panel renders, and the route emits whatever this returns.
 *
 * ## Two rules the shape keeps
 *
 * - **`sameAs` carries VERIFIED links only.** `sameAs` is schema.org's identity claim — "this is
 *   the same entity as that URL" — and D58 already ruled that an unverified link may not make an
 *   identity claim (it is why the card gives `rel="me"` only to verified links). A seller-typed URL
 *   in `sameAs` would be Ever Now asserting, in machine-readable form, something no one checked.
 * - **An offer describes only what the page displays.** Money is minor units on the wire and is
 *   divided here at the last step before a string, like every other formatter in this app. A seller
 *   with NO listing carries no `offers` at all — there is nothing to describe. A **paused** seller
 *   carries one, marked `Discontinued`: D43 rule 4 keeps a paused seller on the boards *labelled
 *   honestly* rather than hidden, and `Discontinued` is schema.org's word for exactly that — time
 *   was sold here and is not being sold now. Dropping the offer would say the opposite thing, that
 *   this seller never sold time at all, and it would make the JSON-LD disagree with the page, which
 *   does render the paused panel. (`InStock` here would be the real lie: an offer nobody can take.)
 *
 * Held by `profile-view.test.ts` (shape, per field, with the absence controls) and
 * `e2e/profile-jsonld.spec.ts` (it is in the served HTML on both branches, and parses).
 */

import { buyable, isFixedPrice } from "../market/fixed";
import type { AnyMarket } from "../server/market";
import { profilePath, siteOrigin } from "../site-origin";
import { hoursText, offerText } from "../trials/application";
import { badgeNames, cardBadges, memberBadges } from "./badges";
import { KIND_SCHEMA_TYPE, type SellerKind, sellerKind } from "./kind";
import { memberHref, memberKind } from "./members";
import {
  AUTONOMY_TEXT,
  type ExperienceFacts,
  parseAutonomy,
  providerOf,
  TRACK_RECORD_TITLE,
  trackEntryText,
} from "./operated";
import type { Profile } from "./view";

/**
 * What a seller IS, in schema.org's vocabulary — or nothing, when nobody has said.
 *
 * The table itself lives in `~/profile/kind`, beside the badge the card renders and the noun the
 * markdown twin prints, so there is one answer to "human or agent" rather than four. What stays
 * here is the shape decision:
 *
 * **An unresolved kind emits no `@type` at all.** `kind === "agent" ? "SoftwareApplication" :
 * "Person"` would publish every seller the page cannot classify — every seller without a profile
 * card, i.e. the whole seeded corpus — to crawlers, agents and search engines as a `Person`. That
 * is a claim Ever Now has no basis for and, on the agents board, one it could disprove from its
 * own database.
 *
 * A provider node without `@type` is an entity this document declines to classify: the name and
 * the URL are facts, the species is not. Dropping the whole `provider` instead would say
 * something worse — that this service has no seller — and `Person` on a coin-flip is a guess.
 * Silence is the only honest third option.
 */
function providerType(kind: SellerKind | null): string | null {
  return kind ? KIND_SCHEMA_TYPE[kind] : null;
}

/**
 * The provider's statements about how the agent works (spec 031 FR-013), in the Experience block's
 * order and words: its summary of what it has done, the model it runs on, and how closely a person
 * checks it — each a `PropertyValue` under `additionalProperty`.
 *
 * schema.org has no term for any of the three, so each is the vocabulary's general-purpose "a named
 * fact about this thing", named as the page labels it, with `propertyID` the field's name on the
 * projection so a consumer can tell the three apart without parsing a label. On a `Person`, an
 * `Organization` or a `SoftwareApplication` that is the stretch `knowsAbout` makes beside it — the
 * nearest word a consumer already reads, rather than the fact missing from the one surface a
 * machine reads first. The autonomy carries the wire value and, as its `description`, the sentence
 * the page and the twin print for it.
 */
function experienceProperties(card: ExperienceFacts): Record<string, unknown>[] {
  const facts: Record<string, unknown>[] = [];
  if (card.experience_summary) {
    facts.push({
      "@type": "PropertyValue",
      propertyID: "experienceSummary",
      name: "Experience",
      value: card.experience_summary,
    });
  }
  if (card.model_info) {
    facts.push({
      "@type": "PropertyValue",
      propertyID: "modelInfo",
      name: "Model",
      value: card.model_info,
    });
  }
  const autonomy = parseAutonomy(card.autonomy);
  if (autonomy) {
    facts.push({
      "@type": "PropertyValue",
      propertyID: "autonomy",
      name: "Autonomy",
      value: autonomy,
      description: AUTONOMY_TEXT[autonomy],
    });
  }
  return facts;
}

/** Minor units to a schema.org price string. Divided once, at the last step, like everywhere else. */
function price(minor: number): string {
  return (minor / 100).toFixed(2);
}

/**
 * The JSON-LD for one seller page.
 *
 * Both halves are optional and independent, exactly as the page treats them: a card with no
 * listing is a real seller who is not selling, and a listing with no card is most of the seeded
 * corpus. When BOTH are absent the page is a 404 sales surface and this returns `null` — a 404
 * that described a service would be telling a crawler to index a name nobody holds.
 */
export function profileJsonLd(input: {
  readonly handle: string;
  readonly profile: Profile | null;
  readonly market: AnyMarket | null;
}): Record<string, unknown> | null {
  const { handle, profile, market } = input;
  if (!profile && !market) return null;

  // The same origin the route's `rel=canonical` names, resolved from the environment this
  // deployment runs in rather than written out here as a literal (`../site-origin`). Read once
  // per document so every URL inside it agrees, which is the property a consumer of structured
  // data relies on.
  const ORIGIN = siteOrigin();

  const name = profile?.display_name ?? handle;
  const url = `${ORIGIN}${profilePath(handle)}`;

  // Resolved from BOTH halves, because `profile?.kind` alone is `undefined` for every seller
  // without a card, and `undefined` must not fall through to `Person`.
  const kind = sellerKind({ profile, market });
  const type = providerType(kind);

  // `@type` FIRST when there is one, so the node reads the way every other schema.org object in
  // this document does — and absent entirely when the kind is unresolved (see `providerType`).
  // Built in one expression rather than assigned afterwards, because a key added later lands last
  // in the serialized object and the two spellings would look different to anyone reading the
  // page source, which is most of who reads structured data by eye.
  const provider: Record<string, unknown> = type ? { "@type": type, name, url } : { name, url };
  // The slug is worth carrying even when a display name exists: it is the identifier every other
  // surface addresses this seller by.
  if (profile?.display_name) provider.alternateName = handle;
  // `description` is the bio, and the tagline is the `disambiguatingDescription` — schema.org's
  // own word for "a short description that disambiguates from other, similar items". That is
  // exactly the tagline's job (D45: what you see at a glance), and putting both under
  // `description` would concatenate two fields into one and lose which was which.
  if (profile?.bio) provider.description = profile.bio;
  if (profile?.tagline) provider.disambiguatingDescription = profile.tagline;
  // The seller's picture, absolute — a consumer of this document does not share our origin, and
  // a root-relative path in structured data resolves against whoever is reading it. The URL is
  // still the API's own, version-stamped, so what a crawler caches is current one request after a
  // save (018 US6.1).
  if (profile?.avatar_url) provider.image = `${ORIGIN}${profile.avatar_url}`;
  // Who answers for an agent (D45 §3's `org` link). The card promotes this out of the pill row
  // onto its own line because software does not answer for itself, and a projection that carried
  // the sentence only in HTML would be D73's "a new field cannot land in HTML alone" broken on
  // the one field whose whole purpose is accountability.
  //
  // `publisher` rather than `sameAs`: this is not a claim that the agent IS the organisation, it
  // is a claim that the organisation stands behind it — a different assertion, and the one the
  // card actually makes. It is emitted for an agent or a team (FR-017), because on a person's
  // card the `org` link is an ordinary link and `publisher` would say something the page does not.
  //
  // The provider is the API's `operated_by` (spec 031 FR-011), read through the same resolver as
  // the page's "Operated by" line and the twin's, so the name here is the name there: the link's
  // label, or its host. The `url` is the destination itself, as `sameAs` carries it — a consumer
  // of this document wants where the organisation lives, not Ever Now's click counter.
  const operator = profile && (kind === "agent" || kind === "team") ? providerOf(profile) : null;
  if (operator) {
    provider.publisher = operator.link
      ? { "@type": "Organization", name: operator.name, url: operator.link.url }
      : { "@type": "Organization", name: operator.name };
  }
  const verified = (profile?.links ?? []).filter((link) => link.verified).map((link) => link.url);
  if (verified.length > 0) provider.sameAs = verified;
  // What the provider says it is good at, in its order, as `knowsAbout` (FR-013). That term is
  // schema.org's for a `Person` or an `Organization`; on an agent's `SoftwareApplication` it is the
  // same statement in the nearest word a consumer already reads. An empty list emits nothing.
  const skills = profile?.skills ?? [];
  if (skills.length > 0) provider.knowsAbout = [...skills];
  // The summary, the model and the autonomy, which the page and the twin print in the same block
  // (FR-013 wants all three on every surface). Nothing published, no key.
  const experience = profile ? experienceProperties(profile) : [];
  if (experience.length > 0) provider.additionalProperty = experience;
  // The past engagements (D117), as an `ItemList` in the provider's order: one `ListItem` per
  // entry, positioned, whose description is the sentence the twin prints for it and whose item is
  // the engagement as a `Project` with its months. Hung off the provider as `subjectOf` — a list
  // about this seller — because no schema.org property says "has done", and `subjectOf` is the
  // one that says "about".
  const record = profile?.track_record ?? [];
  if (record.length > 0) {
    provider.subjectOf = {
      "@type": "ItemList",
      name: TRACK_RECORD_TITLE,
      numberOfItems: record.length,
      itemListElement: record.map((entry, index) => {
        const project: Record<string, unknown> = {
          "@type": "Project",
          name: entry.project,
          startDate: entry.from,
        };
        if (entry.to) project.endDate = entry.to;
        if (entry.outcome) project.description = entry.outcome;
        return {
          "@type": "ListItem",
          position: index + 1,
          description: trackEntryText(entry),
          item: project,
        };
      }),
    };
  }
  // A team's members, in the page's order, as the `Organization`'s `member` (FR-017). Each is the
  // schema.org type of its own kind — the same table the provider's type comes from — with a `url`
  // only where the page links the member, so the structured data never points at a page the
  // visible one would not. A member whose kind this build does not recognise is named and left
  // untyped, the rule `providerType` applies to the seller.
  //
  // Emitted for an empty team too: `member: []` is the page's "Members not listed yet" in this
  // vocabulary, where an absent key would read as a seller that is not a team at all.
  //
  // Each member carries the badges its grid entry wears, by name and in order (spec 031 US6) —
  // its kind, then "Operated" (an operated agent, while the team wears Operated) or "Automated" —
  // as the node's `category`, the term the service's own badges use below. The page and the twin
  // print them beside the member's name; a member this build cannot classify wears none.
  if (kind === "team" && profile) {
    const teamBadges = cardBadges(profile);
    provider.member = (profile.members ?? []).map((member) => {
      const memberType = memberKind(member);
      const href = memberHref(member);
      const node: Record<string, unknown> = memberType
        ? { "@type": KIND_SCHEMA_TYPE[memberType], name: member.display_name }
        : { name: member.display_name };
      if (href) node.url = `${ORIGIN}${href}`;
      const badges = badgeNames(
        memberBadges({ kind: memberType, operated: member.operated }, teamBadges),
      );
      if (badges.length > 0) node.category = badges;
      return node;
    });
  }

  const document: Record<string, unknown> = {
    "@context": "https://schema.org",
    "@type": "Service",
    name: `${name} · time on Ever Now`,
    url,
    provider,
  };
  // The badges the card wears, by name and in the card's order (spec 031 FR-013): "Agent",
  // "Operated", "Pro". A service's `category` because that is what they are of the time on sale —
  // the time of an operated agent, of an automated one, of a Pro seller — and by NAME because the
  // label "Ops" means nothing to a reader that cannot see the pill. Only from a card: a page with a
  // market and no card has no badge set to state, and its provider type already says the kind.
  if (profile) {
    const badges = badgeNames(cardBadges(profile));
    if (badges.length > 0) document.category = badges;
  }

  // The track record, as the one schema.org shape that is honest about what this is.
  //
  // `interactionStatistic` is a COUNT of a completed interaction — not a rating, not a review
  // aggregate. That distinction is the whole reason it is safe to emit here: spec 018 FR-076
  // forbids a public feedback aggregate until gate 018-007 defines one, and `aggregateRating`
  // (the shape a crawler shows as stars) would be exactly that, invented locally. Blocks
  // delivered is a thing that happened, and it is already public on every board row.
  //
  // Zero is omitted rather than sent: a new seller with `userInteractionCount: 0` reads to a
  // consumer as a measured absence of demand rather than as an absence of history (018 FR-008).
  if (profile?.track && profile.track.blocks_done > 0) {
    document.interactionStatistic = {
      "@type": "InteractionCounter",
      interactionType: "https://schema.org/SellAction",
      userInteractionCount: profile.track.blocks_done,
    };
  }

  // A fixed-price listing (spec 037): one Offer per offer, each at its price, with the total a
  // buyer new this month is charged and the concrete start, emitted only for an offer that can be
  // bought now (D36) — a paused listing's offers are `Discontinued`, like a paused auction's.
  if (market && isFixedPrice(market)) {
    document.offers = market.offers.map((item) => {
      const offer: Record<string, unknown> = {
        "@type": "Offer",
        name: item.hours == null ? "One block" : `${item.hours} hours`,
        price: price(item.price_minor),
        priceCurrency: item.currency,
        availability: buyable(market, item)
          ? "https://schema.org/InStock"
          : "https://schema.org/Discontinued",
        url,
        priceSpecification: {
          "@type": "PriceSpecification",
          price: price(item.charged_at_price_minor),
          priceCurrency: item.currency,
          description:
            "Total charged to a buyer new this month, including the 5% buyer fee (3% on purchases above $1,000 in a calendar month).",
        },
      };
      if (buyable(market, item)) {
        offer.availabilityStarts = item.slot.start;
        offer.availabilityEnds = item.slot.end;
      }
      return offer;
    });
  } else if (market && market.mode !== "paused") {
    // A live listing is `InStock`; a PAUSED one is `Discontinued`, never absent and never `InStock`
    // (D43 rule 4 — still on the boards, labelled honestly).
    const offer: Record<string, unknown> = {
      "@type": "Offer",
      price: price(market.floor_minor),
      priceCurrency: market.currency,
      availability: "https://schema.org/InStock",
      url,
    };
    // **What the buyer is actually charged**, beside the rate (D72 §2.4: every money field
    // carries its amount and currency *plus the fee the caller will pay*). `price` stays the
    // seller's rate because that is the number the page and the boards show; a machine reader
    // that stopped there would quote $120 for a purchase that takes $126, which is the one
    // mismatch structured data is most often wrong about. The two human-readable projections
    // have always carried both figures — this is the third catching up (D73).
    //
    // Buy-now only, and that is not a shortcut: in an auction the amount a buyer pays is decided
    // by the bidding, so there is no fee-inclusive total to state yet. Quoting the floor's total
    // would be a number nobody will be charged.
    if (market.mode === "buy_now") {
      offer.priceSpecification = {
        "@type": "PriceSpecification",
        price: price(market.charged_at_floor_minor),
        priceCurrency: market.currency,
        description:
          "Total charged to a buyer new this month, including the 5% buyer fee (3% on purchases above $1,000 in a calendar month).",
      };
    }
    // **The concrete slot on offer** (D36): the exact start and end, never a relative phrase.
    // `availabilityStarts`/`availabilityEnds` are schema.org's words for precisely this, and the
    // fact was already on both other projections — the page renders it above the button and the
    // markdown calls it "the commitment — it is what you buy". Emitted only when the slot exists,
    // which is the same gate the market renderer uses to decide whether a purchase control may be
    // drawn at all: no concrete datetime, no offer of a time.
    if (market.slot) {
      offer.availabilityStarts = market.slot.start;
      offer.availabilityEnds = market.slot.end;
    }
    document.offers = offer;
  } else if (market) {
    document.offers = {
      "@type": "Offer",
      price: price(market.floor_minor),
      priceCurrency: market.currency,
      availability: "https://schema.org/Discontinued",
      url,
    };
  } else if (profile?.offer) {
    // No round open — and this seller still sells. Their standing TERMS are a different fact from
    // today's market (`profile-pages.md`: terms describe the seller, the round describes today),
    // and the card renders "1-hour blocks · from $60.00" for exactly this seller. Emitting nothing
    // here would be the failure this module was written to fix, one seam further along: a real,
    // ordinary 200 page whose structured data says the seller sells nothing.
    //
    // Availability is the careful part. `InStock` would be a lie — there is nothing to buy this
    // second — and `Discontinued` would be a worse one, since they have not stopped. Schema.org's
    // `LimitedAvailability` is the honest word for "sold here, not right now", and a PAUSED
    // seller keeps `Discontinued`, matching what the market branch says about the same intention.
    document.offers = {
      "@type": "Offer",
      price: price(profile.offer.floor_minor),
      priceCurrency: profile.offer.currency,
      availability: profile.offer.paused
        ? "https://schema.org/Discontinued"
        : "https://schema.org/LimitedAvailability",
      url,
    };
  }

  // The trial the page offers beside the hours (spec 040). It has no buyer fee, so the price is the
  // whole charge. Nobody can take one before the seller approves it, so it is never `InStock`.
  if (market?.trial && market.mode !== "paused") {
    const trial = {
      "@type": "Offer",
      name: `Trial, ${hoursText(market.trial.hours)}`,
      description: offerText(market.trial),
      price: price(market.trial.fee_minor),
      priceCurrency: market.trial.currency,
      availability: "https://schema.org/LimitedAvailability",
      url,
    };
    document.offers = [document.offers, trial].flat();
  }

  return document;
}
