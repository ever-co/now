// SPDX-License-Identifier: Apache-2.0
/**
 * D88's retired handle: the fourth answer `now.ever.co/{name}` can give, and the only one about the past.
 *
 * The page is `now.ever.co/@{name}`, and the bare address answers the same while
 * `EVER_NOW_BARE_HANDLE_PAGES` is on (this stack's default), so both are held here.
 *
 * # Why 410 and not 404
 *
 * The root namespace already had three answers and each is a different sentence to a different
 * reader: **nobody holds it** is a 404 that offers the name for sale, **somebody holds it** is a
 * quiet 200, and **it was retired** is this. A 404 says "there is nothing here and there may never
 * have been" — which, on this site, is said alongside an invitation to take the name. For a handle
 * that was somebody's and ended, that invitation is the bug: the name is not inventory, and a
 * person following an old link is owed the difference between "never existed" and "gone". A
 * crawler is owed it too, and drops a 410 faster than it retires a 404.
 *
 * # Why every assertion here is about what the page does NOT say
 *
 * Spec 007's data model: *"Public lookup/claim projects only reason-free `410 handle_gone`;
 * retirement reason, prior owner and release eligibility remain private."* So the risk is not that
 * the status is wrong — a status is one line and it is obvious when it breaks. The risk is a body
 * that varies with the reason, or a "claim it" link that quietly becomes the release surface D88
 * says not to build. Both of those pass a status assertion.
 *
 * Every fixture below is therefore retired WITH a reason and a prior owner written into the private
 * columns, so an absent reason in the response is a projection decision rather than an empty table.
 *
 * # Why the fixture is SQL
 *
 * There is no route that retires a handle, deliberately: D88 is applied *without* a release
 * surface, and retirement is an operator action with no public verb. The suite writes the row the
 * way an operator would, which is also the honest test — it is the state the product must handle,
 * however it arrives.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, putProfile, sellerSession, sql, uniqueHandle } from "./helpers";

const WEB = E2E_WEB;

/** Retires `handle`, with the two private facts populated so their absence can mean something. */
async function retire(handle: string): Promise<void> {
  await sql(
    "INSERT INTO handle_retirement (handle, reason, prior_account) VALUES ($1, $2, $3) " +
      "ON CONFLICT (handle) DO NOTHING",
    [handle, "operator note: closed at the seller's request", "01JE2ERETIREDPRIORACCOUNT"],
  );
}

test("a retired handle is 410, reason-free, and not for sale", async () => {
  const gone = uniqueHandle("e2e-gone");
  await retire(gone);

  for (const address of [`/@${gone}`, `/${gone}`]) {
    await expectRetired(address, gone);
  }
});

test("every other address of a retired name is gone too: the twin, /t/ and the API", async () => {
  // A rename retires the old name, and old links reach it by every spelling: the Markdown twin
  // (by `.md` and by `Accept`), the legacy `/t/` address and the API's own card read. A 404 on any
  // of them says "this name is for sale", which a retired name never is again.
  const gone = uniqueHandle("e2e-gone-twin");
  await retire(gone);

  const twins: [string, string][] = [
    [`/@${gone}.md`, "text/plain"],
    [`/@${gone}`, "text/markdown"],
  ];
  for (const [address, accept] of twins) {
    const response = await fetch(`${WEB}${address}`, { headers: { accept } });
    expect(response.status, `${address} (${accept}) is gone, not missing`).toBe(410);
    expect(response.headers.get("x-robots-tag")).toBe("noindex");
    const body = await response.text();
    expect(body).toContain(`@${gone} is retired`);
    expect(body, "the 404 sentence means the name is for sale").not.toContain("lists no time");
    expect(body).not.toContain("at the seller's request");
  }

  const legacy = await fetch(`${WEB}/t/${gone}`, { redirect: "manual" });
  expect(legacy.status, "/t/ still moves permanently to the @ address").toBe(301);
  expect(legacy.headers.get("location")).toMatch(new RegExp(`/@${gone}$`));

  const card = await fetch(`${API}/v1/profiles/${gone}`);
  expect(card.status, "the API's card read answers like the page").toBe(410);
  expect(await card.text()).not.toContain("at the seller's request");
});

/** The retired page at `address`, and everything it must not say. */
async function expectRetired(address: string, gone: string): Promise<void> {
  const response = await fetch(`${WEB}${address}`, { headers: { accept: "text/html" } });
  expect(response.status, `${address}: a retired name is gone, not missing`).toBe(410);

  const html = await response.text();

  // It says what happened, in the reader's terms — naming the handle once, `@` and all.
  expect(html).toContain("is retired");
  expect(html).not.toContain(`@@${gone}`);

  // And says nothing the policy protects. The reason and the prior owner are in the database for
  // this exact handle — that is what makes these four assertions evidence rather than a tautology.
  expect(html).not.toContain("at the seller's request");
  expect(html).not.toContain("01JE2ERETIREDPRIORACCOUNT");
  expect(html).not.toContain("suspend");
  expect(html.toLowerCase()).not.toContain("reason");

  // Not inventory. The available-handle 404 one branch away offers the name and links the two
  // doors that would take it — "Sign in and claim it from your dashboard". This page must offer
  // neither, because offering one would be the release surface D88 says not to build.
  //
  // Asserted on the LINKS rather than on a phrase: the body does contain the words "claim it", in
  // the sentence that says nobody can. A phrase match would have failed on correct copy, which is
  // how an assertion ends up being loosened until it stops meaning anything.
  expect(html).not.toContain("is available");
  const main = html.slice(html.indexOf("data-handle-retired"), html.indexOf("</main>"));
  expect(main, "a retired page must not link the sign-in door").not.toContain('href="/login"');
  expect(main, "a retired page must not link the dashboard").not.toContain('href="/dashboard"');

  // noindex, and no canonical — a retired name has nothing to rank, and a canonical would ask a
  // crawler to keep the URL it was just told is gone.
  expect(html).toMatch(/<meta[^>]+name="robots"[^>]+content="noindex"/);
  expect(html).not.toContain('rel="canonical"');
}

test("CONTROL: the other two states are untouched — available still sells, held is still quiet", async () => {
  // Without this test the one above passes on a build that answered 410 for every name on the site.
  const free = uniqueHandle("e2e-free");
  const taken = uniqueHandle("e2e-taken");
  await sellerSession(taken);
  await putProfile(taken, { bio: null });
  for (const at of ["@", ""]) {
    const available = await fetch(`${WEB}/${at}${free}`, { headers: { accept: "text/html" } });
    expect(available.status, "an unheld name is still a 404 that offers itself").toBe(404);
    expect(await available.text()).toContain("is available");

    const held = await fetch(`${WEB}/${at}${taken}`, { headers: { accept: "text/html" } });
    expect(held.status, "a seller with a card is a real page").toBe(200);
  }
});

test("the claim door answers 410 for a retired name, and the database refuses it anyway", async () => {
  const gone = uniqueHandle("e2e-gone-claim");
  await retire(gone);

  // A signed-in seller who has not claimed a name yet is the only actor who can reach this.
  const claimant = uniqueHandle("e2e-claimant");
  const token = await sellerSession(claimant);

  const refused = await fetch(`${API}/v1/handles/claim`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({ handle: gone }),
  });
  expect(refused.status, "a retired name cannot be claimed").toBe(410);
  // The token is a FIELD now — refusals are RFC 9457 problem documents — and it is still the
  // whole of `detail`, so nothing that read the bare body has lost anything it can recover.
  const document = (await refused.json()) as { code?: string; detail?: string; status?: number };
  expect(document.code, "a retired name must refuse with a token a client can branch on").toBe(
    "handle_gone",
  );
  expect(document.detail).toBe("handle_gone");
  expect(document.status).toBe(410);

  // The row did not move. Asserted rather than assumed, because a 410 rendered over a write that
  // happened anyway is precisely the failure a status assertion cannot see.
  const rows = await sql<{ count: string }>(
    "SELECT count(*) AS count FROM account WHERE handle = $1",
    [gone],
  );
  expect(rows[0]?.count, "the retired handle was written onto an account").toBe("0");
});

test("the public state read names the third state, and carries no private column", async () => {
  const gone = uniqueHandle("e2e-gone-state");
  await retire(gone);

  const response = await fetch(`${API}/v1/handles/${gone}`, {
    headers: { accept: "application/json" },
  });
  expect(response.status).toBe(200);
  const body = (await response.json()) as Record<string, unknown>;
  expect(body.state).toBe("retired");
  expect(typeof body.retired_at).toBe("string");

  const serialised = JSON.stringify(body);
  expect(serialised).not.toContain("at the seller's request");
  expect(serialised).not.toContain("01JE2ERETIREDPRIORACCOUNT");
});
