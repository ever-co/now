// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only profile data: the public identity card behind `now.ever.co/{handle}`.
 *
 * Talks to the Rust API like every module beside it. No credential: this is the public read —
 * the card renders identically for everyone, signed in or not (clicks live only in the owner's
 * overview, `~/server/my`).
 */

import type { TeamMember } from "../profile/members";
import type { Profile, ProfileLink } from "../profile/view";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The only keys a public card may carry into the page: exactly the keys of {@link Profile}.
 *
 * The public read never sends an owner-only key (the Ever Ops link, the badges switched off, the
 * mark and the automated fact behind the badges, the agent hand-off, a link's clicks, a held link
 * or member) — `crates/api/tests/agent_access.rs` holds that. This is the second wall, and it has
 * to be here rather than in a renderer: the seller page serializes what its loader returns into the
 * HTML it streams, rendered or not, so a key that reached this value would reach the page source
 * even though no renderer printed it.
 *
 * An allowlist, not a list of what to drop: the page can only render the keys {@link Profile}
 * names, so a key it does not know is one it could only ever leak. A public field the API adds
 * later reaches the page when the type learns it — the `satisfies` and the exhaustiveness check
 * below make forgetting this list a compile error.
 */
const PUBLIC_KEYS = [
  "handle",
  "display_name",
  "bio",
  "kind",
  "links",
  "avatar_url",
  "tagline",
  "intake",
  "concurrency",
  "version",
  "offer",
  "track",
  "pro",
  "ranks",
  "members",
  "badges",
  "operated_by",
  "provider",
  "model_info",
  "autonomy",
  "skills",
  "experience_summary",
  "track_record",
] as const satisfies readonly (keyof Profile)[];

const LINK_KEYS = [
  "id",
  "kind",
  "url",
  "label",
  "verified",
] as const satisfies readonly (keyof ProfileLink)[];

const MEMBER_KEYS = [
  "handle",
  "display_name",
  "kind",
  "role",
  "is_lead",
  "operated",
  "href",
] as const satisfies readonly (keyof TeamMember)[];

/** Compiles only while a list names every key of its type: a new field cannot be silently dropped. */
type Exhaustive<T, K extends readonly PropertyKey[]> =
  Exclude<keyof T, K[number]> extends never ? true : never;
const _exhaustive: [
  Exhaustive<Profile, typeof PUBLIC_KEYS>,
  Exhaustive<ProfileLink, typeof LINK_KEYS>,
  Exhaustive<TeamMember, typeof MEMBER_KEYS>,
] = [true, true, true];
void _exhaustive;

const only = (value: object, keys: readonly string[]): Record<string, unknown> =>
  Object.fromEntries(Object.entries(value).filter(([key]) => keys.includes(key)));

/**
 * The published entries of a list, each cut to its public keys. An entry marked `held` is one the
 * screen refused — on an owner's read it carries the refused text in full — so it is dropped
 * whole, not trimmed.
 */
const published = (list: unknown, keys: readonly string[]): unknown =>
  Array.isArray(list)
    ? list
        .filter(
          (entry) =>
            entry !== null &&
            typeof entry === "object" &&
            (entry as { held?: unknown }).held !== true,
        )
        .map((entry: object) => only(entry, keys))
    : list;

/**
 * A card payload cut to the keys {@link Profile} names, its links and members to theirs, held
 * entries dropped. The nested objects the page renders whole (`offer`, `track`, `ranks`,
 * `operated_by`, `track_record`) are the public read's own shapes and pass as they came.
 */
export function publicCard(payload: Profile): Profile {
  const card = only(payload, PUBLIC_KEYS);
  if ("links" in card) card.links = published(card.links, LINK_KEYS);
  if ("members" in card) card.members = published(card.members, MEMBER_KEYS);
  return card as Profile;
}

/**
 * The card for a handle, or `null` when the seller never wrote one — the normal state of the
 * whole seeded corpus, so the page treats `null` as "render the market alone", never an error.
 * Only its public keys ({@link publicCard}).
 */
export async function profileForSeller(handle: string): Promise<Profile | null> {
  const response = await fetch(`${API}/v1/profiles/${encodeURIComponent(handle)}`, {
    headers: { accept: "application/json" },
  });
  // 410: the name was retired (D88). There is no card to render, and the page asks the handle's
  // state to say "retired", exactly as it does for a name with no card.
  if (response.status === 404 || response.status === 410) return null;
  if (!response.ok) {
    throw new Error(`profiles: upstream returned ${response.status}`);
  }
  return publicCard((await response.json()) as Profile);
}
