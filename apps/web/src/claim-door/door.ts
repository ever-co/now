// SPDX-License-Identifier: Apache-2.0
/**
 * Where a claim door leads — one answer, for every surface that offers one.
 *
 * # Why this is a module rather than a line in each page
 *
 * Rank is claimed from six controls across four pages: the home board's claim widget, the two
 * doors on `/sell`, "Start a new tag" on `/sell/tags`, and the "Claim your rank" link on a tag
 * board (both its claimed and its unclaimed branch). Every one of them asks the same question —
 * *can a signed-out seller finish here?* — and the answer is a fact about the DEPLOYMENT, not a
 * preference of the page.
 *
 * It was a fact each page answered for itself, and five of the six answered it with a literal.
 * The home widget computed the door; the seller surfaces hardcoded `action="/dashboard"`. On a
 * deployment that takes payment at a checkout that divergence is not cosmetic: the buyer's form
 * reached `/claim`, took a card and created the account on payment, while the
 * seller's identical form reached the dashboard's sign-in door and answered **401** with a
 * magic-link mail. Same three fields, same intent, same five dollars — two different products,
 * and the one that could not be finished was the one aimed at the people the boards are made of.
 *
 * So the question is asked once, and every door consumes the answer. A page that wants a claim
 * door imports these; a page that hardcodes one is the bug this module exists to make impossible
 * to reintroduce quietly, and `door.test.ts` says so by name.
 *
 * # What the two doors are
 *
 * - **`/claim`** — the checkout. Runtime-free, carries the payment CSP (design §10.4), and a
 *   signed-out visitor can complete it, because paying is what creates the account. Offered only
 *   where the API says a checkout rail is installed.
 * - **`/dashboard`** — the rank panel behind the sign-in door, which is the honest destination on
 *   a deployment that takes payment the direct way: there is no surface where a stranger can pay,
 *   so pretending otherwise would be a door onto a 503.
 *
 * Either way the values ride along so nothing is retyped, and either way the underlying truth is
 * the same: rank belongs to a seller, so a claim needs somebody to belong to.
 *
 * # Why the posture query is next door and not here
 *
 * This half is PURE — no imports at all — and that is what makes it testable. `@solidjs/router`
 * cannot be imported into a vitest run (its module body calls a client-only API and throws on the
 * server build), so a module holding `query` cannot be unit-tested even for the parts that have
 * nothing to do with routing. The query lives in `./target`; the barrel in `./index` hands routes
 * both under one import, so a page still writes `~/claim-door` and never has to know.
 */

import type { Market } from "../board-format";
import { siteHost } from "../site-origin";

/** What a claim surface needs to know before it renders a door. */
export type ClaimTarget = {
  /** A checkout rail is installed, so `/claim` can take the money and mint the account. */
  readonly element: boolean;
};

/**
 * The address a claim form posts to, or a claim link points at.
 *
 * `undefined` — the target has not resolved yet — reads as the direct door. It is the safe half
 * of the pair: `/dashboard` exists on every deployment, while `/claim` answers 503 where no rail
 * is installed. A door that is briefly conservative costs a signed-out seller one extra step; a
 * door that is briefly optimistic costs them an error page.
 */
export function claimAction(target: ClaimTarget | undefined): "/claim" | "/dashboard" {
  return target?.element ? "/claim" : "/dashboard";
}

/**
 * The name a claim field must carry.
 *
 * `/claim` names its parameters after the thing itself; the dashboard prefixes them because its
 * form shares a page with four others. A hand-off under the wrong names drops SILENTLY — the
 * receiving form renders empty and the visitor retypes what they had already decided on — so the
 * names travel with the address rather than being chosen once and hoped about.
 */
export function claimField(target: ClaimTarget | undefined, name: string): string {
  return target?.element ? name : `claim_${name}`;
}

/**
 * The name the "Start a new tag" field carries, which is `tag` under BOTH doors.
 *
 * Not an oversight, and not a coincidence worth relying on silently: `claimPrefill`
 * (`~/checkout/view`) reads a bare `tag`, and the dashboard reads a bare `tag` too — its
 * `props.prefill` arm, which exists for exactly this hand-off and is separate from the
 * `claim_tag` one the widget uses. A mint form hands over one fact, and both doors already know
 * that fact by this name, so it is stated here once instead of being rediscovered at each site.
 */
export const MINT_FIELD = "tag";

/**
 * A claim door that is a LINK rather than a form — the tag board's "Claim your rank".
 *
 * It carries the one fact its page already knows, so the claim form does not open asking the
 * seller to retype the board they are looking at. The parameter name changes with the address for
 * the reason {@link claimField} gives; the encoding is the same on both sides, because a tag is a
 * slug in a URL either way.
 *
 * `market` is the board the page shows, and it travels too when it is not the Humans board — the
 * claim form's default — so a door on the Teams board opens a claim on the Teams board (spec 032).
 * The value is the API's word (`team`), which both forms read; the Humans door is unchanged, byte
 * for byte, and leaves the dashboard free to default to the seller's own kind.
 */
export function claimHref(target: ClaimTarget | undefined, tag: string, market?: Market): string {
  const slug = encodeURIComponent(tag);
  const board = market && market !== "human" ? `&${claimField(target, "market")}=${market}` : "";
  return target?.element ? `/claim?tag=${slug}${board}` : `/dashboard?claim_tag=${slug}${board}`;
}

/**
 * What a page TELLS a seller is about to happen when they walk through the door.
 *
 * Copy, in this module, on purpose. Sentences beside these forms must not describe
 * the dashboard hand-off as though it were the only one — "the form opens on
 * your dashboard … if you are not signed in yet you will be asked to" — and on a checkout
 * deployment that was not merely stale: it was the 401 written down as a feature. A door and its
 * description are one decision, and splitting them across two files is how they came apart.
 */
export function claimDoorCopy(target: ClaimTarget | undefined): string {
  return target?.element
    ? "The next page takes the payment and puts you on the board. You do not need an account " +
        "first: paying is what creates one. Selling also needs a handle, a page at " +
        `${siteHost()}/@<you>, and the claim asks for it if you have not picked one yet.`
    : "The form opens on your dashboard with these filled in; if you are not signed in yet you " +
        "will be asked to, and you come straight back to it. Selling needs a handle (a page at " +
        `${siteHost()}/@<you>), and the dashboard is where you claim one.`;
}

/**
 * The same sentence for a mint door, which hands over a tag and no money.
 *
 * Shorter than {@link claimDoorCopy}, because the block above it has already said what a claim
 * costs; this one only has to be true about where the button goes.
 */
export function mintDoorCopy(target: ClaimTarget | undefined): string {
  return target?.element
    ? "The button opens the claim with the tag filled in, and a signed-out seller can finish it " +
        "there, because paying is what creates the account."
    : "Claiming rank needs an Ever Now account. The form opens on your dashboard, and you will be " +
        "asked to sign in if you are not already.";
}
