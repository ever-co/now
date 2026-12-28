// SPDX-License-Identifier: Apache-2.0
/**
 * Profile structured data ships at launch (ruling D73).
 *
 * The ruling's operative sentence is not "ship JSON-LD". It is that JSON-LD is **emitted from the
 * same `PublicProfile` projection as the other three agent-facing surfaces (HTML, Markdown, MCP,
 * REST), and a new field cannot land in HTML alone**. That is what these tests hold, on the SERVED
 * HTML rather than in a browser: the seller page is runtime-free, so a script tag that only existed
 * after hydration would never exist for the crawlers this is for.
 *
 * Three states, because the page has three and the block must exist in each:
 *
 *  1. a seller with a listing and a card,
 *  2. a seller with a CARD and no listing — a real, ordinary 200 page, which emitted no structured
 *     data at all while the block lived inside the market branch,
 *  3. a handle nobody holds — a 404 sales surface, which must describe no service, or we would be
 *     asking a crawler to index a name we just said is free.
 *
 * The comparison against the markdown projection is the point of (1) and (2): same profile, two
 * agent-facing surfaces, and they must not disagree.
 *
 * This file also holds the page's HEADING (the consistency pass):
 * when a card is present it is the card that carries the identity — its name is the page's one h1,
 * the handle is printed once beneath it, small — and the market panel opens with "Buy time" rather
 * than with the raw handle a second time.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
// `putProfile` moved to `./helpers` when the tag board started rendering the card too — one
// seeding helper for one request, so the two surfaces cannot be seeded differently.
import { ORIGIN, putListing, putProfile, uniqueHandle } from "./helpers";

/**
 * The one JSON-LD document in a served page, parsed. `null` when the page carries none.
 *
 * The tag is matched with `[^>]*` on either side of the `type`, not anchored to it: SolidStart
 * stamps a `data-hk` hydration key onto the element, so the attribute is not first. An anchored
 * pattern read every page as carrying no structured data — which is a test that fails on the pages
 * that HAVE the feature and passes on the 404 that must not, i.e. exactly backwards.
 */
function jsonLdOf(html: string): Record<string, unknown> | null {
  const match = /<script[^>]*type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/.exec(html);
  if (!match?.[1]) return null;
  // Parsed rather than string-matched: invalid JSON-LD is worse than none, and a crawler is the
  // only party that would otherwise notice.
  return JSON.parse(match[1]) as Record<string, unknown>;
}

test("a selling seller's JSON-LD carries the card's identity, not just the slug", async () => {
  const handle = uniqueHandle("jsonld-sell");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(handle, {
    display_name: "Maya Chen",
    bio: "I fix Rust.",
    kind: "human",
    links: [{ kind: "website", url: "https://maya.example", label: null }],
  });

  const html = await (await fetch(`${E2E_WEB}/@${handle}`)).text();
  const document = jsonLdOf(html);

  expect(document, "the page must carry structured data (D73)").not.toBeNull();
  expect(document?.["@type"]).toBe("Service");
  expect(document?.name).toBe("Maya Chen · time on Ever Now");
  const provider = document?.provider as Record<string, unknown>;
  // Everything the card SHOWS, and the same facts the markdown projection carries — one profile,
  // two surfaces, the same content.
  expect(provider["@type"]).toBe("Person");
  expect(provider.name).toBe("Maya Chen");
  expect(provider.alternateName).toBe(handle);
  expect(provider.description).toBe("I fix Rust.");
  expect(provider.url).toBe(`${ORIGIN}/@${handle}`);
  // The offer restates what the page displays — the rate in minor units divided once, the
  // fee-inclusive total beside it (D72 §2.4, so a machine reader cannot quote $60 for a purchase
  // that takes $63), and the concrete slot window (D36).
  //
  // The WHOLE SHAPE is still the assertion, because that is what makes this test worth having: a
  // field landing in `jsonld.ts` and nowhere else is exactly what D73 forbids. But two of the
  // fields are timestamps of the slot the seller happens to be selling right now, so they cannot
  // be literals. The key set is checked exactly, the fixed fields are checked by value, and the
  // two datetimes are checked for what they have to BE — RFC3339, and in order.
  const offer = document?.offers as Record<string, unknown>;
  expect(Object.keys(offer).sort()).toEqual([
    "@type",
    "availability",
    "availabilityEnds",
    "availabilityStarts",
    "price",
    "priceCurrency",
    "priceSpecification",
    "url",
  ]);
  expect(offer).toMatchObject({
    "@type": "Offer",
    price: "60.00",
    priceCurrency: "USD",
    availability: "https://schema.org/InStock",
    url: `${ORIGIN}/@${handle}`,
    priceSpecification: {
      "@type": "PriceSpecification",
      price: "63.00",
      priceCurrency: "USD",
      description:
        "Total charged to a buyer new this month, including the 5% buyer fee (3% on purchases above $1,000 in a calendar month).",
    },
  });
  const starts = String(offer.availabilityStarts);
  const ends = String(offer.availabilityEnds);
  expect(Date.parse(starts)).not.toBeNaN();
  expect(Date.parse(ends)).not.toBeNaN();
  // Ordered, and a real duration rather than a zero-length window — the two ways a datetime pair
  // can be present and still be meaningless.
  expect(Date.parse(ends)).toBeGreaterThan(Date.parse(starts));
  // And it is the same window the HTML page shows a PERSON, not a second one composed here.
  // The shape assertions above are all inside one document; this is the only line that crosses
  // a surface, which is the half of D73 the key-set check cannot make on its own. The page
  // carries the raw stamp on the slot element (`data-start`), so the two are comparable.
  expect(html).toContain(starts);

  // The other agent-facing projection of the same profile must agree — that is the whole of D73's
  // "a new field cannot land in HTML alone".
  const markdown = await (await fetch(`${E2E_WEB}/@${handle}.md`)).text();
  expect(markdown).toContain("Name: Maya Chen");
  expect(markdown).toContain("I fix Rust.");
});

test("a seller with a CARD and no listing still ships structured data, and no offer", async () => {
  const handle = uniqueHandle("jsonld-card");
  // Deliberately NO listing: this is the state that emitted nothing at all, because the block used
  // to live under the market branch.
  await putProfile(handle, { display_name: "Atlas Proc", bio: "Runs jobs.", kind: "agent" });

  const response = await fetch(`${E2E_WEB}/@${handle}`);
  expect(response.status, "a card without a listing is a real page, not a 404").toBe(200);
  const document = jsonLdOf(await response.text());

  expect(document, "the card-only page must carry structured data too (D73)").not.toBeNull();
  const provider = document?.provider as Record<string, unknown>;
  // D54 keeps humans and agents in separate markets and never mixes them: an agent is not a Person.
  expect(provider["@type"]).toBe("SoftwareApplication");
  expect(provider.name).toBe("Atlas Proc");
  // Nothing is for sale, so nothing is offered. An offer nobody can take is the machine-readable
  // form of the listing this page deliberately refuses to render.
  expect(document?.offers).toBeUndefined();
});

test("only VERIFIED links become sameAs — an identity claim nobody checked is not made", async () => {
  const handle = uniqueHandle("jsonld-links");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(handle, {
    display_name: "Unverified Ursula",
    kind: "human",
    links: [
      { kind: "website", url: "https://ursula.example", label: null },
      { kind: "github", url: "https://github.com/ursula", label: null },
    ],
  });

  const html = await (await fetch(`${E2E_WEB}/@${handle}`)).text();
  const provider = jsonLdOf(html)?.provider as Record<string, unknown>;

  // `sameAs` is schema.org's identity claim; D58 already ruled an unverified link may not make one
  // (it is why the card gives rel="me" only to verified links). Nothing here is verified, so there
  // is no sameAs at all.
  expect(provider.sameAs).toBeUndefined();
  // CONTROL for that absence: the links ARE on the page, through /out — so "no sameAs" is a fact
  // about the claim, not about a profile that failed to save.
  expect(html).toContain('rel="nofollow sponsored ugc"');
  expect(html).toMatch(/href="\/out\//);
});

test("a handle nobody holds describes no service at all — with a control that one does", async () => {
  const free = uniqueHandle("jsonld-free");
  const response = await fetch(`${E2E_WEB}/@${free}`);
  expect(response.status, "an unheld handle is a 404 sales surface").toBe(404);
  const html = await response.text();

  expect(jsonLdOf(html), "a 404 must not tell a crawler there is a service here").toBeNull();
  // The control, in the same test: a handle that IS held, through the identical reader. Without it,
  // a regex that stopped matching — a renamed type attribute, say — would report every page as
  // carrying no JSON-LD and this test would pass for the wrong reason.
  const held = uniqueHandle("jsonld-ctl");
  await putListing(held, { blockMinutes: 60, floorMinor: 6_000 });
  expect(jsonLdOf(await (await fetch(`${E2E_WEB}/@${held}`)).text())).not.toBeNull();
});

/**
 * Review A5: with a card above it, the market gives up the page's `<h1>` — and the handle is
 * printed once.
 *
 * The card renders the identity properly — a name, a kind badge, a bio, a link set — and a market
 * heading repeating the raw slug beneath it at `--text-3xl` would make the biggest thing on a
 * seller's page `ui-rev-mtkh57zq`. So the handle appears ONCE, at the top, and the market has no
 * handle heading under a card: the card's name is the page's one h1, the card's `@handle` line is
 * the one place the address is printed, and the panel opens with its block heading, "Buy time"
 * (`~/market/view`, `pageHeading: false`).
 *
 * The size assertion holds A5's rule — the raw handle is not the largest text on a carded page —
 * and reads the handle where it actually lives.
 */
test("under a card the name is the page's one h1 and the handle is printed once — with a control that has none", async ({
  page,
}) => {
  const withCard = uniqueHandle("a5-card");
  const noCard = uniqueHandle("a5-bare");
  await putListing(withCard, { blockMinutes: 60, floorMinor: 6_000 });
  await putListing(noCard, { blockMinutes: 60, floorMinor: 6_000 });
  await putProfile(withCard, { display_name: "Maya Chen", bio: "I fix Rust.", kind: "human" });

  await page.setViewportSize({ width: 1280, height: 900 });

  await page.goto(`/@${withCard}`);
  // The market rendered — what makes the absence of its handle heading below a fact about the
  // heading rather than about a page whose market block never arrived.
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  // ONE h1 on the page, and it is the card's name — not the slug, and not the name AND the slug.
  await expect(page.locator("h1")).toHaveCount(1);
  await expect(page.locator("h1.profile-name")).toHaveText("Maya Chen");
  // The handle once, written as an address, under the name…
  await expect(page.locator(".profile-handle")).toHaveText(`@${withCard}`);
  // …and the market panel names its block instead of saying the handle a second time.
  await expect(page.locator("h2.market-title")).toHaveText("Buy time");
  await expect(page.locator(".market-handle")).toHaveCount(0);
  const carded = await page.evaluate(() => {
    const handle = document.querySelector(".profile-handle");
    const name = document.querySelector("h1.profile-name");
    return {
      handleSize: handle ? Number.parseFloat(getComputedStyle(handle).fontSize) : 0,
      nameSize: name ? Number.parseFloat(getComputedStyle(name).fontSize) : 0,
    };
  });
  // A5: the handle defers to the name. Both sizes are read from elements asserted present above, so
  // a 0 here cannot be a missing node passing a less-than.
  expect(carded.handleSize).toBeGreaterThan(0);
  expect(carded.handleSize).toBeLessThan(carded.nameSize);

  // The CONTROL: a seller with no card keeps the market's handle as the page's h1, and large,
  // because then it is the only identity the page has. Without this, a rule that dropped the
  // heading — or shrank the handle — everywhere would pass the carded half above.
  await page.goto(`/@${noCard}`);
  await expect(page.locator("[data-market]")).toHaveAttribute("data-mode", "buy_now");
  await expect(page.locator(".profile-card"), "CONTROL: this seller must have no card").toHaveCount(
    0,
  );
  await expect(page.locator("h1")).toHaveCount(1);
  await expect(page.locator("h1.market-handle")).toHaveText(`@${noCard}`);
  // No card, so no "Buy time" block heading either: the panel IS the page here.
  await expect(page.locator(".market-title")).toHaveCount(0);
  const bareSize = await page
    .locator("h1.market-handle")
    .evaluate((heading) => Number.parseFloat(getComputedStyle(heading).fontSize));
  expect(bareSize).toBeGreaterThan(carded.handleSize);
});
