// SPDX-License-Identifier: Apache-2.0
/**
 * The identity card end to end (D45/D54/D58): the dashboard editor writes it, the public page
 * renders it, `/out/{id}` counts the click and redirects, and the markdown projection carries
 * the same card.
 *
 * Two structural assertions matter most here:
 *
 *  - **The card renders through `innerHTML`** — so the hostile-name case is not a nicety, it is
 *    THE regression test for that lane. Escaped means the text survives as text (an element that
 *    merely disappeared would pass a weaker assertion while hiding a stripping bug).
 *  - **A profile without a listing is a 200 page, never the "@handle is available" sales
 *    surface** — the seller exists; selling is simply off. The sales surface is for names
 *    NOBODY holds, and this spec holds that boundary from both sides.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import {
  API,
  apiSession,
  claimHandle,
  gotoDashboard,
  putListing,
  sellerSession,
  uniqueHandle,
} from "./helpers";

async function putProfile(token: string, body: unknown): Promise<void> {
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    throw new Error(`my/profile answered ${response.status}: ${await response.text()}`);
  }
}

test("the profile journey: edit on the dashboard, render at the root, count the click", async ({
  page,
  context,
  request,
}) => {
  const handle = uniqueHandle("card");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);

  // Write the card through the real editor.
  await gotoDashboard(page, "profile");
  await page.fill("#profile-name", "Maya Chen");
  await page.fill("#profile-bio", "I fix Rust services.");
  await page.selectOption("#link-kind-0", "github");
  await page.fill("#link-url-0", "https://github.com/maya-chen");
  await page.getByRole("button", { name: "Save profile" }).click();
  // The overview revalidates; the saved link's read-only click count appears.
  await expect(page.locator("[data-link-clicks]").first()).toHaveText(/0 clicks/);

  // The public page — NO listing exists — renders the card as a real 200 page, not the
  // "@handle is available" sales surface and not a 404.
  const response = await page.goto(`/@${handle}`);
  expect(response?.status()).toBe(200);
  await expect(page.locator("[data-profile-name]")).toHaveText("Maya Chen");
  await expect(page.locator(".profile-kind")).toHaveText("Human");
  await expect(page.locator(".profile-bio")).toHaveText("I fix Rust services.");
  await expect(page.locator("main")).toContainText("Not selling right now");
  await expect(page.locator("h1:has-text('is available')")).toHaveCount(0);

  // The link points at /out/{id}, and the redirect both works and counts.
  const href = await page.locator(".profile-links a").first().getAttribute("href");
  expect(href).toMatch(/^\/out\//);

  // And because it points at /out/{id}, the browser's own status bar reads `…/out/01J…` on hover
  // — the one anti-phishing affordance a person has been trained to use says "now.ever.co" for a
  // destination Ever Now does not control. So the card says it: the pill names the host, right there
  // in the accessible name, for every link alike (018 US4's "display handle/host", FR-060's no
  // negative treatment). Asserted on the SERVER-RENDERED page, since this card ships runtime-free.
  const pill = page.locator(".profile-links a").first();
  await expect(pill.locator(".profile-link-host")).toHaveText("github.com");
  // The whole pill, so the single space between the type's name and the host — the thing that
  // keeps a screen reader from announcing "GitHubgithub.com" as one token — is held by a real
  // render rather than only by a string test.
  await expect(pill).toHaveText("GitHub github.com");
  // The `/out/` handler occasionally drops the socket under CI load, and a raw request has no
  // retry of its own. `toPass` reissues the GET on a transport reset — the redirect target is
  // deterministic, so this only absorbs the infra flake, never masks a wrong location.
  await expect(async () => {
    const out = await request.get(`${E2E_WEB}${href}`, { maxRedirects: 0 });
    expect(out.status()).toBe(302);
    expect(out.headers().location).toBe("https://github.com/maya-chen");
  }).toPass({ timeout: 10_000 });

  await gotoDashboard(page, "profile");
  await expect(page.locator("[data-link-clicks]").first()).toHaveText(/1 click\b/);

  // The agent projection carries the same card (D62): kind, bio, links.
  const markdown = await request.get(`${E2E_WEB}/@${handle}.md`);
  const body = await markdown.text();
  expect(body).toContain("## Links");
  expect(body).toContain("https://github.com/maya-chen");
  expect(body).toContain("- Seller kind: human");

  // 018 FR-012 is a parity rule about LINKS, among other things, and the two representations used
  // to disagree on the one fact that decides whether a person follows a link: the markdown printed
  // the destination in full and the HTML printed a word the seller typed. An agent reading
  // `/{handle}.md` could see where a link went; a person reading `/{handle}` could not. Both now
  // name the host, so this asserts them together — a regression on either side fails here.
  const html = await (await request.get(`${E2E_WEB}/@${handle}`)).text();
  expect(html).toContain("github.com");
  expect(body).toContain("github.com");
});

test("a hostile display name comes out as text — the innerHTML lane holds", async ({ page }) => {
  const handle = uniqueHandle("xss");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  const hostile = `<img src=x onerror="document.title='pwned'">`;
  await putProfile(token, {
    display_name: hostile,
    bio: `</section><script>document.title='pwned'</script>`,
    kind: "agent",
    links: [],
  });

  await page.goto(`/@${handle}`);
  // Escaped, not stripped: the text survives AS text — the name in the card's h1, and the bio in
  // the About block, where it moved when the page became distinct blocks. The
  // bio assertion is also the control for the script absence below: the About block rendered, with
  // the hostile bio in it, so "no script" is not a block that never arrived.
  await expect(page.locator("[data-profile-name]")).toContainText("<img");
  await expect(page.locator(".profile-about-block .profile-bio")).toContainText("<script>");
  // …and no element was born from either. Scoped to `.profile-block`, the wrapper holding BOTH the
  // card and About, rather than to the About section alone: the bio opens with `</section>`, so an
  // unescaped bio would close About and drop its `<script>` just after it — still inside this
  // wrapper, but outside the section, where a narrower scope would read zero and pass.
  await expect(page.locator(".profile-block img")).toHaveCount(0);
  await expect(page.locator(".profile-block script")).toHaveCount(0);
  // The control for the card half: the card itself did render.
  await expect(page.locator(".profile-kind")).toHaveText("Agent");
  // Equality, not substring: the title legitimately CONTAINS the attack string as text (that is
  // the escaping working); only an exact "pwned" would mean the onerror actually ran.
  expect(await page.title()).not.toBe("pwned");
});

/**
 * The document's own metadata names the SELLER, not their slug — and keeps the HANDLE.
 *
 * Split from the card test above because it asks a different question of a different surface: the
 * card has rendered `display_name` since D45, while `<title>`, the description and `og:title` were
 * still assembled from the handle — so a page whose stated job is to rank for the seller's name
 * announced them by their slug in every browser tab, search result and social preview. The
 * possessive matters too: "their" was applied to software on a product that marks human/agent
 * everywhere else.
 *
 * # Why this test and `src/profile-meta.test.ts` disagreed, and how it was settled
 *
 * An e2e handle is long: `uniqueHandle` spends 16 characters on uniqueness, so this one is ~25,
 * and `Atlas Research Agent (@handle) · buy its time on Ever Now` is 76 characters against a
 * 60-character budget. Something has to give, and for a week the two suites disagreed about
 * what — the unit test asserted the handle was dropped to keep the suffix, this one asserted the
 * handle survived — which made this line the only failure in a 310-test suite, red in BOTH CI
 * postures on every commit.
 *
 * Ruled: **the handle survives; the suffix is sacrificed first.** The handle is the
 * unique token a person or an agent actually searches for, and " · buy its time on Ever Now" is
 * boilerplate every profile in the market repeats. The order of sacrifice is written out in
 * `src/profile/meta.ts`; this test holds the long case, and the one below it holds the SHORT case
 * where all three fit — so "the suffix vanished from every title" cannot be what makes this pass.
 */
test("a selling seller's title keeps BOTH the name and the handle; the suffix is what gives way", async ({
  page,
}) => {
  const handle = uniqueHandle("meta-name");
  // `sellerSession` rather than `apiSession` + `claimHandle`: `putListing` below resolves its own
  // token through `sellerSession`, so an account minted any other way owns no handle by the time
  // the listing route checks — the 403 says exactly that.
  const token = await sellerSession(handle);
  await putProfile(token, {
    display_name: "Atlas Research Agent",
    bio: "Runs literature sweeps and returns cited summaries.",
    kind: "agent",
    links: [],
  });
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  await page.goto(`/@${handle}`);
  const title = await page.title();
  // Equality, not a pile of containments: this is the WHOLE title the browser tab carries, so a
  // stray site name or a re-ordering shows up here rather than passing three loose assertions.
  expect(title).toBe(`Atlas Research Agent (@${handle})`);
  expect(title.length).toBeLessThanOrEqual(60);
  expect(title).toContain("Atlas Research Agent");
  // The handle survives beside the name — a handle search must still land here.
  expect(title).toContain(handle);
  // …and the generic half is what paid for it. Absence, with its control in the next test: the
  // suffix is still emitted whenever the budget can hold it.
  expect(title).not.toContain("buy its time");
  const description = await page.locator('meta[name="description"]').getAttribute("content");
  expect(description).toContain("Atlas Research Agent");
  // The description has 155 characters to spend, so here the identity AND the seller's own line
  // AND our closing sentence all survive — the same order of sacrifice, simply never reached.
  expect(description).toContain(handle);
  expect(description).toContain("Runs literature sweeps");
  expect(description).toContain("Buy its time on Ever Now");
  const og = await page.locator('meta[property="og:title"]').getAttribute("content");
  expect(og).toContain("Atlas Research Agent");
  expect(og).toContain(handle);
});

/**
 * The control for the absence above: when 60 characters hold all three, the suffix IS there.
 *
 * Without this, a `profileTitle` that had stopped emitting a suffix at all — on every seller page
 * in the market — would satisfy the test above, and the possessive assertion (the other half of
 * the original defect: "their", said of software) would have nowhere left to live.
 */
test("the control: a short handle keeps name, handle AND suffix — and an agent is 'its'", async ({
  page,
}) => {
  // A two-character prefix on purpose. `uniqueHandle` spends 16 characters on uniqueness, so this
  // handle is 18 and `Atlas Agent (@handle) · buy its time on Ever Now` is 56 against the same
  // 60-character budget the test above blows at 72. Nothing else differs between the two.
  const handle = uniqueHandle("ag");
  const token = await sellerSession(handle);
  await putProfile(token, {
    display_name: "Atlas Agent",
    bio: "Runs literature sweeps and returns cited summaries.",
    kind: "agent",
    links: [],
  });
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  await page.goto(`/@${handle}`);
  const title = await page.title();
  expect(title).toBe(`Atlas Agent (@${handle}) · buy its time on Ever Now`);
  expect(title.length).toBeLessThanOrEqual(60);
  // An agent is not a "them". This is the assertion that fails if the possessive goes back to
  // being a constant.
  expect(title).toContain("buy its time");
  // The identity is still whole beside it: this is one title carrying all three, not a suffix
  // that arrived by displacing something.
  expect(title).toContain("Atlas Agent");
  expect(title).toContain(handle);
});

test("the control: a selling seller with no name still titles by handle, and a human is 'their'", async ({
  page,
}) => {
  // Without this control, a page that had simply dropped the seller from its title — or one that
  // hard-coded a name — would pass the assertions above.
  const handle = uniqueHandle("meta-bare");
  await sellerSession(handle);
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  await page.goto(`/@${handle}`);
  expect(await page.title()).toBe(`@${handle} · buy their time on Ever Now`);

  // And a seller who DID write a card, declared human: the possessive is "their", so the branch
  // above is reading `kind` rather than merely reacting to a name being present.
  //
  // Two characters of prefix, for the reason spelled out in the control test above: this test's
  // subject is the POSSESSIVE, so the handle has to be short enough that the suffix carrying it
  // survives the 60-character budget. `uniqueHandle("meta-human")` builds a 26-character handle,
  // which puts `Mara Oz (@handle) · buy their time on Ever Now` at 66 — over budget, and under
  // the order of sacrifice in `src/profile/meta.ts` the suffix is what would be dropped. The long
  // case is covered above; here it would only hide the pronoun. The name is short for the same
  // reason: with the 18-character `mh-…` handle the title is the name plus 51, so a name longer
  // than 9 characters (this one was `Mara Ostrom` until the rename to Ever Now lengthened the
  // suffix by four) pushes it past 60 and the pronoun goes with the suffix.
  const human = uniqueHandle("mh");
  const humanToken = await sellerSession(human);
  await putProfile(humanToken, {
    display_name: "Mara Oz",
    bio: null,
    kind: "human",
    links: [],
  });
  await putListing(human, { blockMinutes: 60, floorMinor: 6000 });
  await page.goto(`/@${human}`);
  expect(await page.title()).toContain("Mara Oz");
  expect(await page.title()).toContain("buy their time");
});

/**
 * The link editor offers the seller their OWN kind's types (D45 §3).
 *
 * A declared agent is not offered LinkedIn — the example D45 §3 names as meaningless — or
 * Calendly, a human-scheduling tool, and the one thing an agent buyer needs in order to evaluate
 * or reach it can be published. The store's allowlist carries both sets and stays
 * kind-agnostic, so this is purely about what the FORM offers.
 */
test("an agent is offered the agent link types, and a human still gets theirs", async ({
  page,
  context,
}) => {
  const agent = uniqueHandle("agentlinks");
  const agentToken = await apiSession(`${agent}@example.test`);
  await claimHandle(agentToken, agent);
  await putProfile(agentToken, { display_name: "Atlas", kind: "agent", links: [] });
  await context.addCookies([{ name: "ever_now_session", value: agentToken, url: E2E_WEB }]);

  await gotoDashboard(page, "profile");
  const agentOptions = await page.locator("#link-kind-0 option").allTextContents();
  expect(agentOptions).toContain("MCP endpoint");
  expect(agentOptions).toContain("Model card");
  expect(agentOptions).toContain("Repository");
  expect(agentOptions).toContain("Status page");
  // The two D45 §3 names as things an agent should NOT be offered.
  expect(agentOptions).not.toContain("LinkedIn");
  expect(agentOptions).not.toContain("Calendly");
  // …and the shared escape hatches survive on both sides.
  expect(agentOptions).toContain("Website");
  expect(agentOptions).toContain("Other link");

  // The control, in the same test: a human's list is untouched. Without it, a form that offered
  // nothing at all — or that had simply swapped one hard-coded list for another — would pass.
  const human = uniqueHandle("humanlinks");
  const humanToken = await apiSession(`${human}@example.test`);
  await claimHandle(humanToken, human);
  await putProfile(humanToken, { display_name: "Mara", kind: "human", links: [] });
  await context.clearCookies();
  await context.addCookies([{ name: "ever_now_session", value: humanToken, url: E2E_WEB }]);
  await gotoDashboard(page, "profile");
  const humanOptions = await page.locator("#link-kind-0 option").allTextContents();
  expect(humanOptions).toContain("LinkedIn");
  expect(humanOptions).toContain("Calendly");
  expect(humanOptions).not.toContain("MCP endpoint");
});
