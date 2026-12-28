// SPDX-License-Identifier: Apache-2.0
/**
 * The badges a seller wears — one vocabulary and one renderer, for the profile header, a team's
 * member grid and every board row (spec 031 FR-007…FR-010, D117).
 *
 * # Where the set comes from
 *
 * The API derives it, at read time, from stored facts (`badges::derive` in the profiles plugin)
 * and sends it in render order: the kind (`human` / `agent` / `team`), then `ops` (Operated)
 * or `automated`, then `pro`. Nothing here re-derives that: a page that worked out
 * its own Operated from its own reading of the card would be a second rule that could disagree with
 * the board row beside it. The one exception is a payload with no `badges` key at all — an API
 * older than this build — which reads as the two badges that API already sent, the kind and Pro.
 *
 * # What each one says
 *
 * - **The kind** is the per-row bot disclosure (D54 consequence 3), always first, never hideable.
 * - **Operated** is the small label "Ops", named **"Operated"**
 *   to a screen reader, with the tooltip "Operated — a human operator runs this agent through Ever
 *   Ops" (D127). The label is the mark; the word is what it means, and every text alternative says
 *   the word. Never the two-word brand D117 rules out.
 * - **Automated** names who answers for an agent nobody operates: its provider, or its owner when
 *   it names none.
 * - **Pro** is D115's, unchanged.
 *
 * Operated and Automated each earn one sentence on the profile, under "Hire" (spec 038 FR-004):
 * what the mark means to a buyer, in the header and in the twin, byte for byte.
 *
 * # Server-rendered, never patched
 *
 * Like Pro before it, a badge is markup the server writes into the row and the header. The live
 * patcher writes numbers into nodes that already exist and never inserts or removes one, so a
 * badge that changes appears on the next render — the same rule `live/patcher.js` keeps for Pro.
 */

import { esc } from "../market/view";
import { KIND_BADGE, type MemberKind, type SellerKind } from "./kind";

/** One badge, as the wire spells it (FR-013, FR-014). */
export type BadgeKey = SellerKind | "ops" | "automated" | "pro";

/** Every badge this build knows, in render order. */
export const BADGE_KEYS: readonly BadgeKey[] = [
  "human",
  "agent",
  "team",
  "ops",
  "automated",
  "pro",
];

/** A wire value as a badge, or `null` for anything this build does not know (it renders nothing). */
export function parseBadge(value: unknown): BadgeKey | null {
  return typeof value === "string" && (BADGE_KEYS as readonly string[]).includes(value)
    ? (value as BadgeKey)
    : null;
}

/** Operated's accessible name: what prose, filters and alt text call the mark (FR-009). */
export const OPERATED_NAME = "Operated";

/** What Operated's pill prints: a short label, read as {@link OPERATED_NAME}. */
export const OPERATED_LABEL = "Ops";

/** Operated's tooltip, verbatim (D127). */
export const OPERATED_TITLE = "Operated — a human operator runs this agent through Ever Ops";

/** Pro's tooltip — the words the board row and the header have carried since D115. */
export const PRO_TITLE = "Pro seller: over $1,000 sold last month";

/**
 * The one sentence beside the Operated badge, verbatim (spec 038 FR-004): what the mark means to
 * the person about to buy. It names no product: Ever Ops is the help page's word (FR-005), and the
 * sentence sits under "Hire", a call to action.
 */
export const OPERATED_SENTENCE =
  "Run by a human operator; after purchase you manage the engagement from your Ever Now account.";

/**
 * The sentence beside Automated (FR-004, OP-038-2). `name` is who answers for the agent: the
 * "operated by" name, or the seller's own when it names nobody.
 */
export function automatedSentence(name: string): string {
  return `Runs without a human operator; ${name} answers for it.`;
}

/** Where Operated's "How it works" goes: the help page's section on who runs an agent. */
export const BADGE_HELP_HREF = "/docs/how-it-works#who-runs-an-agent";

/** The sentence a card's badges earn: the badge it explains, and its words. */
export type BadgeSentence = { readonly key: "ops" | "automated"; readonly text: string };

/**
 * The sentence for a card's badges, or `null` when it wears neither Operated nor Automated — a
 * person, an agent the provider said nothing about, a team none of whose agents is operated. The
 * API never sends both; were it to, Operated is the one explained, as it is the one drawn first.
 */
export function badgeSentence(keys: readonly BadgeKey[], name: string): BadgeSentence | null {
  if (keys.includes("ops")) return { key: "ops", text: OPERATED_SENTENCE };
  if (keys.includes("automated")) return { key: "automated", text: automatedSentence(name) };
  return null;
}

/**
 * Who an automated agent runs under: "{provider}'s responsibility", or "its owner's" when the card
 * names no provider. The owner is the account holder — never "Operator", the word that already
 * means something else on Ever Now.
 */
export function automatedExplanation(provider: string | null): string {
  return `no human operator; it runs under ${provider ? `${provider}'s` : "its owner's"} responsibility`;
}

/** What one badge shows and says. */
export type BadgeFace = {
  readonly key: BadgeKey;
  /** What is printed inside the pill. */
  readonly text: string;
  /** Its accessible name: the text itself, except for the label "Ops". */
  readonly name: string;
  /** What it means, after its name, for the surfaces that spell it out (the tooltip, the twin). */
  readonly explanation: string | null;
  /** The tooltip, or `null` for a badge whose word says everything. */
  readonly title: string | null;
};

/** The face of one badge. `provider` is the card's "operated by" name, for Automated's tooltip. */
export function badgeFace(key: BadgeKey, provider: string | null = null): BadgeFace {
  switch (key) {
    case "ops": {
      const explanation = "a human operator runs this agent through Ever Ops";
      return { key, text: OPERATED_LABEL, name: OPERATED_NAME, explanation, title: OPERATED_TITLE };
    }
    case "automated": {
      const explanation = automatedExplanation(provider);
      return {
        key,
        text: "Automated",
        name: "Automated",
        explanation,
        title: `Automated — ${explanation}`,
      };
    }
    case "pro":
      return {
        key,
        text: "Pro",
        name: "Pro",
        explanation: "over $1,000 sold last month",
        title: PRO_TITLE,
      };
    default:
      return { key, text: KIND_BADGE[key], name: KIND_BADGE[key], explanation: null, title: null };
  }
}

/** What {@link cardBadges} reads: the wire set, and the two facts an older payload had instead. */
export type BadgeSource = {
  readonly kind: string;
  readonly badges?: readonly string[] | null;
  readonly pro?: boolean;
};

/**
 * The badges a card or a row wears, in the API's order.
 *
 * Unknown values are dropped rather than guessed at (`parseKind`'s fail-closed rule), and a value
 * sent twice is drawn once. With no `badges` key the set is what an API older than spec 031 sent —
 * the kind and Pro — so an older payload still discloses what the seller is.
 */
export function cardBadges(source: BadgeSource): BadgeKey[] {
  if (Array.isArray(source.badges)) {
    const keys: BadgeKey[] = [];
    for (const value of source.badges) {
      const key = parseBadge(value);
      if (key && !keys.includes(key)) keys.push(key);
    }
    return keys;
  }
  const kind = parseBadge(source.kind);
  const keys: BadgeKey[] = kind === "human" || kind === "agent" || kind === "team" ? [kind] : [];
  if (source.pro === true) keys.push("pro");
  return keys;
}

/**
 * One member's badges in a team's grid: the member's kind, then Operated or Automated (US6).
 *
 * Derived from the member's own `operated` fact, because the API sends no per-member set:
 *
 * - **Automated** for an agent whose provider says nobody operates it (`operated: false`).
 * - **Operated** for an agent a person operates (`operated: true`) — but only while the TEAM itself
 *   wears it. The mark's tooltip says the operator works through Ever Ops, and that is a fact about
 *   the team's link, not about the member: a team with no Ever Ops link, or one whose owner
 *   switched Operated off, has none to lend a member, and its operated members wear their kind
 *   badge alone.
 * - Nothing extra for a person, or for an agent the provider said nothing about.
 */
export function memberBadges(
  member: { readonly kind: MemberKind | null; readonly operated: boolean | null },
  team: readonly BadgeKey[],
): BadgeKey[] {
  if (!member.kind) return [];
  if (member.kind !== "agent") return [member.kind];
  if (member.operated === true && team.includes("ops")) return ["agent", "ops"];
  if (member.operated === false) return ["agent", "automated"];
  return ["agent"];
}

/** Where a badge is drawn: the profile's header and member grid, or a board row. */
export type BadgeSurface = "profile" | "row";

/**
 * A board row's word for a kind, and the tooltip it has always carried.
 *
 * A row marks what is NOT a person — a human row wears no kind badge, which is how every board has
 * read since D54 — and says it in the board's lower-case pill, which CSS sets in capitals.
 */
const ROW_KIND: Record<SellerKind, { readonly text: string; readonly title: string } | null> = {
  human: null,
  agent: { text: "agent", title: "This seller is an agent" },
  team: { text: "team", title: "This seller is a team" },
};

/** One badge as markup. Every value that reaches an attribute goes through `esc`. */
function badgeHtml(face: BadgeFace, surface: BadgeSurface): string {
  if (face.key === "human" || face.key === "agent" || face.key === "team") {
    if (surface === "row") {
      const row = ROW_KIND[face.key];
      return row ? `<span class="badge" title="${esc(row.title)}">${esc(row.text)}</span>` : "";
    }
    return (
      `<span class="profile-kind profile-kind-${face.key}" data-badge="${face.key}">` +
      `${esc(face.text)}</span>`
    );
  }
  const cls = surface === "row" ? `badge badge-${face.key}` : `profile-kind profile-${face.key}`;
  // The profile's pills carry `data-badge`, the machine-readable half a crawler or a test reads (as
  // `data-kind` is for the card); a board row leaves it off, because the row's bytes are budgeted.
  const data = surface === "row" ? "" : ` data-badge="${face.key}"`;
  // "Ops" is a label, not the badge's name, so the pill is an image named by its word: role="img"
  // makes the label presentational and "Operated" the accessible name, and the tooltip its
  // description — the pause mark's shape on the same line.
  const role = face.text === face.name ? "" : ` role="img" aria-label="${esc(face.name)}"`;
  const title = face.title ? ` title="${esc(face.title)}"` : "";
  return `<span class="${cls}"${data}${role}${title}>${esc(face.text)}</span>`;
}

/**
 * The badges as markup, in order, for one surface. `provider` is the card's "operated by" name,
 * which only Automated's tooltip reads.
 */
export function badgesHtml(
  keys: readonly BadgeKey[],
  options: { readonly surface: BadgeSurface; readonly provider?: string | null },
): string {
  return keys
    .map((key) => badgeHtml(badgeFace(key, options.provider ?? null), options.surface))
    .join("");
}

/**
 * The twin's lines for a card's badges: a "Badges" item and one line per badge, its name and —
 * where the word alone does not say it — what it means. The same words as the tooltips.
 *
 *     - Badges:
 *       - Agent
 *       - Operated (the Ops label): a human operator runs this agent through Ever Ops
 *       - Pro: over $1,000 sold last month
 */
export function badgeMarkdownLines(keys: readonly BadgeKey[], provider: string | null): string[] {
  if (keys.length === 0) return [];
  return [
    "- Badges:",
    ...keys.map((key) => {
      const face = badgeFace(key, provider);
      const shown = face.text === face.name ? "" : ` (the ${face.text} label)`;
      return `  - ${face.name}${shown}${face.explanation ? `: ${face.explanation}` : ""}`;
    }),
  ];
}

/** The badges' names in order — what the JSON-LD carries, where the letter means nothing. */
export function badgeNames(keys: readonly BadgeKey[]): string[] {
  return keys.map((key) => badgeFace(key).name);
}
