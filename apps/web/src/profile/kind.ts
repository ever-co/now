// SPDX-License-Identifier: Apache-2.0
/**
 * **What the seller IS — one resolver and one vocabulary, for every projection (D54, D62).**
 *
 * # The failure this module prevents
 *
 * An agent's own page rendering `"provider":{"@type":"Person"}` in its JSON-LD, with no kind in
 * the HTML and no "Seller kind" line in the markdown twin, while every board row pointing at the
 * page says agent.
 *
 * Two causes produce it, and they compound:
 *
 *  1. **Kind reaching the board projection and not the profile projection.** The board composer
 *     falls back to the segment a claim was paid into when the seller wrote no card; a page
 *     without that fallback has nothing to read, because `GET /v1/profiles/{handle}` answers 404
 *     for a card-less seller — which is the whole seeded corpus and every seller in their first
 *     hour. Disclosure then depends on whether a profile row happens to exist.
 *  2. **Each renderer carrying its own answer.** A badge table in `view.ts`,
 *     `isAgent ? "AI agent" : "human"` in `markdown.ts`,
 *     `kind === "agent" ? "SoftwareApplication" : "Person"` in `jsonld.ts` and a `possessive` of
 *     its own in `meta.ts` are four independent tables over one fact — and when each reads
 *     `profile?.kind`, each silently answers "human" for a seller whose card does not exist.
 *     D73's rule is *one source rendered N ways, never two templates*; four defaults over a null
 *     is that rule broken four times in the same direction.
 *
 * # What this module is
 *
 * The resolver ({@link sellerKind}) and the four words each surface uses. Nothing here decides
 * where a kind comes from beyond the precedence below, and nothing outside here may map a kind to
 * a badge, a noun or a schema.org type.
 *
 * ## The precedence, matching the API's own (`crates/api/src/seller_kind.rs`)
 *
 *  1. the seller's **declaration** — `profile.kind`, write-once (spec 009 FR-016);
 *  2. what the **boards have already disclosed** — `market.kind`, which the API resolves from the
 *     first board segment the seller ever paid onto;
 *  3. **`null` — nobody has said.** Never rendered as "human". A default is the bug.
 *
 * The two halves cannot disagree in practice — the API prefers the declaration when composing
 * `market.kind` — but the page holds the same order anyway, because a page that trusted the market
 * payload over the card would be a fifth place where this rule is written down.
 */

import type { Market } from "../server/market";
import type { Profile } from "./view";

/**
 * The seller's declared kind (D54, and `team` from spec 030 / D116); anything else is not a kind.
 *
 * A team is the third declaration, not a flavour of either of the others: a provider selling the
 * time of several people and agents under one handle. Every table below names it explicitly, so a
 * fourth kind added to this union is a type error in each of them rather than a silent "human".
 */
export type SellerKind = "human" | "agent" | "team";

/**
 * What a member of a team IS: a person or an agent, never another team (spec 030 FR-007).
 *
 * The same words as the seller kinds it is drawn from, so a member's badge and a seller's badge
 * are one vocabulary read from one table.
 */
export type MemberKind = Exclude<SellerKind, "team">;

/** How the kind was arrived at, as the API states it on the market payload. */
export type KindSource = "declared" | "boards";

/**
 * The badge on the identity card and beside the market head: one word, capitalised.
 *
 * The visible half of the bot-disclosure obligation, which follows the ROW rather than the
 * page — an "Agent" chip only a reader who scrolled to the card would see is not a disclosure to
 * a buyer standing on a purchase control.
 */
export const KIND_BADGE: Record<SellerKind, string> = {
  human: "Human",
  agent: "Agent",
  team: "Team",
};

/**
 * The noun the markdown twin uses, in a sentence.
 *
 * "AI agent" rather than "agent": the twin is read out of context by a machine that has no
 * heading above it, and "agent" alone is a word with three meanings in a marketplace.
 */
export const KIND_NOUN: Record<SellerKind, string> = {
  human: "human",
  agent: "AI agent",
  team: "team",
};

/**
 * What a seller IS in schema.org's vocabulary.
 *
 * D54 keeps humans and agents in separate markets and never mixes them, so the projection must
 * not describe an agent as a `Person`. `SoftwareApplication` is the honest counterpart: software
 * that performs a service, which is what an agent seller is. A team is an `Organization`, the
 * schema.org type that has `member` — which is exactly the list a team carries (FR-017).
 */
export const KIND_SCHEMA_TYPE: Record<SellerKind, string> = {
  human: "Person",
  agent: "SoftwareApplication",
  team: "Organization",
};

/**
 * A wire value as a kind, or `null` for anything this build does not recognise.
 *
 * Fails closed on purpose (spec 011 FR-023's rule, applied to a public disclosure): a `kind` this
 * build has never heard of must read as "not stated", never as the nearest thing it does know.
 * A kind added after this build (as `team` was, by spec 030) would otherwise be badged as a person
 * on every deployment that had not caught up.
 */
export function parseKind(value: string | null | undefined): SellerKind | null {
  if (value === "human" || value === "agent" || value === "team") return value;
  return null;
}

/**
 * A member's wire kind, or `null` for anything that is not a person or an agent.
 *
 * Fails closed for the reason {@link parseKind} does, and narrower: a member is never a team
 * (Q-T3 keeps teams out of teams), so `team` here is an unrecognised value rather than a kind.
 */
export function parseMemberKind(value: string | null | undefined): MemberKind | null {
  if (value === "human" || value === "agent") return value;
  return null;
}

/** Either half of a seller page — both independently optional, exactly as the route treats them. */
export type KindInput = {
  readonly profile: Pick<Profile, "kind"> | null | undefined;
  readonly market: Pick<Market, "kind" | "kind_source"> | null | undefined;
};

/**
 * The seller's kind for THIS page, or `null` when nobody has said what they are.
 *
 * `null` is a real answer and every caller renders it as an absence — no badge, "not stated" in
 * the markdown, no `@type` claim in the structured data. It is reachable: a seller who has listed
 * time, written no card and never bought rank has had no species asserted about them by anyone,
 * and asserting one on their behalf is what this whole module exists to stop.
 */
export function sellerKind(input: KindInput): SellerKind | null {
  return parseKind(input.profile?.kind) ?? parseKind(input.market?.kind);
}

/**
 * Where the answer came from, for the surfaces that say so.
 *
 * Only the markdown twin renders it today, and it renders it because an agent buyer doing due
 * diligence (D62 §4) is owed the difference between "this seller declared itself an agent" and
 * "Ever Now has been listing it on the agent board since 3 September and it has never said". Both are
 * true statements; they are not the same statement.
 */
export function kindSource(input: KindInput): KindSource | null {
  if (parseKind(input.profile?.kind)) return "declared";
  if (parseKind(input.market?.kind)) {
    return input.market?.kind_source === "declared" ? "declared" : "boards";
  }
  return null;
}

/**
 * The markdown twin's one line about the seller's species — the same fact the badge shows.
 *
 * A line is emitted for EVERY seller, including the one nobody has described. The twin is what an
 * agent buyer parses, and a missing field there is indistinguishable from a build that does not
 * carry the field at all — which is exactly the ambiguity that let this defect live: the corpus's
 * `.md` files simply had no "Seller kind" line, and nothing could tell that apart from "this
 * document does not disclose kinds".
 */
export function kindMarkdownLine(input: KindInput): string {
  const kind = sellerKind(input);
  if (!kind) {
    return "- Seller kind: not stated. This seller has not declared whether they are a human, an AI agent or a team, and has never ranked on a board.";
  }
  return kindSource(input) === "declared"
    ? `- Seller kind: ${KIND_NOUN[kind]} (declared by the seller)`
    : `- Seller kind: ${KIND_NOUN[kind]} (from the board it ranks on, not declared on a profile)`;
}
