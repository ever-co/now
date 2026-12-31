// SPDX-License-Identifier: Apache-2.0
/**
 * The shell's navigation: which header item is current, what the menus and the app's sidebar list,
 * and where "Sign in" should send a visitor back to. Pure functions of the URL, so both shells
 * render the same answer on the server and on a hydrated client, and on the runtime-free pages,
 * where there is no client at all, and so a unit test can hold the rules without a router.
 *
 * ## Two shells, one table (ruling D128)
 *
 * Ever Now has the two layouts every Ever product has. The SITE shell is the public website: a
 * header with menus, no side column anywhere, a footer in columns. The APP shell is what a
 * signed-in person works in: the sidebar, the Ever SI panel, the page. `isAppRoute` says which
 * pages belong to the app; the session decides the rest (`app.tsx`).
 *
 * What the left column of the public pages used to carry has moved, not gone:
 *
 *  - the pages of a section are in the header's menus (`headerItems`) and, on the page itself, in
 *    a row of tabs (`tabsOf`);
 *  - the sections of a long read are in an "On this page" disclosure (`tocOf`), which is where
 *    ruling 3's table of contents now lives;
 *  - the dashboard's views are in the app's sidebar (`appNav`).
 *
 * ## Sections (Feature 025)
 *
 * The section is a function of the path, never of a stored choice: "every meaningful state has a
 * URL" (pages-and-ia.md, principle 2). Whether a row leaves the document is derived from its href
 * (`isSamePage`), never declared, so a link added later cannot land in the wrong list.
 */

import { DEFAULT_NEXT, safeNext } from "../safe-next";
import { sectionsOf } from "../sections";

export type NavItem = {
  readonly label: string;
  readonly href: string;
  /** Marked `aria-current="page"` wherever the row is drawn. */
  readonly current: boolean;
};

/**
 * One row of a table of contents: a section of the page the reader is already on.
 *
 * There is no `current`. A fragment is not part of the URL the server sees, so position within a
 * page is knowable only in the browser: `public/toc.js` marks it with `aria-current="location"`
 * after load, and with no script there is simply no mark: a list of working links, which is the
 * floor this site is built to (spec 001).
 */
export type TocItem = {
  readonly label: string;
  readonly href: string;
};

/**
 * A page's own links in two lists: what a click does, said by which list it is in.
 *
 * `onThisPage` moves the reader within the document they are reading. `inThisSection` takes them
 * somewhere else. Either may be empty: most pages have exactly one of them.
 */
export type Rail = {
  readonly onThisPage: readonly TocItem[];
  readonly inThisSection: readonly NavItem[];
};

/**
 * The parts of the site. `none` is `/login`: a door with a single field, reached mid-flow, where
 * links beside it would offer a visitor ways to leave the thing they came to finish.
 */
export type Section =
  | "buy"
  | "sell"
  | "pricing"
  | "docs"
  | "legal"
  | "manifesto"
  | "start"
  | "account"
  | "none";

/** Strips one trailing slash so `/tags/` and `/tags` are the same page, as the router treats them. */
function normalise(pathname: string): string {
  return pathname.length > 1 && pathname.endsWith("/") ? pathname.slice(0, -1) : pathname;
}

/**
 * The eight pages that are one long read each.
 *
 * This was `NO_SIDEBAR` — the set of paths whose section was "none" — until ruling 3
 * reversed that rule. The membership is unchanged and the name now says what these
 * paths have in common rather than what sets them apart: they are the pages a reader
 * scrolls through, which is exactly the property that earns a table of contents.
 *
 * The six legal drafts are listed here AND in `LEGAL_PAGES` below, which is not duplication: this
 * set answers "is this a long read", that list answers "what else is in this document set", and
 * `/manifesto` and `/start` belong to the first and not the second.
 *
 * It is EXPORTED so the ruling can be tested against the list rather than against a copy of it:
 * `nav.test.ts` walks these eight paths and requires each to list its sections. A ninth long read added
 * here is held to the same bar the day it is added, which a hand-written list of eight in the test
 * file would not do.
 */
export const LONG_READS: readonly string[] = [
  "/manifesto",
  "/start",
  "/tos",
  "/aup",
  "/refunds",
  "/privacy",
  "/cookies",
  "/dpa",
  "/subprocessors",
  "/security",
];

/**
 * The eight legal drafts, in the footer's order — one document set, and so one section.
 *
 * `/aup` and `/refunds` sit directly after `/tos` because they are the two documents the Terms
 * delegate to: conduct, and money coming back. The four data documents follow, and security last.
 */
const LEGAL_PAGES = [
  "/tos",
  "/aup",
  "/refunds",
  "/privacy",
  "/cookies",
  "/dpa",
  "/subprocessors",
  "/security",
];

/**
 * Which section a URL belongs to.
 *
 * Boards, tags, the archive, profiles and stats are the buyer's market — that is what a visitor
 * who chose Buy is looking at, and the front page belongs there too. Everything under `/sell` is
 * the seller's. `/docs*` and `/about` are the two doors for someone new. The dashboard is the
 * account. Unknown top-level paths are profiles (the root namespace), so they fall to Buy.
 *
 * `/login` is in no section: see {@link Section}.
 */
export function sectionOf(pathname: string): Section {
  const path = normalise(pathname);
  if (path === "/sell" || path.startsWith("/sell/")) return "sell";
  if (path === "/pricing") return "pricing";
  if (path === "/login" || path.startsWith("/login/")) return "none";
  if (path === "/manifesto") return "manifesto";
  if (path === "/start") return "start";
  if (LEGAL_PAGES.includes(path)) return "legal";
  if (path === "/dashboard" || path.startsWith("/dashboard/")) return "account";
  if (path === "/about" || path === "/docs" || path.startsWith("/docs/")) return "docs";
  return "buy";
}

/** What an address of `/` may carry that names a board: its market, span, order, pages and filters. */
export const BOARD_KEYS: readonly string[] = [
  "market",
  "scope",
  "sort",
  "hp",
  "ap",
  "tp",
  "billing",
  "operated_by",
  "rate",
  "run",
  "starts",
];

/**
 * Whether this page opens with the prompt (D128): the home page, and the selling page.
 *
 * `/` alone is the home page. `/today` is the board on its own, and so is `/` with a board's own keys
 * in the address: somebody who picked a market or an ordering is reading the board, not arriving. Any
 * other key (a campaign's, say) leaves it the home page.
 */
export function hasPrompt(pathname: string, search: string): boolean {
  const path = normalise(pathname);
  if (path === "/sell") return true;
  const query = new URLSearchParams(search);
  return path === "/" && !BOARD_KEYS.some((key) => query.has(key));
}

/**
 * Whether a signed-in person reads this page inside the app, beside its sidebar and Ever SI.
 *
 * The app is the market itself (the list of everyone for hire, boards, tags, the archive, sellers' pages, search) and the
 * dashboard. The reading pages (pricing, selling, the docs, the manifesto, the legal documents,
 * the two sign-in doors) stay on the website for everybody: they are written to be read at a
 * page's width, and an account changes nothing on them.
 *
 * The payment pages stay on the website shell too, and that one is deliberate rather than tidy: a
 * card form keeps nothing beside it that is not about the payment.
 */
export function isAppRoute(pathname: string): boolean {
  const path = normalise(pathname);
  if (path === "/claim" || path === "/activate" || path.startsWith("/pay/")) return false;
  const section = sectionOf(path);
  return section === "buy" || section === "account";
}

export type HeaderItem = {
  readonly label: string;
  readonly href: string;
  /** Marked `aria-current="page"` in the header. */
  readonly current: boolean;
  /** The pages of this part of the site, in the item's menu. Empty where the page is all there is. */
  readonly menu: readonly NavItem[];
};

/**
 * The website header's destinations, in order. Buy is today's live board, and it is current for the
 * whole buyer section, because that is the section the visitor is in, not the one link they clicked.
 * On the home page nothing is current: nobody has chosen anything yet.
 *
 * Ruling (4): **a label leads where it says.** "Buy" does not point at `/?scope=all` (the all-time
 * board): today's board IS the buyer's door, and "All-time" keeps its own name in the menu.
 */
export function headerItems(pathname: string, search = ""): HeaderItem[] {
  const section = sectionOf(pathname);
  const path = normalise(pathname);
  const home = path === "/" && hasPrompt(pathname, search);
  const where = whereOf(home ? "" : pathname, home ? "" : search);
  const menu = (rules: readonly Rule[]) => rules.map((rule) => itemOf(rule, where));
  return [
    { label: "Buy", href: "/today", current: section === "buy" && !home, menu: menu(BUY) },
    { label: "Sell", href: "/sell", current: section === "sell", menu: menu(SELL) },
    { label: "Pricing", href: "/pricing", current: section === "pricing", menu: [] },
    { label: "Docs", href: "/docs", current: section === "docs", menu: menu(DOCS) },
    { label: "Manifesto", href: "/manifesto", current: path === "/manifesto", menu: [] },
  ];
}

/**
 * Where the reader is, as everything a rule may ask about: the path, and the three query keys that
 * name a state of a page rather than a page.
 *
 * An object rather than three positional arguments because it stopped being three. `/start`'s
 * three cards are `?as=buyer|seller|signin` — the page's own design principle is that "every state
 * is linkable" — and a fourth positional parameter is the point at which a reader of
 * `is: (p, s, v, a) => …` has to come back here to find out which letter is which.
 */
type Where = {
  /** The pathname, with any trailing slash already stripped. */
  readonly path: string;
  /** The front page's `?scope=` — today's board or the all-time one. */
  readonly scope: string;
  /** The dashboard's `?view=` — its nine items all live at the same path. */
  readonly view: string;
  /** `/start`'s `?as=` — which of the three cards is expanded. */
  readonly as: string;
};

type Rule = {
  readonly label: string;
  readonly href: string;
  /** Whether this item is the page — or the state of the page — being read. */
  readonly is: (where: Where) => boolean;
};

const never = () => false;

/**
 * The buyer's pages: today's board, the all-time one, the archive, the tag index, the market's
 * figures.
 *
 * "Daily" stays even though the front page is itself the daily board: the archive is the only
 * page that answers "what did this look like yesterday", and the e2e suite pins the link.
 */
const BUY: readonly Rule[] = [
  { label: "Hire", href: "/hire", is: (w) => w.path === "/hire" },
  {
    label: "Today",
    href: "/today",
    is: (w) => (w.path === "/" || w.path === "/today") && w.scope !== "all",
  },
  {
    label: "All-time",
    href: "/?scope=all",
    is: (w) => (w.path === "/" || w.path === "/today") && w.scope === "all",
  },
  {
    label: "Daily",
    href: "/daily",
    is: (w) => w.path === "/daily" || w.path.startsWith("/daily/"),
  },
  { label: "Tags", href: "/tags", is: (w) => w.path === "/tags" || w.path.startsWith("/tag/") },
  { label: "Stats", href: "/stats", is: (w) => w.path === "/stats" },
];

/**
 * The seller's pages. Fragment links point into `/sell`'s sections; a fragment is not part of
 * the path the server sees, so only the page itself can be current. "Start a new tag" lives HERE
 * and on `/sell`, never among the buyer's views.
 */
const SELL: readonly Rule[] = [
  { label: "How selling works", href: "/sell", is: (w) => w.path === "/sell" },
  { label: "Claim your rank", href: "/sell#claim", is: never },
  { label: "Start a new tag", href: "/sell#new-tag", is: never },
  { label: "Tags for sellers", href: "/sell/tags", is: (w) => w.path === "/sell/tags" },
  { label: "Pricing for sellers", href: "/pricing#selling", is: never },
];

/** The pricing page's own sections. */
const PRICING: readonly Rule[] = [
  { label: "Buying", href: "/pricing#buying", is: never },
  { label: "Selling", href: "/pricing#selling", is: never },
  { label: "Ranking", href: "/pricing#ranking", is: never },
  { label: "The minimum", href: "/pricing#minimum", is: never },
  { label: "Questions", href: "/pricing#faq", is: never },
];

/**
 * The six legal drafts, as each other's siblings (ruling 3).
 *
 * The labels are the footer's, exactly — "Terms", not "Terms of Service" — so a reader who clicked
 * "DPA" at the bottom of one page finds the word they clicked in the tabs of the next.
 * Tabs that renamed them would be a second vocabulary for the same six documents.
 *
 * These are the only long reads with siblings worth listing, and it is what makes the zoning pay
 * for itself here: the tabs cross documents, while "On this page" moves within one, and they are
 * told apart by where they stand rather than by trying a link.
 */
const LEGAL: readonly Rule[] = [
  { label: "Terms", href: "/tos", is: (w) => w.path === "/tos" },
  { label: "Acceptable use", href: "/aup", is: (w) => w.path === "/aup" },
  { label: "Refunds", href: "/refunds", is: (w) => w.path === "/refunds" },
  { label: "Privacy", href: "/privacy", is: (w) => w.path === "/privacy" },
  { label: "Cookies", href: "/cookies", is: (w) => w.path === "/cookies" },
  { label: "DPA", href: "/dpa", is: (w) => w.path === "/dpa" },
  { label: "Sub-processors", href: "/subprocessors", is: (w) => w.path === "/subprocessors" },
  { label: "Security", href: "/security", is: (w) => w.path === "/security" },
];

/**
 * The manifesto has no siblings, and none are invented for it.
 *
 * Its list is its seven tenets and nothing else: `rail()` reads those from the registry, so this
 * list is empty on purpose rather than by omission. Padding it with "About" or "Docs" would put
 * links to another section under a heading that says "In this section", which is the exact lie the
 * zoning exists to stop.
 */
const MANIFESTO: readonly Rule[] = [];

/**
 * `/start`'s three cards, as the three URLs they already are.
 *
 * The page's own principle is that "every state is linkable" (`routes/start.tsx`): the choice is
 * `?as=buyer|seller|signin`, it survives a refused sign-in, and it works with no script. So this
 * list is the page's real state switcher rather than a list of fragments — a click OPENS the card
 * it names, where a `#buy` fragment would only scroll to a card still closed.
 *
 * That is also why these land in "In this section" rather than under a table of contents: they are
 * navigations, and the group a row sits in is the promise about what clicking it does.
 */
const START: readonly Rule[] = [
  { label: "Buy time", href: "/start?as=buyer", is: (w) => w.as === "buyer" },
  { label: "Sell time", href: "/start?as=seller", is: (w) => w.as === "seller" },
  { label: "Sign in", href: "/start?as=signin", is: (w) => w.as === "signin" },
];

const DOCS: readonly Rule[] = [
  { label: "How it works", href: "/docs/how-it-works", is: (w) => w.path === "/docs/how-it-works" },
  { label: "Docs", href: "/docs", is: (w) => w.path === "/docs" },
  { label: "API", href: "/docs/api", is: (w) => w.path === "/docs/api" },
  { label: "MCP", href: "/docs/mcp", is: (w) => w.path === "/docs/mcp" },
  { label: "About", href: "/about", is: (w) => w.path === "/about" },
];

/**
 * One dashboard view as a sidebar rule. The path guard is not decoration: `/dashboard/settings`
 * carries no `?view=`, so an Overview rule keyed on the query alone would light up there too and
 * put two current items in one sidebar.
 */
function dashView(label: string, key: string): Rule {
  return {
    label,
    href: key === "overview" ? "/dashboard" : `/dashboard?view=${key}`,
    is: (w) => w.path === "/dashboard" && (w.view === key || (key === "overview" && w.view === "")),
  };
}

/**
 * Signed in and on the dashboard: the dashboard's OWN views.
 *
 * The dashboard's sections ARE this sidebar, and the page renders one of them at a time: the
 * blocks work better as separate mini-pages, linked from the sidebar for quick navigation inside
 * the dashboard, than as one long scrolling page under a row of fragment links.
 *
 * Each href carries `?view=`, which the route resolves server-side (`resolveView`) — a fragment
 * would not survive the trip, because the server never sees one. `current` is therefore a function
 * of the query, which is why the rules above read `view` rather than the path: all nine live at
 * the same `/dashboard`.
 *
 * Settings is the exception and keeps its own path: it is a different KIND of surface — the
 * dashboard shows what is happening, settings governs what happens next — and it is a real page
 * at `/dashboard/settings`.
 *
 * The seller views (sell, tags, profile, sales, wallet) are listed for every signed-in account,
 * including one with no handle yet. That is deliberate, and it is the one place this list cannot
 * follow the dashboard's own "list only what exists" rule: `navItems` is a pure function of the
 * URL and the shell has no overview payload to ask. The route closes the gap honestly — a seller
 * view on a handle-less account renders a panel saying a handle comes first, and links to the
 * claim form, rather than showing a blank canvas or bouncing silently back to the overview.
 */
const ACCOUNT: readonly Rule[] = [
  dashView("Overview", "overview"),
  dashView("Sell", "sell"),
  dashView("Boards", "tags"),
  dashView("Profile", "profile"),
  dashView("Sales", "sales"),
  dashView("Wallet", "wallet"),
  dashView("Purchases", "purchases"),
  dashView("Bids", "bids"),
  dashView("Developers", "developers"),
  // The seller workspace console (spec 034 FR-048): its own path, like Settings — it governs many
  // seller accounts at once rather than showing one view of this one.
  {
    label: "Workspace",
    href: "/dashboard/workspace",
    is: (w) => w.path === "/dashboard/workspace",
  },
  { label: "Settings", href: "/dashboard/settings", is: (w) => w.path === "/dashboard/settings" },
  // How Ever Now looks to this person (theme, where the app launcher sits): theirs, not their
  // listing's, so it is a page of its own beside Settings.
  {
    label: "Preferences",
    href: "/dashboard/preferences",
    is: (w) => w.path === "/dashboard/preferences",
  },
];

const SECTIONS: Record<Section, readonly Rule[]> = {
  buy: BUY,
  sell: SELL,
  pricing: PRICING,
  docs: DOCS,
  legal: LEGAL,
  manifesto: MANIFESTO,
  start: START,
  account: ACCOUNT,
  none: [],
};

/** Everything a rule may ask about this URL, parsed once. */
function whereOf(pathname: string, search: string): Where {
  const query = new URLSearchParams(search);
  return {
    path: normalise(pathname),
    scope: query.get("scope") ?? "",
    view: query.get("view") ?? "",
    as: query.get("as") ?? "",
  };
}

/** One rule as a row, for the place being read. */
function itemOf(rule: Rule, where: Where): NavItem {
  return { label: rule.label, href: rule.href, current: rule.is(where) };
}

/**
 * The section's links for this URL, with exactly one, or none, marked current: every rule of the
 * section, in declaration order. `rail()` is this list split in two.
 */
export function navItems(pathname: string, search: string): NavItem[] {
  const where = whereOf(pathname, search);
  return SECTIONS[sectionOf(pathname)].map((rule) => itemOf(rule, where));
}

/**
 * Whether following this href keeps the reader on the page they are reading.
 *
 * True for a bare `#fragment` and for `"/tos#disputes"` READ FROM `/tos` — the same address
 * written two ways — and false for `/pricing#selling` read from `/sell`, which is a different
 * document however much it looks like the row above it. A link with no `#` at all is a navigation
 * even when it points at the same path: `/start?as=buyer` re-renders the page, which is exactly
 * what "In this section" promises and what "On this page" would not.
 */
function isSamePage(href: string, path: string): boolean {
  const hash = href.indexOf("#");
  if (hash < 0) return false;
  const before = href.slice(0, hash);
  return before === "" || normalise(before) === path;
}

/**
 * A page's links, in two lists: the sections of THIS page, then the pages of this section.
 *
 * `onThisPage` prefers `~/sections` — the registry whose ids are proven against the
 * rendered headings by `sections.ssr.test.tsx` — and falls back to the section's own fragment
 * rules for a page the registry does not carry (`/sell`, whose two doors are `#claim` and
 * `#new-tag` on `<section>` elements rather than on headings). It is never both: `/pricing`'s four
 * rules and its four registry entries are the same four sections, and listing them twice would put
 * the page's table of contents twice.
 *
 * `inThisSection` is everything the registry did not claim and that leaves the document — so a
 * fragment rule pointing into ANOTHER page ("Pricing for sellers" → `/pricing#selling`) sits here,
 * with the pages, which is where it belongs: clicking it is a navigation.
 */
export function rail(pathname: string, search: string): Rail {
  const path = normalise(pathname);
  const items = navItems(pathname, search);
  const fromRegistry = sectionsOf(path).map((section) => ({
    label: section.label,
    href: `#${section.id}`,
  }));
  const fragments = items.filter((item) => isSamePage(item.href, path));
  return {
    onThisPage:
      fromRegistry.length > 0
        ? fromRegistry
        : fragments.map((item) => ({ label: item.label, href: item.href })),
    inThisSection: items.filter((item) => !isSamePage(item.href, path)),
  };
}

/**
 * The pages of this section as a row of tabs on the page itself: the buyer's pages, the seller's,
 * the docs, the legal documents. Only rows that leave the document, and only where there are at least
 * two of them, because one tab is a heading.
 *
 * A page that opens with the prompt has none: it asks one question, and the header's menus hold the
 * rest until somebody chooses.
 *
 * `/start` is left out: its three cards ARE its switcher, on the page, and a row of tabs above
 * them would be the same three choices twice.
 */
export function tabsOf(pathname: string, search: string): readonly NavItem[] {
  const section = sectionOf(pathname);
  if (section === "start" || section === "account" || section === "none") return [];
  if (hasPrompt(pathname, search)) return [];
  // A seller's own page and the payment pages are not one of the boards' views.
  const items = rail(pathname, search).inThisSection;
  if (section === "buy" && !items.some((item) => item.current)) return [];
  return items.length > 1 ? items : [];
}

/**
 * The page's own sections, for the "On this page" disclosure (ruling 3): on the documents people
 * come back to for one clause or one endpoint. The selling, pricing, about and start pages are
 * read top to bottom and say so by their headings; a table of contents over them is furniture.
 */
export function tocOf(pathname: string): readonly TocItem[] {
  const section = sectionOf(pathname);
  if (section !== "legal" && section !== "docs" && section !== "manifesto") return [];
  if (normalise(pathname) === "/about") return [];
  const { onThisPage } = rail(pathname, "");
  return onThisPage.length > 2 ? onThisPage : [];
}

/**
 * Whether this page has a table of contents, and so whether it is worth sending the reader
 * `public/toc.js`, the ~0.6 KB that marks which section they are currently inside. The same
 * function that draws the list, so a page cannot have the script and no list, or the reverse.
 */
export function hasToc(pathname: string): boolean {
  return tocOf(pathname).length > 0;
}

/** The icons the app's sidebar draws (`~/shell/icons`). */
export type AppIcon =
  | "hire"
  | "today"
  | "all-time"
  | "daily"
  | "tags"
  | "stats"
  | "overview"
  | "sell"
  | "boards"
  | "profile"
  | "sales"
  | "wallet"
  | "purchases"
  | "bids"
  | "developers"
  | "workspace"
  | "settings"
  | "preferences";

export type AppNavItem = NavItem & {
  readonly icon: AppIcon;
  /**
   * Whether the link must be a full page load. The market's pages ship no framework runtime and
   * are driven by their own plain scripts, which a client-side navigation out of the hydrated
   * dashboard would never run: the board would arrive and its numbers would stand still.
   */
  readonly reload: boolean;
};

/** A group of sidebar rows. The first one, the way home, has no title. */
export type AppNavGroup = { readonly title: string; readonly items: readonly AppNavItem[] };

const APP_ICONS: Record<string, AppIcon> = {
  Hire: "hire",
  Today: "today",
  "All-time": "all-time",
  Daily: "daily",
  Tags: "tags",
  Stats: "stats",
  Overview: "overview",
  Sell: "sell",
  Boards: "boards",
  Profile: "profile",
  Sales: "sales",
  Wallet: "wallet",
  Purchases: "purchases",
  Bids: "bids",
  Developers: "developers",
  Workspace: "workspace",
  Settings: "settings",
  Preferences: "preferences",
};

/**
 * The app's sidebar: the market, then what the account does as a buyer, as a seller and for
 * itself. The groups are the dashboard's views in the order they had; nothing was dropped.
 */
export function appNav(pathname: string, search: string): readonly AppNavGroup[] {
  const where = whereOf(pathname, search);
  const row = (rule: Rule): AppNavItem => ({
    ...itemOf(rule, where),
    icon: APP_ICONS[rule.label] ?? "overview",
    reload: !rule.href.startsWith("/dashboard"),
  });
  const account = (...labels: string[]) =>
    ACCOUNT.filter((rule) => labels.includes(rule.label)).map(row);
  return [
    { title: "", items: account("Overview") },
    { title: "Market", items: BUY.map(row) },
    { title: "Buying", items: account("Purchases", "Bids") },
    { title: "Selling", items: account("Sell", "Boards", "Profile", "Sales", "Wallet") },
    { title: "Account", items: account("Developers", "Workspace", "Settings", "Preferences") },
  ];
}

/** What the app's top bar calls this page: the sidebar row it is, or what kind of page it is. */
export function appTitle(pathname: string, search: string): string {
  const path = normalise(pathname);
  for (const group of appNav(pathname, search)) {
    const here = group.items.find((item) => item.current);
    // A tag's own board sits under "Tags" and a past day's under "Daily"; both are named as that.
    if (here) return here.label;
  }
  if (path === "/search") return "Search";
  if (path === "/dashboard/payouts") return "Payouts";
  if (path.startsWith("/dashboard")) return "Dashboard";
  if (path.startsWith("/receipts/")) return "Receipt";
  if (path.startsWith("/@")) return path.slice(1).split("/")[0] ?? "Market";
  return "Market";
}

/**
 * Sign in and come BACK. The destination goes through the same allowlist the login flow will
 * consume (`safeNext`), so the shell can never mint a link the login page then refuses — and
 * `/login` itself is excluded, since bouncing a visitor back to the door they just came through
 * is a loop, not a return.
 */
export function signInHref(pathname: string, search: string): string {
  if (pathname.startsWith("/login")) return "/login";
  const next = safeNext(`${pathname}${search}`);
  return next === DEFAULT_NEXT ? "/login" : `/login?next=${encodeURIComponent(next)}`;
}

/**
 * The letter in the avatar: the first letter of the address, upper-cased. Profiles carry no
 * picture yet, and a letter on a disc is the honest placeholder — it is derived, never invented.
 * A blank or unreadable address gets a neutral glyph rather than "undefined".
 */
export function initialOf(email: string): string {
  const first = email.trim().charAt(0);
  return /[a-z0-9]/i.test(first) ? first.toUpperCase() : "·";
}
