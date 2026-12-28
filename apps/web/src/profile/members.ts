// SPDX-License-Identifier: Apache-2.0
/**
 * A team's member list — the one shape every surface reads, and the facts derived from it once
 * (spec 030, D116).
 *
 * The API projects the list on `GET /v1/profiles/{handle}` (and MCP `get_profile`, the same
 * handler): published members only, in the provider's order, each with an `href` that is set only
 * while the member's handle is a live seller page. The page, the Markdown twin and the JSON-LD all
 * render from that one array (D62, D73), and the two facts they each state about it — who leads,
 * and what to say when nobody is listed — are decided here rather than three times.
 */

import { HANDLE } from "../reserved";
import { profilePath } from "../site-origin";
import { type MemberKind, parseMemberKind } from "./kind";

/**
 * The most members a team may list — the store's `members::MAX_MEMBERS`, which the API's refusal
 * names (spec 030 FR-011, OP-030-2).
 *
 * One number in three places that cannot import each other: the Rust store, the API sentence and
 * this constant, which the dashboard's editor reads for its row cap. `profile-members.test.ts`
 * reads the Rust source and fails when the two disagree, so a cap raised in the store cannot leave
 * the editor offering fewer rows (or more) than a save accepts.
 */
export const MAX_MEMBERS = 25;

/** One published member as `GET /v1/profiles/{handle}` sends it (snake_case, like the card). */
export type TeamMember = {
  /** The member's own Ever Now handle, by value: it need not belong to anybody (FR-010). */
  readonly handle: string | null;
  readonly display_name: string;
  /** `human` or `agent` on the wire; read through {@link memberKind}, never trusted raw. */
  readonly kind: string;
  readonly role: string | null;
  readonly is_lead: boolean;
  /**
   * For an agent: run by a person (`true`) or automated (`false`); `null` for a person or when the
   * provider did not say. Stored and projected here; Feature 031 renders it, and this feature
   * renders nothing from it.
   */
  readonly operated: boolean | null;
  /** `/{handle}` only while that handle is a live seller page, else `null` (FR-016). */
  readonly href: string | null;
};

/** What the owner's reads add: whether the member is still waiting on review (FR-013). */
export type OwnedTeamMember = TeamMember & {
  /** Saved but not on any public surface until a reviewer clears it. */
  readonly held: boolean;
};

/** The sentence a team page carries in place of a grid when nobody is listed yet. */
export const NO_MEMBERS = "Members not listed yet.";

/** The sentence for a team with no person marked lead — never a name Ever Now made up (US3). */
export const NO_LEAD = "Lead not named";

/** A member's kind, or `null` for a value this build does not recognise (it then wears no badge). */
export function memberKind(member: Pick<TeamMember, "kind">): MemberKind | null {
  return parseMemberKind(member.kind);
}

/**
 * The member who answers for the team: the first one marked lead who is a PERSON.
 *
 * The store refuses a lead mark on an agent (a `CHECK` and a sentence), so the kind test should
 * never decide anything. It is here anyway because "Lead: {name}" is a claim that a person stands
 * behind the team (D116), and a payload that broke the rule must produce "Lead not named" rather
 * than name a piece of software as the accountable party.
 */
export function teamLead(members: readonly TeamMember[]): TeamMember | null {
  return members.find((member) => member.is_lead && memberKind(member) === "human") ?? null;
}

/**
 * The lead line every surface prints: "Lead: Maya Chen", or {@link NO_LEAD}.
 *
 * Plain text; each renderer escapes it for its own format.
 */
export function leadText(members: readonly TeamMember[]): string {
  const lead = teamLead(members);
  return lead ? `Lead: ${lead.display_name}` : NO_LEAD;
}

/**
 * The member's link target, or `null` to render the member inline.
 *
 * The API decides whether a member links; this only refuses to put anything but a seller's page
 * into an `href`. A payload is data, and an attribute built from it must not be able to become a
 * `javascript:` URL or a link off the site, whatever the upstream sends. The API names the page
 * `/@{handle}` (an API that predates the move sends `/{handle}`); either way the link is rebuilt
 * as the one canonical address, never relayed.
 */
export function memberHref(member: Pick<TeamMember, "href">): string | null {
  const href = member.href;
  if (!href?.startsWith("/")) return null;
  const handle = href.slice(href.startsWith("/@") ? 2 : 1);
  return HANDLE.test(handle) ? profilePath(handle) : null;
}
