// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only handle-state read: whether a root-namespace name is held by anybody.
 *
 * Talks to the Rust API like every module beside it, and carries no credential — this is a public
 * fact. The 404 page has always told a stranger in words that a name is available; this is the
 * same fact in the other direction, and the page needs to ask for it.
 *
 * ## Why the page needs it (the claimed-handle state)
 *
 * A brand-new seller signs in, claims their handle, and stops there — which is exactly the state
 * the dashboard's own checklist leaves them in: "✓ Done: Claim your handle", then "Then share it:
 * now.ever.co/{handle}". Claiming writes `account.handle` and nothing else, so `profileForSeller`
 * answers `null` and `marketForSeller` answers `null`, and the page concluded that nobody held the
 * name — publicly inviting the next visitor to take it, and serving a search engine a 404 for the
 * one URL its owner was told to share.
 *
 * Neither of the two existing reads can see a handle. This one can, and it is deliberately the
 * smallest thing that can: a state string, with no account identity attached.
 */

/** The three answers a root-namespace name can give. `retired` is D88's, and nothing writes it yet. */
export type HandleState = "held" | "available" | "retired";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * Whether this name is held, available, or retired.
 *
 * ## An unreachable API answers `available`, and that is deliberate
 *
 * This read exists to LIFT a 404 into a 200, so its failure mode has to be the state the page was
 * already in rather than a 500 on a page that would otherwise have rendered. A seller whose page
 * flickers back to the available-handle wall during an API outage is in the state this fixes; a
 * seller whose page throws is in a worse one, and so is every visitor reading a seller who has a
 * card and would have been served perfectly well without this answer.
 *
 * It is the one read on this route allowed to swallow, and it can be because it decides only which
 * of two SENTENCES is true. `marketForSeller` and `profileForSeller` still throw, because they
 * decide what a page SAYS about a market and a person.
 */
export async function handleState(handle: string): Promise<HandleState> {
  try {
    const response = await fetch(`${API}/v1/handles/${encodeURIComponent(handle)}`, {
      headers: { accept: "application/json" },
    });
    if (!response.ok) return "available";
    const body = (await response.json()) as { state?: string };
    return body.state === "held" || body.state === "retired" ? body.state : "available";
  } catch {
    return "available";
  }
}
