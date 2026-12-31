// SPDX-License-Identifier: Apache-2.0
/**
 * The published legal set — eight documents, and the two that a machine decision points at.
 *
 * # Why this file is not "eight routes answer 200"
 *
 * That much a smoke test proves. The two properties worth a suite are both about a document
 * agreeing with the code that cites it:
 *
 *  1. **`/aup` §3 and §5 are the moderation categories, exactly.** `ever_now_moderation_api::Category`
 *     names each category for the AUP section that defines it and a screening row stores that
 *     number, so a refused seller is told "3.5" and goes looking for 3.5. Without the page the
 *     number would point at a document that does not exist. The page renders the list the model is
 *     given, and this suite asserts the two are the same list — not that the page merely has some
 *     sections.
 *  2. **`/refunds` §5 is the checkout's own sentence.** `crates/checkout/src/disclosures.rs` picks
 *     its refusal copy from `REFUSAL_REFUND_IS_AUTOMATIC`, which is FALSE: a refusal is recorded
 *     and the return is settled rather than automatic. A refund policy promising an automatic
 *     refund would be copy that says money moves when no rail fact says it did, which is the first
 *     failure this repository names. So the page carries the checkout's sentence verbatim and this
 *     suite compares them — the day the flag flips, this goes red and the page follows the code.
 *
 * # The served pages against the code, the checkout and each other
 *
 * The drafts in the workspace describe the launch product for counsel; these pages describe the
 * product that runs, and nothing they say may be something it does not do yet. The tests below the
 * first four each hold one place where the two can drift apart:
 *
 *  - the date a page shows is the version a checkout records against the buyer, not an older one;
 *  - every processor `/privacy` names is on `/subprocessors`, the page that says it is the whole list;
 *  - `/tos` says what a refusal produces today, in the checkout's sentence, and charges no fee
 *    the product does not charge;
 *  - `/tos` and `/pricing` give a rank claim the same card total;
 *  - no page says a profile picture is screened, because nothing screens one;
 *  - no page describes an assistant chat, a guest conversation, an uploaded evidence file or its
 *    purge, none of which runs yet.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API } from "./helpers";

const WEB = E2E_WEB;

/** Every published legal document, in the footer's order. */
const LEGAL = [
  "/tos",
  "/aup",
  "/refunds",
  "/privacy",
  "/cookies",
  "/dpa",
  "/subprocessors",
  "/security",
] as const;

test("every legal document is served, versioned, noindex and self-canonical", async () => {
  const broken: string[] = [];
  for (const path of LEGAL) {
    const response = await fetch(`${WEB}${path}`, { headers: { accept: "text/html" } });
    if (response.status !== 200) {
      broken.push(`${path}: ${response.status}`);
      continue;
    }
    const html = await response.text();
    // A version anchor from day 0 — a policy cited in a decision has to stay addressable.
    if (!html.includes('id="v1"')) broken.push(`${path}: no version anchor`);
    // noindex while these are drafts awaiting counsel.
    if (!/<meta[^>]+name="robots"[^>]+content="noindex"/.test(html)) {
      broken.push(`${path}: not noindex`);
    }
    // Self-canonical: each is its own document, never a lens on another.
    if (!html.includes(`rel="canonical" href="${new URL(path, "http://x").pathname}"`)) {
      // The canonical is absolute; assert it ENDS at this path rather than guessing the origin.
      if (!new RegExp(`rel="canonical" href="[^"]*${path}"`).test(html)) {
        broken.push(`${path}: canonical does not name itself`);
      }
    }
    // And every one of them links every other, so a reader who lands on one can reach the set.
    for (const sibling of LEGAL) {
      if (sibling !== path && !html.includes(`href="${sibling}"`)) {
        broken.push(`${path}: does not link ${sibling}`);
      }
    }
  }
  expect(broken, "the legal set is not whole").toEqual([]);
});

test("/aup publishes exactly the categories a moderation decision is stored as", async () => {
  const published = (await (
    await fetch(`${API}/v1/policy/prohibited`, { headers: { accept: "application/json" } })
  ).json()) as { categories: { section: string; describes: string }[] };

  // THE CONTROL, first: an empty list would make every assertion below vacuously true, and an
  // empty list is also the one answer the page must never render.
  expect(published.categories.length, "the API published no categories at all").toBeGreaterThan(0);

  const html = await (await fetch(`${WEB}/aup`, { headers: { accept: "text/html" } })).text();

  const missing = published.categories.filter(
    (category) => !html.includes(category.section) || !html.includes(category.describes),
  );
  expect(
    missing.map((c) => c.section),
    "a category a refusal can cite is not on the page it cites",
  ).toEqual([]);

  // And the other direction: a section number the API does not publish must not appear, or the
  // page would be offering a rule nothing enforces.
  const sections = new Set(published.categories.map((c) => c.section));
  const invented = [...html.matchAll(/<dt[^>]*>([\d.]+)<\/dt>/g)]
    .map((m) => m[1] ?? "")
    .filter((section) => !sections.has(section));
  expect(invented, "the page lists a section the policy does not define").toEqual([]);
});

test("/refunds states what a refusal produces in the checkout's own words", async () => {
  const html = await (await fetch(`${WEB}/refunds`, { headers: { accept: "text/html" } })).text();

  // The two sentences `refusal_copy()` can return. Exactly one may be on the page, and it must be
  // the one the flag currently selects — pinned here so a page that drifted from the code, in
  // either direction, is a red test rather than a promise nobody checked.
  const automatic = "the full charge, the fee included, is returned to you automatically";
  const settled =
    "the full charge, the fee included, is owed back to you and returned when the refusal is settled";

  const saysAutomatic = html.includes(automatic);
  const saysSettled = html.includes(settled);
  expect(
    [saysAutomatic, saysSettled].filter(Boolean).length,
    "the refund page must carry exactly one of the checkout's two refusal sentences",
  ).toBe(1);

  // Today the mechanism is not automatic (`REFUSAL_REFUND_IS_AUTOMATIC` is false). When it lands,
  // this expectation flips WITH the code rather than after somebody notices.
  expect(saysSettled, "the page promises an automatic refund the product does not perform").toBe(
    true,
  );

  // The window, in the two numbers `release_window` actually returns.
  expect(html).toContain("2 hours");
  expect(html).toContain("24 hours");

  // And the two things that are never refunded, both of which a buyer looks for here first.
  expect(html).toContain("Time you won and did not use is not refunded");
  expect(html.toLowerCase()).toContain("not refundable");
});

test("the footer carries the whole set from an ordinary page, not just from a legal one", async () => {
  const html = await (await fetch(`${WEB}/about`, { headers: { accept: "text/html" } })).text();
  const missing = LEGAL.filter((path) => !html.includes(`href="${path}"`));
  expect(missing, "a legal document is unreachable from the site footer").toEqual([]);
});

/** The served HTML of a page. */
async function html(path: string): Promise<string> {
  const response = await fetch(`${WEB}${path}`, { headers: { accept: "text/html" } });
  expect(response.status, `${path} did not serve`).toBe(200);
  return response.text();
}

/**
 * What a reader gets: markup and streaming markers removed, Solid's five entities decoded, and
 * whitespace folded. Tags go to NOTHING rather than to a space, so an inline `<strong>` inside a
 * sentence leaves the sentence whole — which means a phrase asserted here must not cross a block
 * boundary, and none does.
 */
function prose(markup: string): string {
  return markup
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<(script|style)\b[\s\S]*?<\/\1>/gi, "")
    .replace(/<[^>]+>/g, "")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ");
}

/** The body of the element that carries `id="v1"` — every legal page's version line. */
function versionLine(markup: string): string {
  return prose(/<p\b[^>]*\bid="v1"[^>]*>([\s\S]*?)<\/p>/.exec(markup)?.[1] ?? "");
}

test("/tos and /privacy show the date of the version a checkout records against the buyer", async () => {
  // `GET /v1/checkout/terms` is `LEGAL_VERSIONS`, the value `prepare` stamps onto the checkout row
  // and the consent receipt keeps. A page dated differently is a receipt naming a text that is not
  // the one on the page — `/tos` read "2026-08-30" for as long as the checkout recorded
  // "2026-09-01".
  const terms = (await (await fetch(`${API}/v1/checkout/terms`)).json()) as {
    tos: string;
    privacy: string;
  };
  for (const [path, recorded] of [
    ["/tos", terms.tos],
    ["/privacy", terms.privacy],
  ] as const) {
    // The control: a real date came back, so a page failing below failed against a value.
    expect(recorded, `the checkout serves no ${path} version`).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    const line = versionLine(await html(path));
    // Still version 1: a date bump inside a draft is not a new version with its own anchor.
    expect(line, `${path} has no version line`).toContain("Version 1");
    expect(
      /\d{4}-\d{2}-\d{2}/.exec(line)?.[0],
      `${path} is dated differently from the version a checkout records`,
    ).toBe(recorded);
  }
});

test("every processor /privacy names is on /subprocessors", async () => {
  // `/privacy` names its processors in bold in the processors section; `/subprocessors` lists one
  // per table row, the provider in the first cell, and says it is "the whole list".
  const privacy = await html("/privacy");
  const section =
    /id="processors"[\s\S]*?(?=<h2\b)/.exec(privacy)?.[0] ??
    /id="processors"[\s\S]*/.exec(privacy)?.[0] ??
    "";
  const named = [...section.matchAll(/<strong>([^<]+)<\/strong>/g)].map((m) => prose(m[1] ?? ""));
  // THE CONTROL: the moderation screen's sub-processors are named there today. An extractor
  // that found nothing would make the comparison below vacuously true.
  expect(named, "the extractor found no processor on /privacy").toEqual(
    expect.arrayContaining(["OpenRouter", "OpenAI", "Decart"]),
  );

  const subprocessors = await html("/subprocessors");
  const tbody = /<tbody>([\s\S]*?)<\/tbody>/.exec(subprocessors)?.[1] ?? "";
  const listed = [...tbody.matchAll(/<tr\b[^>]*>\s*<td\b[^>]*>([\s\S]*?)<\/td>/g)].map((m) =>
    prose(m[1] ?? "").trim(),
  );
  // And the other extractor's control: the payment processor has always had a row.
  expect(listed, "the extractor read no row of /subprocessors").toContain("Stripe");

  expect(
    named.filter((name) => !listed.includes(name)),
    "/privacy names a processor that /subprocessors, which calls itself the whole list, leaves out",
  ).toEqual([]);
});

test("/tos says what a refusal produces today, in the words the checkout uses", async () => {
  const settled = "is owed back to you and returned when the refusal is settled";
  // The control: `/refunds` carries the checkout's sentence (pinned against `refusal_copy()` by the
  // test above), so the phrase is the product's own and not a wording this file invented.
  expect(prose(await html("/refunds"))).toContain(settled);

  const tos = prose(await html("/tos"));
  expect(tos, "/tos does not state what a refusal produces").toContain(settled);
  // Stale wording that must not come back. A refusal does not open a staff review today — there is no staff
  // role that can settle one — and the refund on a refusal is not automatic.
  for (const stale of [
    "a refusal opens a dispute",
    "reviewed by Ever Now's support process",
    "returned to you automatically",
  ]) {
    expect(tos, `/tos still says: ${stale}`).not.toContain(stale);
  }
});

test("/tos charges a rank claim what /pricing says, and no fee for being paid out", async () => {
  const claimTotal = /a \$5 rank costs (\$\d+(?:\.\d{2})?)/;
  // The control and the reference: `/pricing` states the charge on a rank, which D115 made the
  // amount alone (D103's $5.25 is gone).
  const pricing = claimTotal.exec(prose(await html("/pricing")))?.[1];
  expect(pricing, "/pricing no longer states the charge on a $5 rank").toBe("$5");

  const tos = prose(await html("/tos"));
  expect(claimTotal.exec(tos)?.[1], "/tos gives a $5 claim a different charge").toBe(pricing);

  // An instant payout is free at launch and no payout carries a fee in the product; the Terms said
  // an instant payout carried "its own disclosed fee".
  expect(tos).toContain("Being paid out carries no fee");
  expect(tos, "/tos still prices an instant payout").not.toMatch(/instant payout\)? carr/i);
});

test("no legal page says a profile picture is screened, because nothing screens one", async () => {
  // `PUT /v1/my/avatar` stores and publishes the picture without calling the moderation screen;
  // the screen reads text. Neither page says "everything" published is screened.
  for (const path of ["/privacy", "/aup"]) {
    const page = prose(await html(path));
    // The control: the page still describes the screen, so the absence below is about its claim.
    expect(page, `${path} no longer describes the screen`).toContain("screened");
    expect(page, `${path} claims every publication is screened`).not.toMatch(
      /Everything you (submit for publication|publish) is screened/,
    );
    expect(page, `${path} does not say a picture is not screened`).toContain(
      "A profile picture is not screened",
    );
  }
});

test("no legal page describes a guest, an evidence file or its purge, and one describes Ever SI's conversation", async () => {
  // None of these runs yet: there are no guests (sign-in only), and no evidence file can be uploaded.
  // A served page states what the product does. A conversation with Ever SI does run, and exists in
  // one place only, the reader's own browser tab, so one page says so: the one about storage.
  const unbuilt = [
    /\bguest\b/i,
    /\bchats?\b/i,
    /\bconversations?\b/i,
    /evidence files?/i,
    /\bpurged?\b/i,
    /\battachments?\b/i,
    /voice messages?/i,
  ];
  for (const path of LEGAL) {
    // The document itself, not the shell around it: the frame is shared by every page and is not
    // what a policy says.
    const markup =
      /<main\b[^>]*class="page-prose legal"[^>]*>([\s\S]*?)<\/main>/.exec(await html(path))?.[1] ??
      "";
    // The control: a rendered document, not an error body that mentions nothing at all.
    expect(markup, `${path} rendered no heading`).toMatch(/<h1[^>]*>[^<]+<\/h1>/);
    const page = prose(markup);
    const runs = path === "/cookies" ? /\bconversations?\b/i : undefined;
    if (runs) expect(page, `${path} says where the conversation is kept`).toMatch(runs);
    for (const pattern of unbuilt.filter((one) => String(one) !== String(runs))) {
      expect(page, `${path} describes something that does not run: ${pattern}`).not.toMatch(
        pattern,
      );
    }
  }
});
