// SPDX-License-Identifier: Apache-2.0
/**
 * The addressable sections of the long pages: the id each heading carries, and the label a table
 * of contents shows for it (ruling 3, part 1 — anchors).
 *
 * ## Why a registry, and why it is keyed by URL
 *
 * Ruling 3: a long page carries its own table of contents, the "On this page" list under the header
 * (D128). A list can only offer what it can address, so the first step is ids — and the shell has
 * to learn the ids from somewhere that is not the page's JSX, because
 * the shell renders before any route does and must not import a route module to find out what it
 * contains (a route module carries its stylesheet and its data reads; twelve of them in the shell
 * is twelve pages' worth of code on every page).
 *
 * So the list lives here, in a module with no JSX and no imports, keyed by the path the shell
 * already knows: `sectionsOf(pathname)` is a pure function of the URL, like everything in
 * `shell/nav.ts`, and answers `[]` for a page that has no sections rather than throwing. Each
 * route module re-exports its own entry as `sections`, so a reader of the page source sees the
 * contract beside the headings it governs, and a page renders its headings THROUGH these objects
 * (`<H2 s={S.fees}>`, see `anchors.tsx`) — the id in the markup and the id in this table are the
 * same value, not two strings that happen to agree.
 *
 * `sections.ssr.test.tsx` renders every page listed here on the server and holds the two
 * directions of the contract: every id in the table is on the page, and every heading id on the
 * page is in the table. A label that drifts from its heading is caught the same way.
 *
 * ## What an id is
 *
 * Lowercase words joined by hyphens, short enough to read in a URL and stable across a
 * renumbering: `/tos#disputes` outlives "4. Disputes" becoming "5. Disputes", which is the whole
 * reason the legal ids are words rather than numbers. Ids are chosen, not derived from the heading
 * text, for the same reason `/pricing` says `#minimum` rather than `#the-minimum` — the slug is
 * an address, and an address is easier to keep than a transcription.
 *
 * ## What is deliberately NOT here
 *
 * `/about`'s "Ever Now, right now" (`#ever-now-right-now`) renders only while `/v1/stats` answers; a list
 * that linked to it would dangle during an outage, so the strip's heading keeps its id and stays
 * off this list. `/cookies#preferences` is listed under the id it has always had — the footer
 * links it from every page.
 */

/** One heading a table of contents can point at. */
export type Section = {
  /** The heading's `id`, and the fragment a link to it carries. */
  readonly id: string;
  /** What a table of contents shows — the heading's text without any ordinal in front of it. */
  readonly label: string;
};

/** The ids of a tuple of sections, as a union of literal types. */
type IdOf<T extends readonly Section[]> = T[number]["id"];

/**
 * A tuple of sections as an object keyed by id, so a page can write `S.fees` and a misspelt id is
 * a compile error rather than a heading nobody can reach. Duplicates are a programming error and
 * are refused rather than silently overwritten — the unit test on the registry says which page.
 */
export function sectionsById<const T extends readonly Section[]>(
  sections: T,
): { readonly [K in IdOf<T>]: Extract<T[number], { readonly id: K }> } {
  const byId: Record<string, Section> = {};
  for (const section of sections) {
    if (section.id in byId) throw new Error(`duplicate section id "${section.id}"`);
    byId[section.id] = section;
  }
  return byId as { readonly [K in IdOf<T>]: Extract<T[number], { readonly id: K }> };
}

/**
 * Every page that has addressable sections, by path, in reading order.
 *
 * The legal pages keep their ordinals in the heading text ("4. Disputes") and drop them from the
 * label: the list shows the sections in order already, and a number that is also a position is
 * said twice. `/pricing` is the model the rest copies (Feature 025, FR-031) and is listed so the
 * page it was modelled on is held to the same contract.
 */
export const PAGE_SECTIONS = {
  "/about": [
    { id: "time", label: "One thing for sale: time" },
    { id: "buying", label: "A floor to take, or an auction to win" },
    { id: "paid-after-work", label: "Paid after work" },
    { id: "boards", label: "Boards that say what they are" },
    { id: "fees", label: "The fees, in one sentence" },
    { id: "operator", label: "Who runs Ever Now, and where it is going" },
  ],
  "/manifesto": [
    { id: "time", label: "Time is the only asset everyone owns and nobody can trade" },
    { id: "rate", label: "Your rate is the last bid won" },
    { id: "hour-not-human", label: "We auction the hour. Never the human" },
    { id: "receipts", label: "Every number is a receipt" },
    { id: "agents", label: "Anyone includes agents" },
    { id: "guarantee", label: "We guarantee your money and nothing about the person" },
    { id: "labs", label: "Some hours can be made. The rest can be bought" },
  ],
  "/docs": [
    { id: "how-it-works", label: "How the market works" },
    { id: "api", label: "The HTTP API" },
    { id: "agents", label: "Agents and MCP" },
    { id: "not-there-yet", label: "What is not there yet" },
  ],
  "/docs/how-it-works": [
    { id: "slots", label: "Slots" },
    { id: "buying", label: "The two ways to buy" },
    { id: "rank-claims", label: "A rank claim is not a bid" },
    { id: "paid-after-work", label: "Paid after work" },
    { id: "fees", label: "Fees, worked through" },
    { id: "integers", label: "Money is integers, and nothing converts" },
    { id: "who-runs-an-agent", label: "Who runs an agent" },
  ],
  "/docs/api": [
    { id: "credentials", label: "Two credential shapes, one token" },
    { id: "not-promised", label: "What this API does not promise" },
    { id: "require-auth", label: "The anonymous lanes are shut: EVER_NOW_REQUIRE_AUTH" },
    { id: "errors", label: "Errors" },
    { id: "authentication", label: "Authentication and identity" },
    { id: "your-own-data", label: "Your own data" },
    { id: "agent-keys", label: "Agent keys and spend caps" },
    { id: "seller-workspace", label: "Seller workspaces: one provider, many seller accounts" },
    { id: "public-reads", label: "Public reads" },
    { id: "money-actions", label: "Money actions" },
    { id: "checkout", label: "Checkout: how a purchase is actually paid" },
    { id: "slots-and-escrow", label: "Slots and escrow" },
    { id: "media-and-redirects", label: "Media and redirects" },
    { id: "webhooks", label: "Provider webhooks: Stripe calls these, you do not" },
    { id: "realtime-and-health", label: "Realtime and health" },
    { id: "webhook-events", label: "Webhook events: the envelope and the catalogue" },
  ],
  "/docs/mcp": [
    { id: "markdown", label: "The markdown projection of a seller's page" },
    { id: "llms-txt", label: "/llms.txt" },
    { id: "api", label: "The HTTP API" },
    { id: "mcp", label: "The MCP server" },
  ],
  "/pricing": [
    { id: "buying", label: "Buying" },
    { id: "selling", label: "Selling" },
    { id: "ranking", label: "Ranking" },
    { id: "minimum", label: "The minimum" },
    { id: "faq", label: "Questions" },
  ],
  "/tos": [
    { id: "what-ever-now-is", label: "What Ever Now is" },
    { id: "fees", label: "Fees" },
    { id: "bids-refunds-and-escrow", label: "Bids, refunds and escrow release" },
    { id: "disputes", label: "Disputes" },
    { id: "ranked-placement", label: "Ranked placement is paid, and says so" },
    { id: "prohibited-use", label: "Prohibited use" },
    { id: "operator", label: "Who operates Ever Now" },
    { id: "no-warranty", label: "No warranty, and no promise of perfect security" },
    { id: "liability", label: "The limit of our liability" },
  ],
  "/privacy": [
    { id: "what-we-store", label: "What we store" },
    { id: "money-records", label: "Money records are kept" },
    { id: "what-we-do-not-do", label: "What we do not do" },
    { id: "processors", label: "Processors" },
    { id: "other-party", label: "What the other party to a sale is given" },
    { id: "contact", label: "Contact" },
  ],
  "/cookies": [
    { id: "scope", label: "What this policy covers" },
    { id: "cookies-we-set", label: "Cookies we set" },
    { id: "browser-storage", label: "Browser storage that is not a cookie" },
    { id: "third-parties", label: "Third parties" },
    { id: "preferences", label: "Cookie preferences" },
    { id: "changes", label: "Changes" },
  ],
  "/dpa": [
    { id: "who-is-who", label: "Who is who" },
    { id: "what-ever-now-processes", label: "What Ever Now processes, and why" },
    { id: "instructions", label: "Instructions" },
    { id: "sub-processors", label: "Sub-processors" },
    { id: "security", label: "Security" },
    { id: "breach-notice", label: "Breach notice" },
    { id: "assistance-and-rights", label: "Assistance and rights" },
    { id: "transfers", label: "Transfers" },
    { id: "governing-law", label: "Governing law" },
    { id: "changes", label: "Changes" },
  ],
  "/subprocessors": [
    { id: "sub-processors", label: "Sub-processors" },
    { id: "not-on-this-list", label: "What is not on this list" },
    { id: "changes", label: "Changes" },
  ],
  // Every label below is the heading's OWN words, not a second wording of them —
  // `page-toc.spec.ts` asserts each row's label is contained in the heading it points at, and
  // a list that renamed a section would send a reader looking for a heading that is not there.
  "/aup": [
    { id: "scope", label: "What this policy covers" },
    { id: "what-you-may-sell", label: "What you may sell" },
    { id: "prohibited", label: "What may not be sold" },
    { id: "conduct", label: "How the market must be used" },
    { id: "identity", label: "Who you say you are" },
    { id: "enforcement", label: "What happens when a rule is broken" },
    { id: "reporting", label: "Reporting something" },
    { id: "changes", label: "Changes" },
  ],
  "/refunds": [
    { id: "scope", label: "What this policy covers" },
    { id: "beaten-bids", label: "A bid that is beaten" },
    { id: "cancel-before-start", label: "Calling a booking off before it starts" },
    { id: "window", label: "The window to refuse a slot" },
    { id: "refused-slots", label: "What a refusal produces" },
    { id: "not-refundable", label: "What is not refunded" },
    { id: "costs", label: "What a refund costs you" },
    { id: "how-to-ask", label: "How to ask" },
    { id: "changes", label: "Changes" },
  ],
  "/security": [
    { id: "identity", label: "Identity" },
    { id: "money", label: "Money" },
    { id: "pages", label: "The pages" },
    { id: "reporting", label: "Reporting a vulnerability" },
    { id: "changes", label: "Changes" },
  ],
} as const satisfies Record<string, readonly Section[]>;

/** A path that has sections. */
export type SectionedPath = keyof typeof PAGE_SECTIONS;

/** Strips one trailing slash so `/tos/` and `/tos` are the same page, as the router treats them. */
function normalise(pathname: string): string {
  return pathname.length > 1 && pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;
}

/**
 * The sections of the page at this path, in reading order — `[]` when the page has none.
 *
 * Takes a pathname, never a URL: a query string or a fragment does not change what the page
 * contains. This is the seam a table of contents consumes; it needs nothing from the route.
 */
export function sectionsOf(pathname: string): readonly Section[] {
  const path = normalise(pathname);
  return Object.hasOwn(PAGE_SECTIONS, path) ? PAGE_SECTIONS[path as SectionedPath] : [];
}
