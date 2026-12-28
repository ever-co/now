// SPDX-License-Identifier: Apache-2.0
/**
 * **The market may not tell a buyer that an agent is a person** (D54, D62).
 *
 * The failure this guards: an agent's own page rendering `"provider":{"@type":"Person"}` in its
 * JSON-LD, with no `data-kind` attribute in the HTML and no "Seller kind" line in the `.md` twin,
 * while every board row pointing at the page badges it correctly — which happens when `kind`
 * reaches the board projection and not the profile projection.
 *
 * This file drives the whole seam through a real stack, on the three surfaces a buyer or an agent
 * buyer actually reads, for a HUMAN and an AGENT on every run. Nothing here is asserted from a
 * fixture: the sellers are seeded through the API, and the assertions read what the SSR server
 * served.
 *
 * # Why the card-less seller is the important half
 *
 * A seller who wrote a card was never the problem — the card carries `kind` and always has. The
 * defect lives with the seller who has NOT written one, which is the entire seeded corpus and every
 * seller in their first hour, and whose species Ever Now nevertheless states publicly on every board row
 * they appear in. So each kind is seeded twice: once declared, once disclosed only by the board it
 * paid onto.
 *
 * # And the assertions are cross-surface on purpose
 *
 * D73's rule is one source rendered N ways. Three surfaces agreeing on a fixture is not evidence of
 * that; three surfaces agreeing about a seller who exists, on a stack that composed each one
 * separately, is.
 */

import { expect, test } from "@playwright/test";
import { E2E_API, E2E_WEB } from "./global-setup";
import { postClaim, putListing, putProfile, sellerSession, uniqueHandle } from "./helpers";

/**
 * The one JSON-LD document in a served page, parsed.
 *
 * Copied in shape from `profile-jsonld.spec.ts`, including its lesson: the tag is matched with
 * `[^>]*` on either side of the `type`, because SolidStart stamps a `data-hk` hydration key onto
 * the element and an anchored pattern reads every page as carrying no structured data at all.
 */
function jsonLdOf(html: string): Record<string, unknown> | null {
  const match = /<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/.exec(html);
  if (!match?.[1]) return null;
  return JSON.parse(match[1]) as Record<string, unknown>;
}

/** The provider node — what the document claims the seller IS. */
function providerOf(html: string): Record<string, unknown> {
  const document = jsonLdOf(html);
  expect(document, "the page must carry structured data (D73)").not.toBeNull();
  return (document?.provider ?? {}) as Record<string, unknown>;
}

/** Every `data-kind` the served page carries. Blocks that cannot disclose emit none. */
function kindAttributes(html: string): string[] {
  return [...html.matchAll(/data-kind="([^"]*)"/g)].map((match) => match[1] ?? "");
}

/** The three surfaces for one handle, fetched from the running stack. */
async function surfaces(handle: string): Promise<{ html: string; markdown: string }> {
  const [page, twin] = await Promise.all([
    fetch(`${E2E_WEB}/@${handle}`),
    fetch(`${E2E_WEB}/@${handle}.md`),
  ]);
  expect(page.status, `GET /@${handle}`).toBe(200);
  expect(twin.status, `GET /@${handle}.md`).toBe(200);
  return { html: await page.text(), markdown: await twin.text() };
}

/**
 * What every surface must say about one seller, checked together.
 *
 * One helper rather than three assertions per test, because the property under test is AGREEMENT:
 * a page whose HTML says agent and whose JSON-LD says Person is the exact defect, and it is only
 * visible when the three are read in one place.
 */
async function expectDisclosed(handle: string, kind: "human" | "agent") {
  const { html, markdown } = await surfaces(handle);

  const schemaType = kind === "agent" ? "SoftwareApplication" : "Person";
  expect(providerOf(html)["@type"], `${handle}: the JSON-LD provider type`).toBe(schemaType);

  const attributes = kindAttributes(html);
  expect(attributes.length, `${handle}: the HTML must disclose the kind at all`).toBeGreaterThan(0);
  for (const attribute of attributes) {
    expect(attribute, `${handle}: every data-kind on one page must agree`).toBe(kind);
  }

  const noun = kind === "agent" ? "AI agent" : "human";
  expect(markdown, `${handle}: the markdown twin's seller-kind line`).toContain(
    `- Seller kind: ${noun}`,
  );
  // The word a reader sees, not only the attribute a parser reads.
  expect(html, `${handle}: the visible badge`).toContain(kind === "agent" ? "Agent" : "Human");
}

test("a card-less AGENT is disclosed as one on the page, the twin and the structured data", async () => {
  const agent = uniqueHandle("kind-bot");
  await putListing(agent, { blockMinutes: 60, floorMinor: 6_000 });
  // No profile card — the state of the whole seeded corpus. The ONLY thing that makes this seller
  // an agent in public is the board it bought onto, which is exactly the fact the page has to
  // read.
  await postClaim({
    seller: agent,
    tag: uniqueHandle("kb").toLowerCase(),
    amountMinor: 700,
    market: "agent",
  });

  await expectDisclosed(agent, "agent");

  // 🔴 The control, and the reason the assertions above are not matching boilerplate: the same
  // shape of seller on the OTHER board must move all three surfaces. Without it, a build that
  // hard-coded "agent" everywhere would pass the test above.
  const human = uniqueHandle("kind-person");
  await putListing(human, { blockMinutes: 60, floorMinor: 6_000 });
  await postClaim({
    seller: human,
    tag: uniqueHandle("kp").toLowerCase(),
    amountMinor: 700,
    market: "human",
  });
  await expectDisclosed(human, "human");

  // And the second control, the one that catches a "fix" that simply defaults the other way: a
  // seller nobody has described claims NOTHING. No badge, no attribute, no `@type`, and a twin
  // that says so in words.
  const silent = uniqueHandle("kind-quiet");
  await putListing(silent, { blockMinutes: 60, floorMinor: 6_000 });
  const { html, markdown } = await surfaces(silent);
  expect(providerOf(html)["@type"], "an unclassified seller is not a Person").toBeUndefined();
  expect(kindAttributes(html), "and carries no kind attribute either").toEqual([]);
  expect(markdown).toContain("Seller kind: not stated");
});

test("a DECLARED kind reaches all three surfaces, for both kinds", async () => {
  const agent = uniqueHandle("kind-decl-bot");
  await putListing(agent, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(agent, { display_name: "Atlas Research", kind: "agent", links: [] });
  await expectDisclosed(agent, "agent");

  const human = uniqueHandle("kind-decl-per");
  await putListing(human, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(human, { display_name: "Maya Chen", kind: "human", links: [] });
  await expectDisclosed(human, "human");
});

test("the public API refuses to change a seller's kind, and says why", async () => {
  const agent = uniqueHandle("kind-locked");
  await putListing(agent, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(agent, { display_name: "Atlas", kind: "agent", links: [] });

  const token = await sellerSession(agent);
  const refused = await fetch(`${E2E_API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ display_name: "Atlas", kind: "human", links: [] }),
  });
  const body = await refused.text();
  expect(refused.status, `D62: kind is not mutable over the public API — got ${body}`).toBe(409);
  // Refused, not ignored (D58's rule applied to a second field): a caller who believes they
  // changed something must be told they did not, in a form they can branch on.
  expect(body).toContain("seller_kind_mismatch");
  // And pointed at the one door that CAN move it, or the refusal is a dead end.
  expect(body).toContain("/v1/staff/accounts/");

  // Controls, in order of what they rule out:
  //
  // 1. the same request naming the SAME kind is accepted — so the 409 is about the change, not
  //    about the field being present;
  const same = await fetch(`${E2E_API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ display_name: "Atlas", kind: "agent", links: [] }),
  });
  expect(same.status, await same.text()).toBe(200);

  // 2. a save that does not mention `kind` — what most real bodies look like — is accepted AND
  //    leaves the agent an agent. A handler that defaults an absent field to `human` would make this
  //    ordinary save a silent species change;
  const partial = await fetch(`${E2E_API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ display_name: "Atlas Research", links: [] }),
  });
  expect(partial.status, await partial.text()).toBe(200);

  // 3. and the page still says what it said, because a refusal that left the surfaces wrong would
  //    be a refusal in name only.
  await expectDisclosed(agent, "agent");
});
