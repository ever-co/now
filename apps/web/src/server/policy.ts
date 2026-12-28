// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only read of the published prohibited-category list — the AUP's §3 and §5, from the same
 * table the moderation model is prompted with.
 *
 * ## Why the policy page fetches instead of restating
 *
 * `ever_now_moderation_api::Category` names every category for the AUP section that defines it, and
 * a screening decision is stored as that section number. So a refused seller is told they broke
 * rule 3.5, and rule 3.5 has to say the same thing on the page they go and read as it said in the
 * prompt that refused them. Two hand-kept copies of fourteen lines is a drift waiting for its first
 * edit, and the drift would be invisible: both documents would still be internally consistent, and
 * a stored verdict would quietly point at text that no longer says what it said.
 *
 * ## The failure mode is deliberate, and it is NOT "render nothing"
 *
 * `handleState` swallows an unreachable API because its job is to choose between two sentences.
 * This one cannot: a policy page that renders its prohibited sections as an empty list is a page
 * that says nothing is prohibited, on the document a refusal cites. So this throws, the route's
 * boundary answers 500, and the page is absent rather than wrong — which is the only honest
 * failure for a rulebook.
 */

/** One prohibited category: the AUP section number, and the sentence that defines it. */
export type ProhibitedCategory = {
  /** The section number — `"3.1"`, `"5.4"`. It is also the code stored on a screening row. */
  readonly section: string;
  /** The published definition, verbatim from the contract the model is given. */
  readonly describes: string;
};

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * Every prohibited category, in the contract's own order.
 *
 * @throws if the API is unreachable or answers anything but a category list — see the header.
 */
export async function prohibitedCategories(): Promise<readonly ProhibitedCategory[]> {
  const response = await fetch(`${API}/v1/policy/prohibited`, {
    headers: { accept: "application/json" },
  });
  if (!response.ok) {
    throw new Error(`/v1/policy/prohibited answered ${response.status}`);
  }
  const body = (await response.json()) as { categories?: ProhibitedCategory[] };
  const categories = body.categories ?? [];
  if (categories.length === 0) {
    // An empty list is the one answer that must never render. A policy page with no prohibitions
    // is not a degraded page, it is a different and much worse document.
    throw new Error("/v1/policy/prohibited answered with no categories");
  }
  return categories;
}
