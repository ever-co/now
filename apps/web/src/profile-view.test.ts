// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the identity card (`src/profile/view.ts`) — fixture JSON in, real markup out,
 * asserted through a real DOM, because the route embeds this via `innerHTML`.
 *
 * The one that matters most is the injection case: the card's text comes from a seller-typed
 * editor, and this renderer is the LAST line between that text and `innerHTML`. The hostile
 * fixture must come out as text, and its control (a clean fixture rendering the same element)
 * proves the selector would have caught a real element.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeEach, describe, expect, it } from "vitest";
import { profileJsonLd } from "./profile/jsonld";
import { LINK_KIND_GROUPS, LINK_KIND_SPECS } from "./profile/link-kinds";
import type { Profile, ProfileLink, ProfileOffer, ProfileRank, ProfileTrack } from "./profile/view";
import {
  initialOf,
  leadPhrase,
  linkText,
  profileBlocks,
  renderProfileCard,
  SELLER_LINK_REL,
  VERIFIED_SELLER_LINK_REL,
} from "./profile/view";
import type { BuyNowMarket, PausedMarket } from "./server/market";

/**
 * The origin these projections must name.
 *
 * Set here, to a value that is DELIBERATELY not the old hard-coded literal and not any real
 * environment, so the assertions below are a real control rather than a restatement: if a URL in
 * any projection were still built from a host written into the module, every one of them would
 * come back saying `now.ever.co` and fail. Cleared afterwards so no other suite inherits it.
 */
const ORIGIN = "https://origin-under-test.example";

// Set at module scope, not in `beforeAll`: a `describe` body that renders a fixture at
// collection time runs BEFORE any hook, and would otherwise read the loopback default.
process.env.EVER_NOW_WEB_URL = ORIGIN;
afterAll(() => {
  delete process.env.EVER_NOW_WEB_URL;
});

const LINK: ProfileLink = {
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
  kind: "github",
  url: "https://github.com/maya",
  label: null,
  verified: false,
};

const CARD: Profile = {
  handle: "maya-chen",
  display_name: "Maya Chen",
  bio: "I fix Rust.",
  kind: "human",
  links: [LINK, { ...LINK, id: "01JA6R3ZK9WX5M2Q8TDVH4CNPC", kind: "website", verified: true }],
};

function mount(html: string): void {
  document.body.innerHTML = html;
}

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("the identity card", () => {
  it("renders name, kind badge, bio and every link through /out", () => {
    mount(renderProfileCard(CARD));
    expect(document.querySelector("[data-profile-name]")?.textContent).toBe("Maya Chen");
    expect(document.querySelector(".profile-kind")?.textContent).toBe("Human");
    expect(document.querySelector(".profile-bio")?.textContent).toBe("I fix Rust.");
    const anchors = [...document.querySelectorAll<HTMLAnchorElement>(".profile-links a")];
    expect(anchors).toHaveLength(2);
    for (const anchor of anchors) {
      expect(anchor.getAttribute("href")).toMatch(/^\/out\//);
    }
    // The label the pill leads with, and — after it — the host it actually goes to. Asserted as
    // one string because that IS the accessible name a screen reader announces, and the single
    // space between them is the thing that keeps it from being announced as one run-on token.
    expect(anchors[0]?.textContent).toBe("GitHub github.com");
  });

  /**
   * **Every seller link says where it goes.**
   *
   * The defect this closes is not in the markup — it is in the browser. Every seller link points
   * at `/out/{id}`, so the status bar on hover reads `…/out/01J…` for a destination Ever Now does not
   * control: the one anti-phishing affordance a person has been trained to use says "now.ever.co"
   * for every link on the page. And the word on top of it is the seller's — `linkText` prefers
   * `link.label` — so "GitHub" is text a seller typed over a URL a seller supplied.
   *
   * The markdown twin has printed the destination in full since it shipped, so an AGENT reading
   * `/{handle}.md` could always see it and a PERSON reading `/{handle}` could not. That is a
   * links-parity gap under 018 FR-012, on the representation with the human in it.
   */
  describe("the destination host", () => {
    it("is on a typed link, whose label would otherwise be the only thing said", () => {
      mount(renderProfileCard(CARD));
      const anchor = document.querySelector<HTMLAnchorElement>(".profile-links a");
      // The control: the pill really did render its label, so the host below is an addition and
      // not a replacement.
      expect(anchor?.textContent).toContain("GitHub");
      expect(anchor?.querySelector(".profile-link-host")?.textContent?.trim()).toBe("github.com");
    });

    it("🔴 is not suppressed by the seller's own label — the phishing case", () => {
      // The whole point. A seller types "GitHub" and points it at a lookalike; a card that showed
      // only the label would render the word "GitHub" over an address bar reading now.ever.co,
      // with nothing anywhere on the page naming the real destination.
      mount(
        renderProfileCard({
          ...CARD,
          links: [{ ...LINK, label: "GitHub", url: "https://github.com.evil.example/maya" }],
        }),
      );
      const anchor = document.querySelector<HTMLAnchorElement>(".profile-links a");
      expect(anchor?.textContent).toContain("GitHub");
      expect(anchor?.querySelector(".profile-link-host")?.textContent?.trim()).toBe(
        "github.com.evil.example",
      );
    });

    it("joins the accessible name with a real space, not an element boundary", () => {
      // A screen-reader user cannot hover, so the accessible name is their ONLY route to this
      // fact — and accessible names are built by concatenating descendant text, where an element
      // boundary is not reliably a word boundary. Without the space inside the span this
      // announces as "GitHubgithub.com": one token, and not a domain anybody would recognise.
      mount(renderProfileCard(CARD));
      expect(document.querySelector(".profile-links a")?.textContent).toBe("GitHub github.com");
    });

    it("renders for a verified link exactly as for an unverified one (FR-060)", () => {
      // FR-060: "absolutely no negative badge, warning, color, or reordering for unverified
      // links." Showing the host only on the unverified ones would be precisely that — the host
      // is a fact about every link, so it is shown for every link.
      mount(renderProfileCard(CARD));
      const hosts = [...document.querySelectorAll(".profile-links a")].map((anchor) =>
        anchor.querySelector(".profile-link-host")?.textContent?.trim(),
      );
      // The fixture carries one unverified and one verified link, and both are on github.com.
      expect(hosts).toEqual(["github.com", "github.com"]);
      // The control: the two pills really are one of each, so the equality above is about the
      // host and not about a card that renders one kind of link.
      expect(document.querySelectorAll(".profile-links .profile-verified")).toHaveLength(1);
    });

    it("says nothing twice — a custom link already shows its host as its text", () => {
      mount(
        renderProfileCard({
          ...CARD,
          links: [{ ...LINK, kind: "custom", label: null, url: "https://maya.example/notes" }],
        }),
      );
      const anchor = document.querySelector<HTMLAnchorElement>(".profile-links a");
      expect(anchor?.textContent).toBe("maya.example");
      expect(anchor?.querySelector(".profile-link-host")).toBeNull();
    });

    it("shows a homograph domain in the parser's ASCII form, which is the signal", () => {
      // `gıthub.com` with a dotless ı. The WHATWG URL parser applies IDNA ToASCII, so the host
      // comes out as punycode — and a pill reading `xn--…` beside the word "GitHub" is exactly
      // the thing a reader should stop at. Rendering the pretty Unicode form here would hand the
      // attacker the display they wanted.
      mount(
        renderProfileCard({
          ...CARD,
          links: [{ ...LINK, label: "GitHub", url: "https://gıthub.com/maya" }],
        }),
      );
      const host = document.querySelector(".profile-links .profile-link-host")?.textContent?.trim();
      expect(host).toMatch(/^xn--/);
      expect(host).not.toBe("github.com");
    });

    it("says nothing at all when the URL will not parse, and still renders the pill", () => {
      mount(
        renderProfileCard({
          ...CARD,
          links: [{ ...LINK, label: "Somewhere", url: "not a url" }],
        }),
      );
      const anchor = document.querySelector<HTMLAnchorElement>(".profile-links a");
      // The control: the pill is there. An unparseable URL must not swallow the link.
      expect(anchor?.textContent).toBe("Somewhere");
      expect(anchor?.querySelector(".profile-link-host")).toBeNull();
    });
  });

  it("falls back to @handle when no display name is set, and skips empty sections", () => {
    mount(renderProfileCard({ ...CARD, display_name: null, bio: null, links: [] }));
    expect(document.querySelector("[data-profile-name]")?.textContent).toBe("@maya-chen");
    expect(document.querySelector(".profile-bio")).toBeNull();
    expect(document.querySelector(".profile-links")).toBeNull();
  });

  it("marks an agent apart (D54)", () => {
    mount(renderProfileCard({ ...CARD, kind: "agent" }));
    expect(document.querySelector(".profile-kind")?.textContent).toBe("Agent");
  });

  /**
   * D52, all three tokens, on EVERY outbound anchor the card renders — not on the one the
   * previous test happened to index.
   *
   * The ruling is one sentence: *"every seller-supplied outbound link, on every surface, in
   * every trust tier, carries `rel="nofollow sponsored ugc"`"*. A test that asserts the wrong
   * string with `toBe` stays green on a two-thirds implementation such as `nofollow ugc`.
   * `sponsored` is the token that says the placement was PAID FOR, which on a marketplace
   * where rank is bought is the one a search engine most needs.
   *
   * So this asserts per-TOKEN over every anchor, and separately asserts that verification only
   * ADDS — the failure D52 names in its own text ("no graduation").
   */
  it("carries all three D52 tokens on every outbound link, verified or not", () => {
    // `CARD` carries one unverified and one verified link, so both branches of the `rel`
    // choice are rendered by this one mount.
    mount(renderProfileCard(CARD));
    const outbound = [...document.querySelectorAll<HTMLAnchorElement>('a[href^="/out/"]')];
    // THE CONTROL for the selector: a card with no links renders no outbound anchors, so a
    // zero-length list below would be a vacuous pass rather than a passing assertion.
    expect(outbound.length).toBeGreaterThan(0);
    for (const anchor of outbound) {
      const tokens = (anchor.getAttribute("rel") ?? "").split(" ");
      for (const required of ["nofollow", "sponsored", "ugc"]) {
        expect(tokens, `${anchor.getAttribute("href")} is missing rel=${required}`).toContain(
          required,
        );
      }
    }
    // "A verified link ADDS an attribute and removes none" — asserted as a superset rather than
    // as a second literal, so the two strings cannot drift apart.
    expect(VERIFIED_SELLER_LINK_REL.split(" ")).toEqual(
      expect.arrayContaining(SELLER_LINK_REL.split(" ")),
    );
    expect(VERIFIED_SELLER_LINK_REL.split(" ")).toContain("me");
  });
  it("earns rel=me only through verification (D58)", () => {
    mount(renderProfileCard(CARD));
    const anchors = [...document.querySelectorAll<HTMLAnchorElement>(".profile-links a")];
    expect(anchors[0]?.getAttribute("rel")).toBe("nofollow sponsored ugc");
    expect(anchors[1]?.getAttribute("rel")).toBe("me nofollow sponsored ugc");
    // The checkmark carries readable text, not just a glyph.
    expect(document.querySelector(".profile-links li:nth-child(2) .sr-only")?.textContent).toBe(
      " (verified)",
    );
    expect(document.querySelector(".profile-links li:nth-child(1) .profile-verified")).toBeNull();
  });

  it("renders hostile text as text — the innerHTML lane's one rule", () => {
    const hostile: Profile = {
      ...CARD,
      display_name: `<img src=x onerror="window.PWNED=1">`,
      bio: `</section><script>window.PWNED=1</script>`,
      links: [{ ...LINK, label: `"><script>window.PWNED=1</script>` }],
    };
    mount(renderProfileCard(hostile));
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector("script")).toBeNull();
    // The text SURVIVES as text — proving escaping, not stripping.
    expect(document.querySelector("[data-profile-name]")?.textContent).toContain("<img");
    // The control: the same selectors find real elements when the markup means them.
    mount(renderProfileCard(CARD));
    expect(document.querySelector(".profile-links a")).not.toBeNull();
  });
});

describe("link text", () => {
  it("prefers the label, then the type name, then the host for custom links", () => {
    expect(linkText({ ...LINK, label: "My code" })).toBe("My code");
    expect(linkText(LINK)).toBe("GitHub");
    expect(linkText({ ...LINK, kind: "custom", url: "https://blog.example.dev/post" })).toBe(
      "blog.example.dev",
    );
    expect(linkText({ ...LINK, kind: "custom", url: "not-a-url" })).toBe("Link");
  });
});

describe("the avatar", () => {
  it("renders the seller's picture when there is one, and the derived letter when there is not", () => {
    // The control first: with no picture the card is exactly what it has always been, a letter
    // on a disc. Without this half, "the image appeared" would not tell you whether the
    // placeholder still works for the entire seeded corpus, which has no pictures at all.
    mount(renderProfileCard(CARD));
    expect(document.querySelector("img.avatar-image")).toBeNull();
    expect(document.querySelector(".avatar")?.textContent).toBe(initialOf("Maya Chen"));

    mount(
      renderProfileCard({
        ...CARD,
        avatar_url: "/v1/avatars/maya?v=7",
        version: 7,
      }),
    );
    const image = document.querySelector("img.avatar-image");
    expect(image).not.toBeNull();
    // The URL is the API's, VERSION AND ALL. A card that dropped the query string would be
    // cacheable-for-ever pointing at bytes that change — the one combination that guarantees a
    // stale face (018 US6.1).
    expect(image?.getAttribute("src")).toBe("/v1/avatars/maya?v=7");
    // Hidden from assistive technology because the name beside it is the accessible text; a
    // second announcement of the same seller is noise, not information.
    expect(image?.getAttribute("alt")).toBe("");
    expect(image?.getAttribute("aria-hidden")).toBe("true");
    // Dimensions in the markup: this sits above the fold on the page it is the subject of, and
    // an unsized image there is a layout shift on first paint.
    expect(image?.getAttribute("width")).toBe("64");
    expect(image?.getAttribute("height")).toBe("64");
  });

  it("escapes an avatar URL like everything else on this innerHTML lane", () => {
    // The URL comes from the API today, and this renderer's whole rule is that NOTHING reaches
    // the markup unescaped — a later caller that passed a seller-influenced string must not be
    // able to break out of the attribute.
    mount(
      renderProfileCard({
        ...CARD,
        avatar_url: `/v1/avatars/x?v=1" onerror="window.PWNED=1`,
      }),
    );
    const image = document.querySelector("img.avatar-image");
    expect(image).not.toBeNull();
    expect(image?.getAttribute("onerror")).toBeNull();
  });
});

/**
 * The JSON-LD projection (D73). The ruling's operative sentence is that it comes from the SAME
 * `PublicProfile` projection as HTML, Markdown and the API — so what these tests hold is not
 * "there is a script tag" but "the card's content reaches the machine-readable surface".
 */
const BUY_NOW: BuyNowMarket = {
  seller: "maya-chen",
  mode: "buy_now",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" },
};

/** The projection, refusing to be null — so a null return fails HERE and names itself. */
function jsonLd(input: Parameters<typeof profileJsonLd>[0]): Record<string, unknown> {
  const document = profileJsonLd(input);
  expect(document, `profileJsonLd returned null for ${input.handle}`).not.toBeNull();
  return document as Record<string, unknown>;
}

/** Its `provider` node, same rule. */
function providerOf(input: Parameters<typeof profileJsonLd>[0]): Record<string, unknown> {
  return jsonLd(input).provider as Record<string, unknown>;
}
describe("the JSON-LD projection (D73)", () => {
  /**
   * 🔴 The failure the ruling names: a block inside the market branch, built from the market
   * payload alone, would leave a seller with a card and no listing — a real 200 page — with no
   * structured data at all.
   */
  it("describes a seller who has a card and no listing — with the offer control beside it", () => {
    const document = jsonLd({ handle: CARD.handle, profile: CARD, market: null });

    expect(document["@type"]).toBe("Service");
    expect(document.name).toBe("Maya Chen · time on Ever Now");
    // No listing means nothing to describe, so the key is absent — NOT the paused case, which does
    // emit an offer (`Discontinued`, D43 rule 4). Both branches are asserted below at :"prices an
    // offer" and :"marks a paused seller"; the control is repeated HERE because "no `offers` key"
    // is an absence, and an absence proves nothing unless the same reader is shown producing one.
    expect(document.offers).toBeUndefined();
    const withListing = jsonLd({ handle: CARD.handle, profile: CARD, market: BUY_NOW });
    expect(
      withListing.offers,
      "CONTROL: the same projection, same profile, one listing added, must emit an offer — otherwise the assertion above passes for a builder that never emits offers at all",
    ).toBeDefined();
  });

  /**
   * "A new field cannot land in HTML alone" (D73): everything the card SHOWS is carried here,
   * the same name, kind, bio and links the markdown projection carries.
   */
  it("carries the card's own content: name, slug, bio — and the kind, as its schema type", () => {
    const provider = providerOf({ handle: CARD.handle, profile: CARD, market: BUY_NOW });

    expect(provider["@type"]).toBe("Person");
    expect(provider.name).toBe("Maya Chen");
    expect(provider.alternateName).toBe("maya-chen");
    expect(provider.description).toBe("I fix Rust.");
    expect(provider.url).toBe(`${ORIGIN}/@maya-chen`);
  });

  /**
   * D54 keeps humans and agents in separate markets and never mixes them, so the projection may
   * not describe an agent as a Person. The control is the human above.
   */
  it("does not call an agent a Human", () => {
    const provider = providerOf({
      handle: "atlas-proc",
      profile: { ...CARD, handle: "atlas-proc", kind: "agent" },
      market: null,
    });
    expect(provider["@type"]).toBe("SoftwareApplication");
  });

  /**
   * 🔴 `sameAs` is schema.org's IDENTITY claim. D58 already ruled that an unverified link may not
   * make one — it is why the card gives `rel="me"` only to verified links. A seller-typed URL in
   * `sameAs` would be Ever Now asserting, machine-readably, something nobody checked.
   *
   * The control is in the same fixture: CARD carries one unverified link and one verified one, so
   * a projection that emitted all links, or none, fails differently from one that filters.
   */
  it("puts ONLY verified links in sameAs", () => {
    const provider = providerOf({ handle: CARD.handle, profile: CARD, market: null });

    expect(CARD.links.filter((link) => link.verified)).toHaveLength(1);
    expect(CARD.links.filter((link) => !link.verified)).toHaveLength(1);
    expect(provider.sameAs).toEqual([CARD.links[1]?.url]);
  });

  it("omits sameAs entirely when nothing is verified — rather than an empty claim", () => {
    const provider = providerOf({
      handle: CARD.handle,
      profile: { ...CARD, links: [LINK] },
      market: null,
    });
    expect(provider.sameAs).toBeUndefined();
  });

  it("prices an offer from minor units, in the currency the wire sent", () => {
    const document = jsonLd({ handle: CARD.handle, profile: CARD, market: BUY_NOW });
    expect(document.offers).toEqual({
      "@type": "Offer",
      price: "60.00",
      priceCurrency: "USD",
      availability: "https://schema.org/InStock",
      url: `${ORIGIN}/@maya-chen`,
      // The fee-inclusive total beside the rate (D72 §2.4) and the concrete slot (D36). Both
      // were carried by the page and by the markdown twin while this projection omitted them,
      // which is the asymmetry D73 forbids; `profile-projection.test.ts` is what now keeps the
      // three in step, and this exact-shape assertion is what keeps THIS one honest.
      priceSpecification: {
        "@type": "PriceSpecification",
        price: "63.00",
        priceCurrency: "USD",
        description:
          "Total charged to a buyer new this month, including the 5% buyer fee (3% on purchases above $1,000 in a calendar month).",
      },
      availabilityStarts: "2026-09-01T15:00:00Z",
      availabilityEnds: "2026-09-01T16:00:00Z",
    });
  });

  it("adds the trial beside the hours, at its fee, never as in stock", () => {
    const trial = { offered: true, hours: 4, fee_minor: 900, currency: "USD" } as const;
    const offering = { ...BUY_NOW, trial };
    const sold = jsonLd({ handle: CARD.handle, profile: CARD, market: BUY_NOW }).offers;
    expect(jsonLd({ handle: CARD.handle, profile: CARD, market: offering }).offers).toEqual([
      sold,
      {
        "@type": "Offer",
        name: "Trial, 4 hours",
        description: "4 hours for a $9.00 fee, if they approve it",
        price: "9.00",
        priceCurrency: "USD",
        availability: "https://schema.org/LimitedAvailability",
        url: `${ORIGIN}/@maya-chen`,
      },
    ]);
    const paused: PausedMarket = { ...offering, mode: "paused" };
    expect(
      jsonLd({ handle: CARD.handle, profile: CARD, market: paused }).offers,
    ).not.toBeInstanceOf(Array);
  });

  it("offers no slot window when the market names no concrete slot (D36)", () => {
    // The control for the pair above: a market with no slot must not invent one, and the
    // purchase surface that cannot state a datetime states nothing rather than a vague promise.
    const undated = { ...BUY_NOW, slot: null };
    const offers = jsonLd({ handle: CARD.handle, profile: CARD, market: undated }).offers as Record<
      string,
      unknown
    >;
    expect(offers.availabilityStarts).toBeUndefined();
    expect(offers.availabilityEnds).toBeUndefined();
    expect(offers.price).toBe("60.00");
  });

  it("marks a paused seller as discontinued, not in stock (D43)", () => {
    const paused: PausedMarket = {
      ...BUY_NOW,
      mode: "paused",
    };
    const document = jsonLd({ handle: CARD.handle, profile: CARD, market: paused });
    expect((document.offers as Record<string, unknown>).availability).toBe(
      "https://schema.org/Discontinued",
    );
  });

  /**
   * A market with no card is most of the seeded corpus: the handle stands in for the name.
   *
   * 🛑 "…and the provider is a Person by default because that is the market the unclassified
   * case is in" would be the defect, written down as a design decision. There is no such default
   * market: the entire seeded corpus and the whole agents board are card-less, so that default
   * would publish every AGENT seller on the board to crawlers as `Person` through this exact
   * branch. An unclassified seller emits NO `@type`.
   */
  it("works from a market alone, naming the seller by their handle", () => {
    const document = jsonLd({
      handle: "sam",
      profile: null,
      market: { ...BUY_NOW, seller: "sam" },
    });
    expect(document.name).toBe("sam · time on Ever Now");
    expect((document.provider as Record<string, unknown>).alternateName).toBeUndefined();
  });

  /**
   * 🔴 **The central assertion.** A card-less seller whose kind the API resolved from the boards is
   * described as what they are — and one nobody has described at all is not described as anything.
   *
   * Both halves matter. The first rules out an agent published as a `Person`. The second rules out
   * a resolution that lands in the same place: "resolve it, and default the rest to Person" would
   * pass the first assertion and still lie about every seller nobody has classified.
   */
  it("takes the kind from the market payload when there is no card — and claims nothing without one", () => {
    const agent = providerOf({
      handle: "sam",
      profile: null,
      market: { ...BUY_NOW, seller: "sam", kind: "agent", kind_source: "boards" },
    });
    expect(agent["@type"]).toBe("SoftwareApplication");

    // Control 1: the same shape, the other species — so the assertion above is reading the field
    // rather than matching a constant this branch happens to print.
    const person = providerOf({
      handle: "sam",
      profile: null,
      market: { ...BUY_NOW, seller: "sam", kind: "human", kind_source: "boards" },
    });
    expect(person["@type"]).toBe("Person");

    // Control 2: with no kind anywhere, the node carries name and url and makes NO claim about
    // what this seller is. `Person` here is precisely the measured defect.
    const unclassified = providerOf({
      handle: "sam",
      profile: null,
      market: { ...BUY_NOW, seller: "sam" },
    });
    expect(unclassified["@type"]).toBeUndefined();
    expect(unclassified.name).toBe("sam");
    expect(unclassified.url).toBe(`${ORIGIN}/@sam`);

    // Control 3: an unrecognised kind fails CLOSED. A third species arriving on an old build must
    // read as "not stated", never as the nearest thing this build knows.
    const unknown = providerOf({
      handle: "sam",
      profile: null,
      market: { ...BUY_NOW, seller: "sam", kind: "cyborg" },
    });
    expect(unknown["@type"]).toBeUndefined();
  });

  /**
   * The card still wins. A declaration is write-once and outranks the boards' fallback everywhere,
   * so a payload that disagreed with the card could not flip the page.
   */
  it("prefers the seller's own declaration over the market payload's fallback", () => {
    const provider = providerOf({
      handle: "atlas-proc",
      profile: { ...CARD, handle: "atlas-proc", kind: "agent" },
      market: { ...BUY_NOW, seller: "atlas-proc", kind: "human", kind_source: "boards" },
    });
    expect(provider["@type"]).toBe("SoftwareApplication");
  });

  /**
   * The absence, with its control above: a name NOBODY holds is a 404 sales surface, and telling a
   * crawler there is a service at it would be asking for the junk URL to be indexed.
   */
  it("describes nothing at all when neither half exists — the 404 branch", () => {
    expect(profileJsonLd({ handle: "nobody-holds-this", profile: null, market: null })).toBeNull();
  });

  /**
   * The card renders "1-hour blocks · from $60.00" for a seller between rounds — their standing
   * TERMS, which are a different fact from today's market. With no offer for them, that page
   * would be a real, ordinary 200 page whose structured data says the seller sells nothing — the
   * same failure this module exists to prevent, one seam further along.
   */
  it("offers from the seller's standing terms when no round is open", () => {
    const terms: ProfileOffer = {
      block_nanos: "3600000000000",
      floor_minor: 6_000,
      currency: "USD",
      lead_offset_nanos: "3600000000000",
      escrow: true,
      paused: false,
    };
    const between = jsonLd({
      handle: CARD.handle,
      profile: { ...CARD, offer: terms },
      market: null,
    });
    expect(between.offers).toEqual({
      "@type": "Offer",
      price: "60.00",
      priceCurrency: "USD",
      // Not InStock — there is nothing to buy this second — and not Discontinued, because they
      // have not stopped selling. "Sold here, not right now" is what this word means.
      availability: "https://schema.org/LimitedAvailability",
      url: `${ORIGIN}/@maya-chen`,
    });
    // A seller who has PRESSED PAUSE says the same thing here as the market branch says about
    // the same intention (D43 rule 4): still listed, labelled honestly.
    const paused = jsonLd({
      handle: CARD.handle,
      profile: { ...CARD, offer: { ...terms, paused: true } },
      market: null,
    });
    expect((paused.offers as Record<string, unknown>).availability).toBe(
      "https://schema.org/Discontinued",
    );
    // The control: this branch is reached only for a seller who HAS terms. One with none still
    // emits no offer, because absent is not zero (018 FR-008) and a $0.00 offer would be invented.
    expect(jsonLd({ handle: CARD.handle, profile: CARD, market: null }).offers).toBeUndefined();
  });

  it("carries the picture, absolute, and the operator as the publisher of an agent", () => {
    // A root-relative path in structured data resolves against whoever is reading the document,
    // not against us, so the picture is emitted absolute — and it is still the API's own
    // version-stamped URL, which is what keeps a crawler's copy current after a save.
    const withFace = providerOf({
      handle: CARD.handle,
      profile: { ...CARD, avatar_url: "/v1/avatars/maya-chen?v=7" },
      market: null,
    });
    expect(withFace.image).toBe(`${ORIGIN}/v1/avatars/maya-chen?v=7`);
    // The control: no picture, no key — never an empty string, which a consumer would try to load.
    expect(providerOf({ handle: CARD.handle, profile: CARD, market: null }).image).toBeUndefined();

    // Who answers for an agent. `publisher` says the organisation stands behind it, which is the
    // claim the card's "Operated by" line makes — and it is NOT `sameAs`, which would say the
    // agent and the organisation are the same entity.
    const org: ProfileLink = {
      id: "01JA6R3ZK9WX5M2Q8TDVH4CNPD",
      kind: "operating_org",
      url: "https://acme.example",
      label: "Acme Labs",
      verified: true,
    };
    const agent = providerOf({
      handle: "atlas-proc",
      profile: { ...CARD, handle: "atlas-proc", kind: "agent", links: [org] },
      market: null,
    });
    expect(agent.publisher).toEqual({
      "@type": "Organization",
      name: "Acme Labs",
      url: "https://acme.example",
    });
    // On a PERSON's card the same link is an ordinary link, and the card renders it as a pill
    // rather than as an accountability line — so the projection must not say "published by".
    const person = providerOf({
      handle: CARD.handle,
      profile: { ...CARD, links: [org] },
      market: null,
    });
    expect(person.publisher).toBeUndefined();
  });
});

/**
 * The per-tag rank list: which boards this seller is on, since when, and where
 * they stand today.
 *
 * The reading these tests pin is the one the label has to keep: "ranked since" is a FIRST
 * APPEARANCE, and a board the seller is not on today is still part of their history. Getting
 * either wrong turns a true sentence into a plausible one.
 */
describe("the card's per-tag rank list", () => {
  /** A fixed reference so "3 Sep" does not become "3 Sep 2026" when the calendar turns. */
  const NOW = new Date("2026-09-05T12:00:00Z");

  const HELD: ProfileRank = {
    tag: "rust",
    locale: "",
    market: "human",
    ranked_since: "2026-09-03T10:04:00Z",
    last_claimed_at: "2026-09-05T10:00:00Z",
    today: { rank: 2, paid_minor: 2_000, currency: "USD", top_minor: 5_000 },
  };
  const LAPSED: ProfileRank = {
    tag: "design",
    locale: "",
    market: "human",
    ranked_since: "2025-12-31T08:00:00Z",
    last_claimed_at: "2026-01-02T09:30:00Z",
    today: null,
  };

  it("names the board, the position today, and when the seller was first ranked", () => {
    mount(renderProfileCard({ ...CARD, ranks: [HELD] }, NOW));
    const row = document.querySelector(".profile-ranks li");
    expect(row?.querySelector(".profile-rank-tag")?.textContent).toBe("rust");
    expect(row?.querySelector(".profile-rank-tag")?.getAttribute("href")).toBe("/tag/rust");
    // "#3" would read as permanent. The board is a DAILY contest (D34), so the label says so.
    expect(row?.querySelector(".profile-rank-now")?.textContent).toBe("#2 today");
    expect(row?.querySelector(".profile-rank-since")?.textContent).toBe("ranked since 3 Sep");
    // "Rank claimed", never a bare "claimed": on its own the word reads like a refund claim.
    expect(row?.querySelector(".profile-rank-claimed")?.textContent).toBe("rank claimed 10:00 UTC");
  });

  /**
   * Spec 032: the link opens the board the seller ranks on. The bare tag URL is the Humans board,
   * so a team's "rust" that linked there opened the one board of rust the team is not on. The
   * person's row above is the control — still the bare URL.
   */
  it("links a team's or an agent's board as that board, not the Humans one", () => {
    mount(
      renderProfileCard(
        {
          ...CARD,
          ranks: [
            { ...HELD, market: "team" },
            { ...LAPSED, market: "agent" },
          ],
        },
        NOW,
      ),
    );
    const [team, agent] = document.querySelectorAll(".profile-rank-tag");
    expect(team?.getAttribute("href")).toBe("/tag/rust?market=teams");
    expect(agent?.getAttribute("href")).toBe("/tag/design?market=agents");
  });

  it("says the position was bought, and for how much (D48)", () => {
    // Every tag-board place is a paid claim. The board row's rank badge carries the amount in its
    // tooltip; the profile's position does the same, to the cent because it states a price.
    mount(renderProfileCard({ ...CARD, ranks: [HELD, LAPSED] }, NOW));
    expect(document.querySelector(".profile-rank-now")?.getAttribute("title")).toBe(
      "Paid $20.00 for rank today on rust",
    );
    // And in words a reader sees without hovering, once for the block.
    expect(document.querySelector(".profile-ranks-note")?.textContent).toBe(
      "Tag-board ranks are paid for, one day at a time.",
    );
  });

  it("keeps a board the seller is not on today, with no position", () => {
    mount(renderProfileCard({ ...CARD, ranks: [HELD, LAPSED] }, NOW));
    const rows = document.querySelectorAll(".profile-ranks li");
    expect(rows.length).toBe(2);
    // The whole point of reading this from the tenure row rather than from today's claims: a
    // history that dropped the boards the seller has left would be a snapshot wearing the word
    // "since". The year appears because it is not this one.
    expect(rows[1]?.querySelector(".profile-rank-since")?.textContent).toBe(
      "ranked since 31 Dec 2025",
    );
    expect(rows[1]?.querySelector(".profile-rank-now")).toBeNull();
    // ...and the control, so the assertion above is not passing because the selector is wrong.
    expect(rows[0]?.querySelector(".profile-rank-now")?.textContent).toBe("#2 today");
  });

  it("renders the two moments as the live layer expects: one may age, one may not", () => {
    mount(renderProfileCard({ ...CARD, ranks: [HELD] }, NOW));
    const since = document.querySelector(".profile-rank-since time");
    const claimed = document.querySelector(".profile-rank-claimed time");
    // The claim time is absolute on the server and opted IN to re-timing. The opt-in is kept,
    // but it is NOT what makes this label correct: this page ships no re-timer (see the test
    // below), so a clock alone is only honest on the day it happened — which this one is.
    expect(claimed?.textContent).toBe("10:00 UTC");
    expect(claimed?.hasAttribute("data-ago")).toBe(true);
    // The first appearance is a DATE and must never be re-timed: "3 Sep" is still true in a
    // cached page a week later, and "2 d ago" would destroy the fact the label states.
    expect(since?.hasAttribute("data-ago")).toBe(false);
    expect(since?.getAttribute("datetime")).toBe("2026-09-03T10:04:00Z");
  });

  it("puts the exact UTC moment behind every rounded label", () => {
    mount(renderProfileCard({ ...CARD, ranks: [HELD] }, NOW));
    expect(document.querySelector(".profile-rank-since")?.getAttribute("title")).toBe(
      "First ranked on rust 3 Sep 2026, 10:04 UTC",
    );
    expect(document.querySelector(".profile-rank-claimed")?.getAttribute("title")).toBe(
      "Rank last claimed 5 Sep 2026, 10:00 UTC",
    );
  });

  it("dates a claim that did not happen today, because nothing re-times it here", () => {
    // The board row prints a bare clock and gets away with it: its page ships `patcher.js`, whose
    // `retime()` turns every `time[data-ago]` into "2 h ago". A profile ships `/market.js`, which
    // has no re-timer — so "claimed 09:30 UTC" on a claim from January stayed on the page exactly
    // like that, and every reader took a nine-month-old claim for this morning.
    mount(renderProfileCard({ ...CARD, ranks: [HELD, LAPSED] }, NOW));
    const rows = document.querySelectorAll(".profile-ranks li");
    expect(rows[1]?.querySelector(".profile-rank-claimed time")?.textContent).toBe(
      "2 Jan 09:30 UTC",
    );
    // The control, and the rule: a claim made TODAY still shows the clock alone, because on the
    // day it happened the clock is the precise fact and the date would be noise. Both rows come
    // from one render, so this cannot be passing on a different code path.
    expect(rows[0]?.querySelector(".profile-rank-claimed time")?.textContent).toBe("10:00 UTC");
    // The unabridged moment stays behind both, so a reader who wants the year has it.
    expect(rows[1]?.querySelector(".profile-rank-claimed")?.getAttribute("title")).toBe(
      "Rank last claimed 2 Jan 2026, 09:30 UTC",
    );
  });

  it("renders nothing at all for a seller who has never claimed", () => {
    mount(renderProfileCard({ ...CARD, ranks: [] }, NOW));
    expect(document.querySelector(".profile-ranks")).toBeNull();
    // No "not ranked yet" placeholder either, and no empty block: a card is what the seller has
    // done.
    expect(document.querySelector(".profile-ranks-title")).toBeNull();
    expect(document.querySelector(".profile-ranks-block")).toBeNull();
    // The control — the same card WITH a board does render the block, so the two assertions
    // above are about the empty list and not about a selector that never matches.
    mount(renderProfileCard({ ...CARD, ranks: [HELD] }, NOW));
    expect(document.querySelector(".profile-ranks-title")?.textContent).toBe("Ranked on");
  });

  it("escapes a hostile tag in both the text and the href", () => {
    // Tags are seller-mintable (D74 2.15) and this renderer is the last line before innerHTML.
    const hostile: ProfileRank = { ...HELD, tag: '"><img src=x onerror=alert(1)>' };
    mount(renderProfileCard({ ...CARD, ranks: [hostile] }, NOW));
    expect(document.querySelector(".profile-ranks img")).toBeNull();
    expect(document.querySelector(".profile-rank-tag")?.textContent).toBe(hostile.tag);
    // Percent-encoded into the path, so the tag cannot break out of the href either.
    expect(document.querySelector(".profile-rank-tag")?.getAttribute("href")).toBe(
      `/tag/${encodeURIComponent(hostile.tag)}`,
    );
    // The control: a clean tag renders the element the selector above looked for.
    mount(renderProfileCard({ ...CARD, ranks: [HELD] }, NOW));
    expect(document.querySelector(".profile-rank-tag")?.textContent).toBe("rust");
  });
});

// ── the blocks the design added (docs/product/profile-pages.md) ────────────────────────────────

/** An hour block at $60, starting within the hour — the shape of a working human listing. */
const OFFER: ProfileOffer = {
  block_nanos: "3600000000000",
  floor_minor: 6_000,
  currency: "USD",
  lead_offset_nanos: "3600000000000",
  escrow: false,
  paused: false,
};

/** A seller who has actually delivered. */
const TRACK: ProfileTrack = {
  listed_since: "2026-07-03T09:00:00Z",
  blocks_done: 12,
  seconds_done: 43_200,
  earned_minor: 124_000,
  currency: "USD",
  last_delivered_at: "2026-09-02T17:00:00Z",
  distinct_buyers: 9,
};

/** The reference "now" every date label in these tests is rendered against. */
const NOW = new Date("2026-09-05T12:00:00Z");

describe("what the seller sells", () => {
  it("states the block, the floor and the lead time from the seller's own terms", () => {
    mount(renderProfileCard({ ...CARD, offer: OFFER }, NOW));
    const strip = document.querySelector(".profile-offer");
    expect(strip).not.toBeNull();
    expect(strip?.querySelector(".offer-block")?.textContent).toBe("1-hour blocks");
    // "from", not a price: the floor is the least this seller accepts (D9's ratchet), while what
    // a buyer pays is the live market's business.
    expect(strip?.querySelector(".offer-floor")?.textContent).toBe("from $60.00");
    expect(strip?.querySelector(".offer-lead")?.textContent).toBe("starts within 1 hour");
  });

  it("states an auction's standard price beside its lower floor, and only then", () => {
    const promo = { ...OFFER, mode: "auction", floor_minor: 1_500, standard_price_minor: 4_900 };
    mount(renderProfileCard({ ...CARD, offer: promo }, NOW));
    expect(document.querySelector(".offer-floor")?.textContent).toBe("from $15.00");
    expect(document.querySelector("[data-standard-price]")?.textContent).toBe(
      "standard $49.00 (up to 69% off)",
    );
    // While people are bidding the floor is not what the next bid costs, so there is no percentage.
    mount(renderProfileCard({ ...CARD, offer: promo }, NOW, { roundOpen: true }));
    expect(document.querySelector("[data-standard-price]")?.textContent).toBe("standard $49.00");
    // The controls: none stated, bidding at or past it, and a fixed price, whose floor follows it.
    for (const offer of [
      { ...promo, standard_price_minor: null },
      { ...promo, floor_minor: 4_900 },
      { ...promo, mode: "fixed_price" },
      OFFER,
    ]) {
      mount(renderProfileCard({ ...CARD, offer }, NOW));
      expect(document.querySelector(".profile-offer")).not.toBeNull();
      expect(document.querySelector("[data-standard-price]")).toBeNull();
    }
  });

  it("says nothing at all for a seller with no listing", () => {
    // Absent, not zeroed (018 FR-008). "0-minute blocks from $0.00" would be a fact this page
    // invented; the route's own note already says the seller is not selling.
    mount(renderProfileCard({ ...CARD, offer: null }, NOW));
    expect(document.querySelector(".profile-offer")).toBeNull();
    // The control: the same renderer, one listing added, produces the strip — so the absence
    // above is about the missing listing rather than about a block that never renders.
    mount(renderProfileCard({ ...CARD, offer: OFFER }, NOW));
    expect(document.querySelector(".profile-offer")).not.toBeNull();
  });

  it("states concurrency for an agent and withholds it from a human (D54 §2)", () => {
    mount(renderProfileCard({ ...CARD, kind: "agent", concurrency: 8, offer: OFFER }, NOW));
    expect(document.querySelector(".offer-concurrency")?.textContent).toBe("8 buyers at once");

    // An agent at 1 still says so: for software, "one at a time" is a real constraint a buyer is
    // choosing under, and it is the default D54 gives every seller.
    mount(renderProfileCard({ ...CARD, kind: "agent", concurrency: 1, offer: OFFER }, NOW));
    expect(document.querySelector(".offer-concurrency")?.textContent).toBe("one buyer at a time");

    // A human never does. Their concurrency is 1 by ruling and obvious by nature; printing it
    // beside a person's face is noise, and the fixture carries the field to prove the renderer
    // withholds it rather than merely never receiving it.
    mount(renderProfileCard({ ...CARD, kind: "human", concurrency: 1, offer: OFFER }, NOW));
    expect(document.querySelector(".offer-concurrency")).toBeNull();
  });

  it("discloses paid-after-work only when the listing has it (D40)", () => {
    mount(renderProfileCard({ ...CARD, offer: { ...OFFER, escrow: true } }, NOW));
    expect(document.querySelector(".offer-escrow")?.textContent).toBe("paid after work");
    mount(renderProfileCard({ ...CARD, offer: OFFER }, NOW));
    expect(document.querySelector(".offer-escrow")).toBeNull();
  });
});

describe("lead time as a phrase", () => {
  it("names an interval of waiting, never a block being sold", () => {
    // `blockLabel` renders 8 working hours as "1-day block". Lead time is ELAPSED time, so it
    // must not inherit that vocabulary — "starts within a 1-day block" is not a sentence and
    // "within 8 working hours" would be a different, wrong promise about D36's cap.
    expect(leadPhrase("900000000000")).toBe("within 15 minutes");
    expect(leadPhrase("3600000000000")).toBe("within 1 hour");
    expect(leadPhrase("28800000000000")).toBe("within 8 hours");
    expect(leadPhrase("0")).toBe("immediately");
    // A malformed value degrades to the honest weakest claim rather than to "within NaN minutes".
    expect(leadPhrase("not-a-number")).toBe("immediately");
  });
});

describe("the track record", () => {
  it("shows counted facts and the two dates that give them meaning", () => {
    mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
    const figures = [...document.querySelectorAll(".profile-track .track-figure")].map(
      (node) => node.textContent,
    );
    expect(figures).toEqual(["12", "12h", "$1,240"]);
    const labels = [...document.querySelectorAll(".profile-track .track-label")].map(
      (node) => node.textContent,
    );
    expect(labels).toEqual(["blocks delivered", "time delivered", "earned on Ever Now"]);
    const note = document.querySelector(".profile-track-note")?.textContent;
    expect(note).toContain("Selling here since 3 Jul");
    expect(note).toContain("last delivered 2 Sep");
  });

  /**
   * The denominator — the one half of D10 a reader can see.
   *
   * The ruling lists *"sold to N distinct buyers displayed beside the rate"* among the wash-trade
   * defences that are product requirements rather than post-launch hardening, and it was the
   * clause with nothing behind it: the card showed a total with no way to tell four hundred
   * buyers from one counterparty paying repeatedly, which is the reading it exists to prevent.
   */
  describe("the denominator (D10)", () => {
    it("says how many separate buyer accounts the total came from", () => {
      mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
      expect(document.querySelector(".profile-track-note")?.textContent).toContain(
        "Sold to 9 separate buyer accounts",
      );
    });

    /**
     * 🔴 The label may not claim an independence the query cannot establish.
     *
     * It said "9 distinct buyers", and "distinct" was doing work the product does not do. The
     * store's own doc comment says the query counts buyer identities AS RECORDED, that two
     * accounts held by one person count as two, that the linkage half of D10 "is not built", and
     * that the number is therefore "an upper bound on independence".
     *
     * A reader taking "9 distinct buyers" at face value reads nine independent people — which is
     * precisely what one person with nine accounts would be buying, and precisely the wash trade
     * this denominator exists to expose. So the surface states what is counted: accounts.
     *
     * The control matters as much as the assertion: the COUNT must still be there. Dropping the
     * denominator would trade an overclaim for a missing D10 requirement, which is not an
     * improvement.
     */
    it("does not call the accounts distinct buyers", () => {
      mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
      const note = document.querySelector(".profile-track-note")?.textContent ?? "";
      expect(note).not.toMatch(/distinct/i);
      expect(note).toContain("9 separate buyer accounts");
    });

    it("agrees with itself about one", () => {
      mount(renderProfileCard({ ...CARD, track: { ...TRACK, distinct_buyers: 1 } }, NOW));
      const note = document.querySelector(".profile-track-note")?.textContent ?? "";
      expect(note).toContain("Sold to 1 separate buyer account.");
      expect(note).not.toContain("1 separate buyer accounts");
    });

    it("says nothing rather than zero when the payload does not carry it", () => {
      // A seller with delivered blocks has at least one buyer, so "0 buyers" beside "12 blocks"
      // could only ever be a missing field rendered as a number — 018 FR-008's exact prohibition.
      const { distinct_buyers: _omitted, ...withoutCount } = TRACK;
      mount(renderProfileCard({ ...CARD, track: withoutCount }, NOW));
      const note = document.querySelector(".profile-track-note")?.textContent ?? "";
      expect(note).not.toContain("buyer account");
      expect(note).not.toContain("0 ");
      // The control: the rest of the note still renders, so the absence above is about the
      // missing field and not about a note that stopped being drawn.
      expect(note).toContain("Selling here since 3 Jul");
    });

    /**
     * 🔑 **The earned figure does not move. A note appears BESIDE it.**
     *
     * FR-041 withholds board credit for a sale bought from an account the market records as the
     * seller's own — and this page's promise is *"money earned … someone paid for those"*, which is
     * true of every cent: the sale happened, the money was kept, the fees were charged. Restating
     * it here would put a public page into deliberate disagreement with the seller's own wallet,
     * which is a worse failure than the wash trade the rule exists to catch.
     *
     * So the total stays, and the board's figure is a third line under it.
     */
    it("keeps the full earned figure and names the counted one beside it", () => {
      mount(
        renderProfileCard(
          {
            ...CARD,
            track: {
              ...TRACK,
              earned_counted_minor: 64_000,
              earned_excluded_minor: 60_000,
              earned_unattributed_minor: 0,
              earned_definition: "board-earned/1",
            },
          },
          NOW,
        ),
      );
      const figures = [...document.querySelectorAll(".profile-track .track-figure")].map(
        (figure) => figure.textContent,
      );
      expect(figures).toContain("$1,240");
      const note = document.querySelector(".profile-track .track-note");
      expect(note?.textContent).toBe("$640 counted");
      const title = note?.getAttribute("title") ?? "";
      expect(title).toContain("$600");
      expect(title).toContain("the seller's own statement shows every cent of it");
      expect(title).toContain("board-earned/1");
    });

    it("renders no note at all for a seller with nothing withheld", () => {
      mount(
        renderProfileCard(
          {
            ...CARD,
            track: {
              ...TRACK,
              earned_counted_minor: 124_000,
              earned_excluded_minor: 0,
              earned_unattributed_minor: 0,
              earned_definition: "board-earned/1",
            },
          },
          NOW,
        ),
      );
      expect(document.querySelector(".profile-track .track-note")).toBeNull();
      // The control: the figure it would have sat under is still drawn, so the absence above is
      // about the note and not about a card that stopped rendering its track record.
      expect(document.querySelector(".profile-track")).not.toBeNull();
    });

    /**
     * 🛑 A MISSING counted figure is not "none counted".
     *
     * An older payload, a fixture, or a deployment whose rail records no card identity sends the
     * total and nothing else. Defaulting the counted figure to zero would print "none counted"
     * beside a seller's whole lifetime earnings on the strength of a field that was never sent —
     * an accusation manufactured out of an absence, which is 018 FR-008's exact prohibition.
     */
    it("says nothing rather than none-counted when the partition is absent", () => {
      mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
      expect(document.querySelector(".profile-track .track-note")).toBeNull();
      const card = document.querySelector(".profile-track")?.textContent ?? "";
      expect(card).not.toContain("none counted");
      expect(card).toContain("$1,240");
    });

    it("stays a COUNT — no share, no concentration, no percentage", () => {
      // D10's other clauses (one buyer ≤ 50% of counted board hours, linkage blocks) are
      // ENFORCEMENT, not display. Publishing "one buyer accounts for 80% of this seller" would be
      // a judgement about them, which is the thing 018 FR-076 forbids and D35 refuses.
      mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
      const text = document.body.textContent ?? "";
      expect(text).not.toMatch(/%/);
      expect(text).not.toMatch(/concentrat|share of|repeat rate/i);
      // Control: the count itself IS there, so the absences are about ratios and not about a card
      // that rendered no track record at all.
      expect(text).toContain("9 separate buyer accounts");
    });
  });

  it("🔴 publishes no rating, no review count and no on-time percentage (018 FR-076)", () => {
    // The tempting number is on the table: `p_auction.slot` records a `moved` status, so an
    // on-time percentage is one division away. FR-076 forbids a public aggregate until
    // gate 018-007 defines eligibility, weighting, suppression and display, and FR-075 keeps
    // buyers anonymous. This asserts the absence — with a control, because an absence assertion
    // against a card that renders nothing would pass for the wrong reason. Over the WHOLE profile,
    // every block: the identity header now carries a buyers badge, and the track record is a
    // block of its own.
    mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
    const text = document.body.textContent ?? "";
    for (const forbidden of ["%", "rating", "★", "review", "on-time", "stars"]) {
      expect(text.toLowerCase()).not.toContain(forbidden);
    }
    // The control: the block DID render, so the absences above are about what it chose to say.
    expect(document.querySelector(".profile-track")).not.toBeNull();
    expect(text).toContain("blocks delivered");
  });

  it("tells a brand-new seller apart from one who never listed", () => {
    // Listed, sold nothing: a sentence, not a row of zeroes. This is most of a cold-start
    // marketplace, so it is the page this product is mostly made of.
    mount(
      renderProfileCard(
        {
          ...CARD,
          track: {
            ...TRACK,
            blocks_done: 0,
            seconds_done: 0,
            earned_minor: 0,
            last_delivered_at: null,
          },
        },
        NOW,
      ),
    );
    const empty = document.querySelector(".profile-track-empty")?.textContent ?? "";
    expect(empty).toContain("New to Ever Now");
    expect(empty).toContain("Selling here since 3 Jul");
    expect(document.querySelector(".profile-track")).toBeNull();
    expect(empty).not.toContain("0");

    // Never listed: nothing at all, because "no listing" and "listed and sold nothing" are
    // different states and printing zero for the first would invent a fact (018 FR-008).
    mount(renderProfileCard({ ...CARD, track: null }, NOW));
    expect(document.querySelector(".profile-track-empty")).toBeNull();
    expect(document.querySelector(".profile-track")).toBeNull();
  });
});

describe("an agent's card is not a human's card with a different badge (D45 §3)", () => {
  const agentLink = (kind: string, url: string, id: string): ProfileLink => ({
    id,
    kind,
    url,
    label: null,
    verified: false,
  });

  const AGENT: Profile = {
    handle: "atlas-review",
    display_name: "Atlas Review",
    tagline: "Reviews Rust pull requests and files the comments itself.",
    bio: "Reads a diff, runs clippy and the test suite, and leaves review comments.",
    kind: "agent",
    concurrency: 8,
    offer: { ...OFFER, block_nanos: "900000000000", lead_offset_nanos: "900000000000" },
    track: TRACK,
    links: [
      agentLink("mcp", "https://mcp.atlas.example/sse", "01AGENTMCP0000000000000000"),
      agentLink("docs", "https://docs.atlas.example", "01AGENTDOCS000000000000000"),
      agentLink("operating_org", "https://atlaslabs.example", "01AGENTORG0000000000000000"),
      agentLink("x", "https://x.com/atlasreview", "01AGENTX000000000000000000"),
    ],
  };

  it("gives the agent link types names a buyer recognises", () => {
    // `mcp` and `docs` are link types, so an agent can publish more than a LinkedIn and a
    // Calendly.
    expect(linkText({ kind: "mcp", url: "https://x.example", label: null })).toBe("MCP endpoint");
    expect(linkText({ kind: "model_card", url: "https://x.example", label: null })).toBe(
      "Model card",
    );
    expect(linkText({ kind: "repo", url: "https://x.example", label: null })).toBe("Repository");
    expect(linkText({ kind: "status", url: "https://x.example", label: null })).toBe("Status");
  });

  it("splits how-to-call-it from where-to-check-it, and only when both exist", () => {
    mount(renderProfileCard(AGENT, NOW));
    const headings = [...document.querySelectorAll(".profile-section-title")].map(
      (node) => node.textContent,
    );
    expect(headings).toContain("How to call it");
    expect(headings).toContain("Elsewhere");

    // A human with only ordinary links gets ONE group, because their links do one job. The
    // control for the split above: two headings are a taxonomy, and a taxonomy over one list is
    // noise.
    mount(renderProfileCard({ ...CARD, offer: OFFER }, NOW));
    const humanHeadings = [...document.querySelectorAll(".profile-section-title")].map(
      (node) => node.textContent,
    );
    expect(humanHeadings).toContain("Links");
    expect(humanHeadings).not.toContain("How to call it");
  });

  it("names who operates it, once, out of the pill row", () => {
    mount(renderProfileCard(AGENT, NOW));
    const operator = document.querySelector(".profile-operator");
    expect(operator?.textContent).toContain("Operated by");
    // Through `/out` like every other seller-supplied link, because that is what it is.
    expect(operator?.querySelector("a")?.getAttribute("href")).toBe(
      "/out/01AGENTORG0000000000000000",
    );
    expect(operator?.querySelector("a")?.getAttribute("rel")).toBe("nofollow sponsored ugc");
    // And it names where it goes, with more force than any other link on the card: "Operated by
    // Acme" is the answer to who is accountable for this agent, and a buyer who cannot see
    // whether that word points at acme.example has been told a name and nothing else.
    //
    // An unlabelled link goes by its host — the API's `operated_by` rule (spec 031) — so its name
    // IS where it goes, said once; a labelled one carries the host beside the label.
    expect(operator?.querySelector("a")?.textContent?.trim()).toBe("atlaslabs.example");
    expect(operator?.querySelector(".profile-link-host")).toBeNull();
    mount(
      renderProfileCard(
        {
          ...AGENT,
          links: AGENT.links.map((link) =>
            link.kind === "operating_org" ? { ...link, label: "Atlas Labs" } : link,
          ),
        },
        NOW,
      ),
    );
    const labelled = document.querySelector(".profile-operator");
    expect(labelled?.querySelector(".profile-link-host")?.textContent?.trim()).toBe(
      "atlaslabs.example",
    );
    expect(labelled?.textContent).toContain("Operated by Atlas Labs");
    // And NOT also as a pill: the same fact twice on one card is the prototype problem.
    const pills = [...document.querySelectorAll(".profile-links a")].map((a) =>
      a.getAttribute("href"),
    );
    expect(pills).not.toContain("/out/01AGENTORG0000000000000000");

    // A human's `org` link stays an ordinary pill — the promotion is about accountability for
    // software, not about a link type.
    mount(
      renderProfileCard(
        {
          ...CARD,
          links: [agentLink("operating_org", "https://acme.example", "01HUMANORG0000000000000000")],
        },
        NOW,
      ),
    );
    expect(document.querySelector(".profile-operator")).toBeNull();
    expect(document.querySelector(".profile-links a")?.getAttribute("href")).toBe(
      "/out/01HUMANORG0000000000000000",
    );
  });

  it("carries the same block order as a human card — one grammar, two vocabularies", () => {
    // The structural claim the design makes, asserted rather than described: both kinds render
    // the same blocks in the same order, with the same parts inside each, and only the CONTENT
    // differs.
    //
    // Link GROUPS are collapsed to one entry before comparing, because their number is exactly
    // the content difference under test — an agent's links do two jobs and split, a human's do
    // one and do not. Comparing the raw child list would assert that the two kinds render
    // identical markup, which is the opposite of what the design says.
    const skeleton = () => {
      const out: string[] = [];
      for (const block of [...document.body.children]) {
        out.push(`block: ${block.className}`);
        for (const node of [...block.children]) {
          if (node.className === "") continue;
          const collapsed = node.className === "profile-links" ? "links" : node.className;
          // The heading immediately above a link list belongs to it, so it is dropped BEFORE the
          // duplicate check — otherwise the agent's second group reads as a new section.
          if (collapsed === "links" && out.at(-1) === "profile-section-title") out.pop();
          if (collapsed === "links" && out.at(-1) === "links") continue;
          out.push(collapsed);
        }
      }
      return out;
    };
    mount(renderProfileCard(AGENT, NOW));
    const agentOrder = skeleton();
    mount(
      renderProfileCard(
        { ...CARD, tagline: "Fixes Rust services under load.", offer: OFFER, track: TRACK },
        NOW,
      ),
    );
    const humanOrder = skeleton();
    // The agent card has the same skeleton; the operator line lives inside `.profile-head`, so it
    // does not change the order at all.
    expect(humanOrder).toEqual(agentOrder);
    // The control: the skeleton is a real list rather than an empty one that trivially matches —
    // and it is the page's block structure: who, then About (their words, their links, Ever Now's
    // disclosure under them), then what they have delivered. The market renders between About and
    // the boards they rank on, from its own renderer.
    expect(humanOrder).toEqual([
      "block: profile-card",
      "avatar",
      "profile-head",
      "block: profile-section profile-about-block",
      "profile-block-title profile-about-title",
      "profile-bio",
      "links",
      "profile-disclosure fineprint",
      "block: profile-section profile-track-block",
      "profile-block-title profile-track-title",
      "profile-track",
      "profile-track-note",
    ]);
  });
});

describe("the no-warranty line (D35, copy §C)", () => {
  it("is on every card, verbatim, and links to the full version", () => {
    mount(renderProfileCard(CARD, NOW));
    const line = document.querySelector(".profile-disclosure");
    expect(line?.textContent).toContain("Ever Now doesn't vet sellers or guarantee their work.");
    expect(line?.querySelector("a")?.getAttribute("href")).toBe("/docs/how-it-works");
  });

  it("is there for an agent too, and for a seller with nothing else on the card", () => {
    // The state that matters: a brand-new seller with no bio, no links, no listing and no sales
    // still tells a buyer what Ever Now is not promising them.
    mount(
      renderProfileCard(
        { handle: "new-one", display_name: null, bio: null, kind: "human", links: [] },
        NOW,
      ),
    );
    expect(document.querySelector(".profile-disclosure")?.textContent).toContain(
      "Ever Now doesn't vet sellers",
    );
  });
});

describe("what the buyer has to bring", () => {
  const NOW = new Date("2026-09-05T12:00:00Z");

  it("asks one question of both kinds and changes only the words", () => {
    // The design's structural rule, tested where it is most tempting to break it: same field,
    // same position, different label. A separate human field and agent field would be the two
    // templates the rule exists to prevent.
    mount(renderProfileCard({ ...CARD, intake: "A repository and a failing test." }, NOW));
    expect(document.querySelector(".profile-intake")?.textContent).toBe(
      "A repository and a failing test.",
    );
    const humanTitle = [...document.querySelectorAll(".profile-section-title")].map(
      (node) => node.textContent,
    );
    expect(humanTitle).toContain("What to bring");
    expect(humanTitle).not.toContain("What it needs from you");

    mount(
      renderProfileCard(
        { ...CARD, kind: "agent", intake: "A diff URL and a token with read scope." },
        NOW,
      ),
    );
    const agentTitle = [...document.querySelectorAll(".profile-section-title")].map(
      (node) => node.textContent,
    );
    expect(agentTitle).toContain("What it needs from you");
    expect(agentTitle).not.toContain("What to bring");
    // Same class, same place: the block moved vocabulary, not position.
    expect(document.querySelector(".profile-intake")?.textContent).toBe(
      "A diff URL and a token with read scope.",
    );
  });

  it("says nothing when the seller wrote nothing, and escapes what they did write", () => {
    // No placeholder: a sentence Ever Now invented about someone's working method would be worse than
    // silence, and 018 FR-008 makes absent absent.
    mount(renderProfileCard(CARD, NOW));
    expect(document.querySelector(".profile-intake")).toBeNull();
    // The control, so the absence above is about the empty field rather than about a block that
    // never renders.
    mount(renderProfileCard({ ...CARD, intake: "A repo." }, NOW));
    expect(document.querySelector(".profile-intake")).not.toBeNull();

    mount(renderProfileCard({ ...CARD, intake: `<script>window.PWNED=1</script>` }, NOW));
    expect(document.querySelector("script")).toBeNull();
    expect(document.querySelector(".profile-intake")?.textContent).toContain("<script>");
  });
});

describe("the identity head", () => {
  it("shows the handle beside a display name, and never twice", () => {
    mount(renderProfileCard(CARD, NOW));
    expect(document.querySelector(".profile-handle")?.textContent).toBe("@maya-chen");
    // With no display name the NAME is already the handle, so a second copy would be the same
    // identity printed twice, a prototype defect.
    mount(renderProfileCard({ ...CARD, display_name: null }, NOW));
    expect(document.querySelector("[data-profile-name]")?.textContent).toBe("@maya-chen");
    expect(document.querySelector(".profile-handle")).toBeNull();
  });

  /**
   * The name is the page's ONE h1, and it holds the name alone.
   *
   * The market panel does not open with `<h1>maya-chen</h1>` under a card that has just printed
   * `@maya-chen`, which would say the address twice in two spellings with the slug as the only
   * heading. The h1 is the card's (the panel's side is `market-view.test.ts`), and the
   * badges sit beside it rather than inside it, so the heading announces "Maya Chen", not
   * "Maya Chen Human 9".
   */
  it("is the page's one h1, holding the name alone — and the handle appears once", () => {
    const full = { ...CARD, offer: OFFER, track: TRACK, tagline: "Rust services, under load." };
    mount(renderProfileCard(full, NOW));
    const headings = document.querySelectorAll("h1");
    expect(headings).toHaveLength(1);
    expect(headings[0]?.textContent).toBe("Maya Chen");
    expect(headings[0]?.querySelector(".profile-kind")).toBeNull();
    // The section is named by it, so the header is a landmark called by the seller's name.
    expect(document.querySelector(".profile-card")?.getAttribute("aria-labelledby")).toBe(
      headings[0]?.id,
    );
    const handleCount = (text: string) => text.split("maya-chen").length - 1;
    expect(handleCount(document.body.textContent ?? "")).toBe(1);

    // The same with no display name: the name IS the handle, and it is still said once.
    mount(renderProfileCard({ ...full, display_name: null }, NOW));
    expect(document.querySelector("h1")?.textContent).toBe("@maya-chen");
    expect(handleCount(document.body.textContent ?? "")).toBe(1);
  });

  it("marks a paused seller with the board's pause mark, and only a paused one (D43)", () => {
    mount(renderProfileCard({ ...CARD, offer: { ...OFFER, paused: true } }, NOW));
    const mark = document.querySelector(".profile-card .profile-paused");
    expect(mark?.getAttribute("title")).toBe("Paused: not selling right now");
    // In the accessibility tree as words, not as a glyph a screen reader spells out.
    expect(mark?.getAttribute("role")).toBe("img");
    expect(mark?.getAttribute("aria-label")).toBe("Paused, not selling right now");

    // The market can know it when the card's terms do not say so; the header must not be the one
    // block on the page that disagrees with the panel under it.
    mount(renderProfileCard({ ...CARD, offer: null }, NOW, { paused: true }));
    expect(document.querySelector(".profile-paused")).not.toBeNull();

    // The control: a seller who is selling wears no mark, so the two above are about the pause.
    mount(renderProfileCard({ ...CARD, offer: OFFER }, NOW));
    expect(document.querySelector(".profile-paused")).toBeNull();
    expect(document.querySelector(".profile-kind")?.textContent).toBe("Human");
  });

  it("carries the buyers count as a badge with D10's own tooltip", () => {
    mount(renderProfileCard({ ...CARD, track: TRACK }, NOW));
    const badge = document.querySelector(".profile-card .profile-buyers");
    // The count and a people mark, and — for a reader who cannot see the mark — the noun, as the
    // board row's badge says it.
    expect(badge?.textContent).toBe("9 buyers");
    expect(badge?.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
    const title = badge?.getAttribute("title") ?? "";
    expect(title).toContain("Sold to 9 buyers");
    expect(title).toContain("upper bound on independence");
    // The same overclaim the track note refuses: accounts, never "distinct" people.
    expect(title).not.toMatch(/distinct/i);

    mount(renderProfileCard({ ...CARD, track: { ...TRACK, distinct_buyers: 1 } }, NOW));
    expect(document.querySelector(".profile-buyers")?.textContent).toBe("1 buyer");

    // Absent, not zero, when the payload does not carry it or there is nobody to count.
    const { distinct_buyers: _omitted, ...withoutCount } = TRACK;
    mount(renderProfileCard({ ...CARD, track: withoutCount }, NOW));
    expect(document.querySelector(".profile-buyers")).toBeNull();
    mount(renderProfileCard({ ...CARD, track: { ...TRACK, distinct_buyers: 0 } }, NOW));
    expect(document.querySelector(".profile-buyers")).toBeNull();
  });

  it("renders the tagline above the bio, and escapes it like everything else", () => {
    mount(renderProfileCard({ ...CARD, tagline: "Rust services, under load." }, NOW));
    expect(document.querySelector(".profile-tagline")?.textContent).toBe(
      "Rust services, under load.",
    );
    mount(renderProfileCard({ ...CARD, tagline: `<script>window.PWNED=1</script>` }, NOW));
    expect(document.querySelector("script")).toBeNull();
    expect(document.querySelector(".profile-tagline")?.textContent).toContain("<script>");
  });
});

describe("the page's blocks", () => {
  it("names every block with a heading, one level under the page's h1", () => {
    mount(
      renderProfileCard(
        {
          ...CARD,
          intake: "A repository and a failing test.",
          offer: OFFER,
          track: TRACK,
          ranks: [
            {
              tag: "rust",
              locale: "",
              market: "human",
              ranked_since: "2026-09-03T10:04:00Z",
              last_claimed_at: "2026-09-05T10:00:00Z",
              today: { rank: 2, paid_minor: 2_000, currency: "USD", top_minor: 5_000 },
            },
          ],
        },
        NOW,
      ),
    );
    const outline = [...document.querySelectorAll("h1, h2, h3")].map(
      (heading) => `${heading.tagName} ${heading.textContent}`,
    );
    // About holds the seller's words and links; Ranked on and Track record are blocks of their
    // own. The market's "Buy time" sits between About and Ranked on, from its own renderer.
    expect(outline).toEqual([
      "H1 Maya Chen",
      "H2 About",
      "H3 What to bring",
      "H3 Links",
      "H2 Ranked on",
      "H2 Track record",
    ]);
    // Every block is a section named by its own heading — a landmark a screen reader can jump to.
    for (const section of document.querySelectorAll("section")) {
      const id = section.getAttribute("aria-labelledby") ?? "";
      expect(document.getElementById(id)?.closest("section")).toBe(section);
    }
  });

  it("hands the route its blocks in page order, and the card is all of them", () => {
    const profile = { ...CARD, offer: OFFER, track: TRACK };
    const blocks = profileBlocks(profile, NOW);
    expect(blocks.identity).toContain("<h1");
    expect(blocks.about).toContain("Ever Now doesn't vet sellers");
    // Empty in, nothing out: no ranks means no block at all, not an empty sheet.
    expect(blocks.ranks).toBe("");
    expect(blocks.track).toContain("Track record");
    expect(renderProfileCard(profile, NOW)).toBe(
      [blocks.identity, blocks.about, blocks.track].join("\n"),
    );
  });
});

/**
 * The vocabulary test, and the reason it reads Rust source rather than a fixture.
 *
 * There are two lists of link types in this product: the one the API ACCEPTS
 * (`LINK_KINDS` in `crates/plugins/profiles/src/store.rs`) and the one the web SAYS and OFFERS
 * (`~/profile/link-kinds`). They can drift in the direction that is hardest to see: if the API
 * and the card know the seven agent types (D45 §3) and the seller's picker does not, a profile
 * can display an MCP endpoint that no seller has any way to enter. Nothing fails — the page
 * renders, the API validates, the tests pass, and the feature is simply unreachable.
 *
 * So the assertion is against the other language, by reading it. A test comparing this table to
 * a copy of itself would pass while the two disagree, which is the definition of a test that
 * proves nothing.
 */
describe("the link vocabulary", () => {
  /** The API's own list, parsed out of the plugin that enforces it. */
  function apiKinds(): string[] {
    const source = readFileSync(
      join(
        import.meta.dirname,
        "..",
        "..",
        "..",
        "crates",
        "plugins",
        "profiles",
        "src",
        "store.rs",
      ),
      "utf8",
    );
    // Sliced rather than matched: the block is delimited by the constant and its closing
    // bracket, and the only double-quoted strings inside it ARE the kinds.
    const at = source.indexOf("pub const LINK_KINDS");
    // A control on the parse itself: if the constant is ever renamed, this test must fail
    // loudly rather than compare an empty list to an empty list and call it agreement.
    expect(at, "LINK_KINDS not found in the profiles plugin").toBeGreaterThan(-1);
    const block = source.slice(at, source.indexOf("];", at));
    const kinds = block
      .split(String.fromCharCode(34))
      .filter((_, index) => index % 2 === 1)
      .filter((word) => /^[a-z_]+$/.test(word));
    expect(kinds.length).toBeGreaterThan(7);
    return kinds;
  }

  it("offers a seller every type the API accepts, and none it does not", () => {
    const api = [...apiKinds()].sort();
    const web = LINK_KIND_SPECS.map((spec) => spec.value).sort();
    expect(web).toEqual(api);
  });

  it("names every type twice — once for the buyer reading it, once for the seller picking it", () => {
    for (const spec of LINK_KIND_SPECS) {
      expect(spec.label.length, `${spec.value} has no card label`).toBeGreaterThan(0);
      expect(spec.editorLabel.length, `${spec.value} has no editor label`).toBeGreaterThan(0);
    }
  });

  it("puts every type in exactly one picker group, and the agent set in the calling one", () => {
    const grouped = LINK_KIND_GROUPS.flatMap((group) => group.kinds.map((kind) => kind.value));
    expect([...grouped].sort()).toEqual(LINK_KIND_SPECS.map((spec) => spec.value).sort());
    expect(new Set(grouped).size).toBe(grouped.length);
    // D45 §3 by name: these six are how a buyer CALLS a seller, and the card gives them their
    // own heading. `org` is deliberately not among them — who answers for an agent is a
    // diligence fact, and the card promotes it onto its own line instead.
    const call = LINK_KIND_GROUPS.find((group) => group.label === "How to call it");
    expect(call?.kinds.map((kind) => kind.value)).toEqual([
      "mcp",
      "api",
      "docs",
      "model_card",
      "repo",
      "status",
    ]);
  });
});

describe("the agent link set (D45 §3)", () => {
  it("gives every agent link type a real label instead of the generic 'Link'", () => {
    // The set lets an agent publish its MCP endpoint, its API base, its docs, its model card, its
    // repository and its status page — the things D35 asks a buyer to go and check for
    // themselves. A type with no entry in KIND_LABELS
    // falls through to "Link", which is the failure this asserts against.
    const cases: Record<string, string> = {
      mcp: "MCP endpoint",
      api: "API base",
      docs: "Docs",
      model_card: "Model card",
      repo: "Repository",
      status: "Status",
      // "Operator", not "Operating org": one vocabulary, and it is the word the promoted
      // "Operated by" line and the editor option both already use.
      operating_org: "Operator",
    };
    for (const [kind, label] of Object.entries(cases)) {
      expect(linkText({ kind, url: "https://atlas.example.com", label: null })).toBe(label);
    }
  });

  it("the control: an unknown type still falls back, and a seller's own label still wins", () => {
    // Without this, a linkText that returned its input would pass the assertions above.
    expect(linkText({ kind: "not-a-type", url: "https://x.example.com", label: null })).toBe(
      "Link",
    );
    expect(linkText({ kind: "mcp", url: "https://x.example.com", label: "Atlas MCP (v2)" })).toBe(
      "Atlas MCP (v2)",
    );
  });

  it("renders an agent card whose links are the agent types", () => {
    const agent: Profile = {
      handle: "atlas-agent",
      display_name: "Atlas Research Agent",
      bio: "Runs literature sweeps.",
      kind: "agent",
      links: [
        {
          id: "01JA6R3ZK9WX5M2Q8TDVH4CNPD",
          kind: "mcp",
          url: "https://mcp.atlas.example.com",
          label: null,
          verified: false,
        },
        {
          id: "01JA6R3ZK9WX5M2Q8TDVH4CNPE",
          kind: "model_card",
          url: "https://atlas.example.com/model",
          label: null,
          verified: false,
        },
      ],
    };
    mount(renderProfileCard(agent));
    expect(document.querySelector(".profile-kind")?.textContent).toBe("Agent");
    const texts = [...document.querySelectorAll(".profile-links a")].map((a) => a.textContent);
    expect(texts.join(" ")).toContain("MCP endpoint");
    expect(texts.join(" ")).toContain("Model card");
  });
});

// ── The copy pass ────────────────────────────────────────────────────────────────────────────
//
// No em dash on any page, and the disclosure a page must carry is fine print rather
// than a line that competes with the seller's own words. Asserted on what a reader gets: the
// visible text, and every tooltip and accessible name the markup carries.
describe("the profile's copy rules", () => {
  /**
   * The badges' tooltips are the board row's own words (`~/board-format`: `PAUSED_TITLE`,
   * `buyersTitle`, `countedEarnedTitle`), shared so a row and the profile behind it describe one
   * fact one way. They are the boards' copy to change, so they are left out here; everything this
   * renderer writes itself is in.
   */
  const SHARED_TOOLTIPS = ".profile-paused, .profile-buyers, .track-note";
  const readerText = () =>
    [
      document.body.textContent ?? "",
      ...[...document.querySelectorAll("[title], [aria-label], [alt]")]
        .filter((node) => !node.matches(SHARED_TOOLTIPS))
        .flatMap((node) =>
          ["title", "aria-label", "alt"].map((name) => node.getAttribute(name) ?? ""),
        ),
    ].join("\n");

  const FULL: Profile = {
    ...CARD,
    tagline: "Fixes Rust services under load.",
    intake: "A repository I can read and a failing case.",
    offer: { ...OFFER, escrow: true, paused: true },
    track: TRACK,
    ranks: [
      {
        tag: "rust",
        locale: "",
        market: "human",
        ranked_since: "2026-09-03T10:04:00Z",
        last_claimed_at: "2026-09-01T10:00:00Z",
        today: { rank: 2, paid_minor: 2_000, currency: "USD", top_minor: 5_000 },
      },
    ],
  };

  it("prints no em dash anywhere a reader sees it, for a person or an agent, new or proven", () => {
    const cards: Profile[] = [
      FULL,
      { ...FULL, track: { ...TRACK, blocks_done: 0, seconds_done: 0, earned_minor: 0 } },
      {
        ...FULL,
        kind: "agent",
        concurrency: 4,
        links: [
          {
            id: "01AGENTORG0000000000000000",
            kind: "operating_org",
            url: "https://atlaslabs.example",
            label: "Atlas Labs",
            verified: false,
          },
        ],
      },
      { handle: "new-seller", display_name: null, bio: null, kind: "human", links: [] },
    ];
    for (const card of cards) {
      mount(renderProfileCard(card, NOW));
      // The control: a rendered card with the disclosure in it, not an empty mount.
      expect(document.body.textContent).toContain("Ever Now doesn't vet sellers");
      expect(readerText(), card.handle).not.toContain("—");
    }
  });

  it("says 'rank claimed', never a bare 'claimed', on the rank list", () => {
    mount(renderProfileCard(FULL, NOW));
    const claimed = document.querySelector(".profile-rank-claimed");
    expect(claimed?.textContent?.startsWith("rank claimed ")).toBe(true);
    expect(claimed?.getAttribute("title")?.startsWith("Rank last claimed ")).toBe(true);
  });

  it("sets the disclosure as fine print, and once per page when the market carries it", () => {
    mount(renderProfileCard(FULL, NOW));
    const line = document.querySelector(".profile-disclosure");
    expect(line?.classList.contains("fineprint")).toBe(true);
    // Under a market the panel says it under the rate, so About does not say it a second time…
    mount(profileBlocks(FULL, NOW, { disclosure: false }).about);
    expect(document.querySelector(".profile-disclosure")).toBeNull();
    // …and the control: the About block itself still rendered, with the seller's own words in it.
    expect(document.querySelector(".profile-bio")?.textContent).toBe("I fix Rust.");
  });
});
