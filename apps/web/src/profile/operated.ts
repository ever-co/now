// SPDX-License-Identifier: Apache-2.0
/**
 * How an agent or a team is run, and what it has done — the facts every surface states about it,
 * decided once (spec 031, D117).
 *
 * The API projects them on `GET /v1/profiles/{handle}` (and MCP `get_profile`, the same handler):
 * `operated_by`, `model_info`, `autonomy`, `skills`, `experience_summary` and `track_record`. The
 * page, the Markdown twin and the JSON-LD render from that one payload (D62, D73), and the words
 * they share — who the provider is, how a month range reads, what "supervised" means, how one past
 * engagement reads as a line — live here rather than in three renderers that could drift apart.
 *
 * The badges these facts produce are `./badges`; this module holds everything else.
 */

import { linkHost } from "../../board-filter.mjs";
import type { ProfileLink } from "./view";

/** `operated_by` as the API sends it: the provider's name and its counted `/out/{id}` link. */
export type OperatedBy = {
  /** The `operating_org` link's label, or its host (port included) when it has none. */
  readonly name: string;
  /** `/out/{id}` — the click counter, never the raw destination. */
  readonly href: string;
};

/** One past engagement, as the API sends it (D117). `project` and `from` are always there. */
export type TrackRecordEntry = {
  readonly project: string;
  readonly role?: string | null;
  /** The person who operated the agent on it — Ever Ops's "operator", not the account owner. */
  readonly operator?: string | null;
  readonly outcome?: string | null;
  /** `YYYY-MM`. */
  readonly from: string;
  /** `YYYY-MM`, or `null` while it runs. */
  readonly to?: string | null;
};

/** The two supervision levels the store accepts. */
export type Autonomy = "supervised" | "autonomous";

/**
 * What each supervision level means, in the words the store's own refusal uses — so the page, the
 * twin and a seller reading a 422 meet one definition.
 *
 * A different fact from Operated and Automated, and the copy keeps them apart: an agent can be
 * operated by a person (Ops) and still work autonomously between that person's check-ins.
 */
export const AUTONOMY_TEXT: Record<Autonomy, string> = {
  supervised: "Supervised (a person checks its work as it goes)",
  autonomous: "Autonomous (it works on its own)",
};

/** A wire value as a supervision level, or `null` for anything else (it then renders nothing). */
export function parseAutonomy(value: string | null | undefined): Autonomy | null {
  return value === "supervised" || value === "autonomous" ? value : null;
}

/** The type that carries who answers for an agent or a team (D45 §3's `org` link). */
export const OPERATOR_KIND = "operating_org";

/**
 * The host of a URL with its port, as the API's `operated_by` spells it, or `""`: the one parse
 * the API reads a link with for both this line and the board's "Operated by" filter (`link_host`,
 * a trailing dot dropped, nothing past 253 characters), so the three cannot read one URL two ways.
 */
function hostOf(url: string): string {
  const read = linkHost(url);
  if (read === null) return "";
  return read.port === "" ? read.host : `${read.host}:${read.port}`;
}

/**
 * The provider behind an agent or a team read off its links: the first `operating_org` link, by
 * its label or its host — the API's own rule (`operated::operated_by`), restated for the two
 * readers that hold links and no `operated_by`.
 *
 * Those readers are payloads from an API older than `operated_by` — a profile, or a board row,
 * which then carries only the seller's first four published links and so can miss a provider
 * listed later (a current API sends the row its `operated_by`, read from every link). Both get the
 * answer the API would have given from the links they hold. `null` on a person (a person is
 * operated by nobody) and when no such link is there.
 */
export function operatedByFromLinks<L extends Pick<ProfileLink, "kind" | "url" | "label">>(
  kind: string,
  links: readonly L[],
): { readonly name: string; readonly link: L } | null {
  if (kind !== "agent" && kind !== "team") return null;
  const link = links.find((candidate) => candidate.kind === OPERATOR_KIND);
  if (!link) return null;
  const name = link.label || hostOf(link.url);
  return name ? { name, link } : null;
}

/** The provider a card names, with the link it stands on when the card carries that link. */
export type Provider = {
  readonly name: string;
  /** `/out/{id}`: what the visible line links to. */
  readonly href: string;
  /** The `operating_org` link behind it — its host and verification tick — or `null`. */
  readonly link: ProfileLink | null;
};

/** `/out/{id}` with a link id in it, and nothing else: an attribute built from a payload. */
const OUT_HREF = /^\/out\/[A-Za-z0-9_-]{1,64}$/;

/**
 * Who answers for this card, once for every surface — or `null`.
 *
 * `operated_by` is the API's answer and is taken as sent: `null` means the API found no published
 * provider, and a card that carries the key is never second-guessed from its links. Only a payload
 * WITHOUT the key (an API older than spec 031, or a fixture) is read from the links, by the API's
 * own rule. Never for a person, whatever the payload says: FR-011 is a rule about the page.
 */
export function providerOf(profile: {
  readonly kind: string;
  readonly links: readonly ProfileLink[];
  readonly operated_by?: OperatedBy | null;
}): Provider | null {
  if (profile.kind !== "agent" && profile.kind !== "team") return null;
  if (profile.operated_by !== undefined) {
    const by = profile.operated_by;
    if (!by?.name || !OUT_HREF.test(by.href)) return null;
    const id = by.href.slice("/out/".length);
    const link = profile.links.find((candidate) => candidate.id === id) ?? null;
    return { name: by.name, href: by.href, link };
  }
  const found = operatedByFromLinks(profile.kind, profile.links);
  return found
    ? {
        name: found.name,
        href: `/out/${encodeURIComponent(found.link.id)}`,
        link: found.link,
      }
    : null;
}

const MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

/** `2026-03` as "Mar 2026"; anything that is not a month is printed as it came. */
export function monthLabel(month: string): string {
  const match = /^(\d{4})-(\d{2})$/.exec(month);
  const index = match ? Number(match[2]) - 1 : -1;
  return match && index >= 0 && index < 12 ? `${MONTHS[index]} ${match[1]}` : month;
}

/**
 * When an engagement ran: "Mar 2026 – Jun 2026", "Mar 2026" for one month, and
 * "Mar 2026 – present" while it runs (the store's `to: null`).
 */
export function periodText(entry: Pick<TrackRecordEntry, "from" | "to">): string {
  const from = monthLabel(entry.from);
  if (!entry.to) return `${from} – present`;
  return entry.to === entry.from ? from : `${from} – ${monthLabel(entry.to)}`;
}

/**
 * One engagement as one line of plain text — what the Markdown twin prints and what the JSON-LD's
 * list item describes it as, so the two say one sentence:
 * "Billing rewrite, lead reviewer, operator Maya Chen (Mar 2026 – Jun 2026): shipped on time".
 *
 * "operator" here is Ever Ops's word — the person who drove the agent on that job — which the
 * glossary on `/docs/how-it-works` separates from the account owner. Each renderer escapes it for
 * its own format.
 */
export function trackEntryText(entry: TrackRecordEntry): string {
  const facts = [
    entry.project,
    ...(entry.role ? [entry.role] : []),
    ...(entry.operator ? [`operator ${entry.operator}`] : []),
  ];
  return `${facts.join(", ")} (${periodText(entry)})${entry.outcome ? `: ${entry.outcome}` : ""}`;
}

/** The facts the Experience block is drawn from, as the card carries them. */
export type ExperienceFacts = {
  readonly model_info?: string | null;
  readonly autonomy?: string | null;
  readonly skills?: readonly string[];
  readonly experience_summary?: string | null;
  readonly track_record?: readonly TrackRecordEntry[];
};

/**
 * Whether a card has anything for the Experience block. Empty in, nothing out: a card that
 * published none of the five renders no heading over nothing, on any surface.
 */
export function hasExperience(card: ExperienceFacts): boolean {
  return Boolean(
    card.experience_summary ||
      card.model_info ||
      parseAutonomy(card.autonomy) ||
      (card.skills ?? []).length > 0 ||
      (card.track_record ?? []).length > 0,
  );
}

/** The heading over the past engagements, on the page and in the twin. */
export const TRACK_RECORD_TITLE = "Past engagements";
