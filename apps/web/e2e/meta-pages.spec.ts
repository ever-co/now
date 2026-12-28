// SPDX-License-Identifier: Apache-2.0
/**
 * The meta/transparency surface: /stats, /about, /tos, robots.txt and the sitemaps.
 *
 * Everything here is asserted on the RAW response — `request.get`, never a browser page — because
 * the property under test is that these surfaces are complete without JavaScript: the numbers are
 * in the server HTML, the crawl policy is plain text, the sitemaps are real XML. A browser test
 * would pass even if the content only existed after hydration, which is exactly the failure these
 * pages must not have.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN, postClaim, putProfile, sql, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

test("/stats renders its numbers server-side", async ({ request }) => {
  const response = await request.get(`${WEB}/stats`);
  expect(response.status()).toBe(200);
  const body = await response.text();

  // A tile label proves the page rendered; the data-value attribute proves a FIGURE rendered —
  // it is written server-side per tile, so a digit here cannot come from client hydration.
  expect(body).toContain("Sellers listed");
  expect(body).toContain("Hours sold");
  expect(body).toMatch(/data-value="[^"]*\d/);
  // The page's claim to be believed ships with the numbers.
  expect(body).toContain(
    "Computed live from the same database the product runs on, with no analytics mirror.",
  );
});

/**
 * The PRE-BUILT half of row 13: the tiles are wired to the live patcher in the SERVER response.
 *
 * This can only be asserted here. A browser test would pass on a grid that only gained its live
 * attributes after hydration — and this page ships no framework runtime at all, so a grid that
 * needed hydration would never become live for anyone. The moving-figure half needs a real stream
 * and a real claim: `e2e/stats-live.spec.ts`.
 */
test("/stats' tiles are wired to the live patcher in the server HTML", async ({ request }) => {
  const response = await request.get(`${WEB}/stats`);
  expect(response.status()).toBe(200);
  const body = await response.text();

  // The grid declares the surface and the topics it listens on — the ranks plugin publishes
  // `rank.claimed` on `boards/{locale}/{market}`, locale empty on the unscoped boards. A typo here
  // is silent: the page would subscribe to a topic nobody writes to and simply never move.
  expect(body).toContain("data-live-counters");
  // Three boards since spec 032: a team's claim moves the rank spend too (FR-011).
  expect(body).toContain('data-live-topics="boards//human,boards//agent,boards//team"');
  // A FIGURE per tile, server-side: `data-raw` is the integer the API sent, written beside the
  // string, so a digit here cannot have come from a script.
  expect(body).toMatch(/data-counter="rank_spend_today_minor"[^>]*data-raw="\d+"/);
  expect(body).toMatch(/data-counter="seconds_delivered"[^>]*data-format="hours"/);
  // The bundle: the counter patcher, not the board one. Spec 001 NFR-1's 2 KB is a budget per
  // VISITOR, and /stats has no board for live.js to reorder.
  expect(body).toContain('src="/counters.js"');
  expect(body).not.toContain('src="/live.js"');
  // The control for those absences: the page that DOES have a board still ships the board patcher,
  // so "no live.js" above is a fact about /stats rather than about a renamed file.
  const board = await (await request.get(`${WEB}/`)).text();
  expect(board).toContain('src="/live.js"');
});

test("/about states the fee example and the paid-rank disclosure", async ({ request }) => {
  const response = await request.get(`${WEB}/about`);
  expect(response.status()).toBe(200);
  const body = await response.text();

  // The worked example (D32): $100 sale → buyer charged $105, seller receives $90.
  expect(body).toContain("the buyer is charged $105 and the seller receives $90");
  // The ranked-placement disclosure (D48), in the page's own words.
  expect(body).toContain("Rank on a tag board is what you pay");
});

/**
 * The first half of the /about acceptance: "renders as pre-built HTML whose counters still update
 * live after paint". PRE-BUILT is a property of this raw response and can only be asserted here —
 * a browser test would pass on a strip that only existed after hydration, which is the exact
 * failure this page must not have (it ships no framework runtime at all, so a strip that needed
 * hydration would never appear for anyone).
 *
 * The "update live" half needs a real stream and a real claim: `e2e/live-patch.spec.ts`.
 */
test("/about's counter strip is in the server HTML, wired to the live patcher", async ({
  request,
}) => {
  const response = await request.get(`${WEB}/about`);
  expect(response.status()).toBe(200);
  const body = await response.text();

  // A FIGURE, server-side, per counter: `data-raw` is written beside the text, so a digit here
  // cannot have come from a script.
  expect(body).toMatch(/data-counter="rank_spend_today_minor"[^>]*data-raw="\d+"/);
  expect(body).toMatch(/data-counter="seconds_delivered"[^>]*data-raw="\d+"/);
  // The counters are labelled in the HTML too — a strip of bare numbers discloses nothing.
  expect(body).toContain("Paid for rank today");
  expect(body).toContain("Hours sold");

  // The wiring the strip reads: the binding, the topics the ranks plugin actually publishes on,
  // and the script itself. A missing topic string is silent — the page subscribes to a channel
  // nobody writes to and the counters simply never move.
  expect(body).toContain("data-live-counters");
  // Three boards since spec 032: a team's claim moves the rank spend too (FR-011).
  expect(body).toContain('data-live-topics="boards//human,boards//agent,boards//team"');
  // `counters.js`, NOT `live.js`, and the exact filename is the assertion. Spec 001 NFR-1's 2 KB is
  // a budget per VISITOR, so the board patcher and this strip ship as separate artefacts; serving
  // `live.js` here would hand an /about reader ~1 KB of board-patching code their page has no
  // board for, and — because that file binds to `[data-live-list]` — would leave the strip dead
  // while every other assertion above still passed. Hence naming the file rather than matching
  // any `<script>`.
  expect(body).toContain('src="/counters.js"');
  expect(body).not.toContain('src="/live.js"');
});

test("robots.txt closes the private surfaces and blocks no AI crawler", async ({ request }) => {
  const response = await request.get(`${WEB}/robots.txt`);
  expect(response.status()).toBe(200);
  const body = await response.text();

  // The CONTROL for the absence assertion below: every Disallow line we DID write must be
  // present. If these pass, the parser demonstrably sees the real body, so the absence of
  // "GPTBot" is a fact about the policy rather than about an empty response.
  for (const line of [
    "Disallow: /dashboard",
    "Disallow: /login",
    "Disallow: /claim",
    "Disallow: /pay/",
    "Disallow: /out/",
    "Allow: /og/",
  ]) {
    expect(body).toContain(line);
  }
  expect(body).toContain(`Sitemap: ${ORIGIN}/sitemap.xml`);

  // D74 2.21: AI crawlers are deliberately allowed. A GPTBot rule appearing here means someone
  // reversed a ruling, and this test is the tripwire.
  expect(body).not.toContain("GPTBot");
});

test("/sitemap.xml is an index that references the tag sitemap", async ({ request }) => {
  const response = await request.get(`${WEB}/sitemap.xml`);
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("xml");
  const body = await response.text();

  expect(body).toContain("<sitemapindex");
  expect(body).toContain(`<loc>${ORIGIN}/sitemap-static.xml</loc>`);
  expect(body).toContain(`<loc>${ORIGIN}/sitemap-tags.xml</loc>`);
  // 016 FR-074's other two children, added on the same branch that built them. The index is the
  // only way a crawler learns either exists — the protocol has no discovery for an unlisted
  // child — so a child route that ships without its index entry is invisible.
  expect(body).toContain(`<loc>${ORIGIN}/sitemap-daily.xml</loc>`);
});

test("every child the sitemap index names actually answers", async ({ request }) => {
  // The index is a set of promises about URLs, and a promise that 404s is reported by a search
  // console against the whole suite rather than against the one file. So: read the index, then
  // fetch every child it names. This is the assertion that would have caught a chunk count
  // computed by one rule and offset by another.
  // One real seller first, so the profile children are not merely absent. The index derives the
  // chunk count from the API's `total`, and the whole loop — count, divide, name, serve — is only
  // proved by a run where at least one chunk is named.
  await putProfile(uniqueHandle("meta-idx"), { display_name: "Index Subject" });

  const index = await (await request.get(`${WEB}/sitemap.xml`)).text();
  const children = [...index.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1] ?? "");

  // Control: an index that rendered empty would pass the loop below by iterating nothing.
  expect(children.length).toBeGreaterThanOrEqual(3);
  expect(children, "the index named no profile chunk despite an eligible seller").toContain(
    `${ORIGIN}/sitemap-profiles/1.xml`,
  );

  for (const loc of children) {
    const path = loc.slice(ORIGIN.length);
    const child = await request.get(`${WEB}${path}`);
    expect(child.status(), `${path} is named by the index`).toBe(200);
    const body = await child.text();
    expect(body, path).toContain("<urlset");
    // The protocol forbids an index inside an index; a child that grew one would be silently
    // ignored by every crawler.
    expect(body, path).not.toContain("<sitemapindex");
  }
});

test("a profile sitemap chunk lists a seller, and a chunk past the end is a 404", async ({
  request,
}) => {
  // A profile card and NOTHING else — deliberately the sharp case. A seller like this is on no
  // board, and `/search` refuses an empty query, so without the sitemap their handle has no
  // inbound path at all while the dashboard tells them to share the address. A listing-only seller
  // would be the easy case: they are already linked from a board a crawler can reach.
  const seller = uniqueHandle("meta-pub");
  await putProfile(seller, { display_name: "Sitemap Subject", bio: "Findable at last." });

  const first = await request.get(`${WEB}/sitemap-profiles/1.xml`);
  expect(first.status()).toBe(200);
  expect(first.headers()["content-type"]).toContain("xml");
  const body = await first.text();
  expect(body).toContain("<urlset");
  // The whole point of the file: `now.ever.co/@{handle}` is now reachable without a board link.
  expect(body).toContain(`<loc>${ORIGIN}/@${seller}</loc>`);

  // A chunk beyond the corpus is an address that does not exist. It must NOT be an empty
  // `<urlset>` — a crawler that reads one may drop every URL it previously learned there.
  const beyond = await request.get(`${WEB}/sitemap-profiles/9999.xml`);
  expect(beyond.status()).toBe(404);
  expect(await beyond.text()).not.toContain("<urlset");

  // And the shapes that are not a chunk address at all, which would otherwise be served as a
  // duplicate of chunk 1 under an endless supply of URLs.
  for (const bogus of ["0.xml", "01.xml", "abc.xml", "1"]) {
    const response = await request.get(`${WEB}/sitemap-profiles/${bogus}`);
    expect(response.status(), bogus).toBe(404);
  }
});

test("the profile sitemap advertises no demo seller", async ({ request }) => {
  // 016 FR-083: the seeded demo corpus must stay out of the crawl surface. It is excluded
  // structurally — the demo lives in `seed_profile` and the sitemap reads `p_profiles.profile`
  // and `p_auction.listing` — and a structural absence is exactly the kind of property a
  // well-meaning "make the sitemap richer" change ends without anything going red.
  const seeded = await sql<{ handle: string }>("SELECT handle FROM seed_profile LIMIT 3");
  // The control: there really is a demo corpus to leak. Without this, an empty seed table would
  // make the assertion below pass by having nothing to look for.
  expect(seeded.length, "the demo corpus is empty, so this test proves nothing").toBeGreaterThan(0);

  // A real seller of its own, so chunk 1 exists whatever else has run: an out-of-range chunk is
  // a 404, and a 404 body contains no handle at all — which would satisfy every absence below.
  await putProfile(uniqueHandle("meta-real"), { display_name: "Not A Demo" });

  const body = await (await request.get(`${WEB}/sitemap-profiles/1.xml`)).text();
  // And the second control: the document under test is a real one with URLs in it.
  expect(body).toMatch(/<loc>[^<]+<\/loc>/);

  for (const { handle } of seeded) {
    expect(body, `demo seller ${handle} reached the sitemap`).not.toContain(
      `<loc>${ORIGIN}/@${handle}</loc>`,
    );
  }
});

test("the daily sitemap carries closed boards and withholds today", async ({ request }) => {
  const response = await request.get(`${WEB}/sitemap-daily.xml`);
  expect(response.status()).toBe(200);
  expect(response.headers()["content-type"]).toContain("xml");
  const body = await response.text();
  expect(body).toContain("<urlset");

  // FR-074 says CLOSED archives. Today's board is still moving — it changes with every claim
  // until the UTC rollover — and an entry whose content changes under a crawler teaches the wrong
  // crawl rate for every other entry beside it. `/daily` adds today back for the human spine,
  // which is the opposite need and the right call there.
  const today = new Date().toISOString().slice(0, 10);
  expect(body).not.toContain(`<loc>${ORIGIN}/daily/${today}</loc>`);
  // FR-075: no fabricated watermark, here or anywhere in the suite.
  expect(body).not.toContain("<lastmod>");
});

test("/sitemap-tags.xml lists a tag as soon as it has a claim", async ({ request }) => {
  // Seed through the product surface: a real claim on a unique tag, exactly as a seller would
  // place it. The sitemap reads the same tag index the /tags page does, so the new tag must
  // appear without any cache warm-up.
  const slug = uniqueHandle("e2e-meta");
  // Through the shared helper, which signs the claim as the seller. Posting it raw left this the
  // only claim in the suite without a credential, and under the launch posture it was the only one
  // refused — a fixture gap that reads as a broken sitemap.
  await postClaim({
    // Short prefix on purpose: a handle is capped at 30 characters, and "e2e-meta-seller-" plus a
    // timestamp and entropy went over it.
    seller: uniqueHandle("meta-sel"),
    tag: slug,
    amountMinor: 700,
  });

  const response = await request.get(`${WEB}/sitemap-tags.xml`);
  expect(response.status()).toBe(200);
  const body = await response.text();
  expect(body).toContain("<urlset");
  expect(body).toContain(`<loc>${ORIGIN}/tag/${slug}</loc>`);
});

// The legal set (Feature 025): every document the footer links stays `noindex` — and out of the
// sitemap — until its text is approved. None of them opens with a draft-review banner (D101), and
// the legal review is tracked outside this repo. So the banner's absence is asserted positively
// here, fragment by fragment: a page that grows one, in these words or in a rewording that keeps
// any of them, fails.
//
// All EIGHT, as `legal.spec.ts` names them. `/aup` and `/refunds` ship under the same gate as the
// other six, and if either were left out of this loop and the sitemap test below, it could lose its
// `noindex` or join the sitemap with nothing here going red.
const LEGAL_SET = [
  "/tos",
  "/aup",
  "/refunds",
  "/privacy",
  "/cookies",
  "/dpa",
  "/subprocessors",
  "/security",
] as const;
const LIFTED_BANNER_FRAGMENTS = [
  "Draft for owner review",
  "not yet legal advice",
  "do not launch payments",
  'class="draft-banner"',
];
for (const path of LEGAL_SET) {
  test(`${path} carries no draft banner and still refuses indexing`, async ({ request }) => {
    const response = await request.get(`${WEB}${path}`);
    expect(response.status()).toBe(200);
    const body = await response.text();

    // The controls first, so the absences below are facts about a rendered document and not about
    // an empty response: the page's own heading and its version line are in the server HTML, and
    // the version anchor exists from day 0 because money rows reference the version accepted.
    expect(body).toMatch(/<h1[^>]*>[^<]+<\/h1>/);
    expect(body).toContain("Version 1");
    expect(body).toContain('id="v1"');
    // noindex until the text is approved (and the sitemap omits the page for the same
    // reason — asserted implicitly by sitemap-static's fixed list). A separate gate from the
    // banner: lifting one did not lift the other.
    expect(body).toContain('name="robots"');
    expect(body).toContain('content="noindex"');

    for (const fragment of LIFTED_BANNER_FRAGMENTS) {
      expect(body, `${path} grew the lifted draft banner back: ${fragment}`).not.toContain(
        fragment,
      );
    }
  });
}

test("the static sitemap advertises the header pages and none of the drafts", async ({
  request,
}) => {
  const response = await request.get(`${WEB}/sitemap-static.xml`);
  expect(response.status()).toBe(200);
  const body = await response.text();
  for (const path of ["/sell", "/sell/tags", "/pricing", "/manifesto"]) {
    expect(body).toContain(`<loc>${ORIGIN}${path}</loc>`);
  }
  for (const path of [...LEGAL_SET, "/start"]) {
    expect(body).not.toContain(`<loc>${ORIGIN}${path}</loc>`);
  }
});

test("no sitemap the index names advertises a legal document", async ({ request }) => {
  // The static sitemap is where a page would be added by hand, but it is not the only document a
  // crawler reads: every child of the index is a list of URLs. So every child is read, rather than
  // the one this suite expects a legal path to be added to.
  const index = await (await request.get(`${WEB}/sitemap.xml`)).text();
  const children = [...index.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1] ?? "");
  expect(children).toContain(`${ORIGIN}/sitemap-static.xml`);

  const advertised: string[] = [];
  for (const loc of children) {
    const body = await (await request.get(`${WEB}${loc.slice(ORIGIN.length)}`)).text();
    advertised.push(...[...body.matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1] ?? ""));
  }
  // THE CONTROL: the same read finds an indexable page, so the absences are a fact about the
  // sitemaps and not about a read that returned nothing.
  expect(advertised).toContain(`${ORIGIN}/pricing`);
  expect(
    advertised.filter((loc) => (LEGAL_SET as readonly string[]).includes(loc.slice(ORIGIN.length))),
    "a legal document is advertised to crawlers while its text awaits counsel",
  ).toEqual([]);
});
