// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import { PAGE_SECTIONS, sectionsOf } from "../sections";
import {
  appNav,
  appTitle,
  hasPrompt,
  hasToc,
  headerItems,
  initialOf,
  isAppRoute,
  LONG_READS,
  navItems,
  rail,
  sectionOf,
  signInHref,
  tabsOf,
  tocOf,
} from "./nav";

const labels = (pathname: string, search = "") =>
  navItems(pathname, search).map((item) => item.label);
const current = (pathname: string, search = "") =>
  navItems(pathname, search)
    .filter((item) => item.current)
    .map((item) => item.label);
const toc = (pathname: string) => rail(pathname, "").onThisPage.map((item) => item.label);
const pages = (pathname: string, search = "") =>
  rail(pathname, search).inThisSection.map((item) => item.label);

describe("sectionOf", () => {
  it("puts the boards, the archive, the tags, profiles and stats in the buyer's market", () => {
    for (const path of [
      "/",
      "/hire",
      "/today",
      "/daily",
      "/daily/2026-08-30",
      "/tags",
      "/tag/rust",
      "/maria",
      "/stats",
    ]) {
      expect(sectionOf(path), path).toBe("buy");
    }
  });

  it("puts everything under /sell in the seller's section", () => {
    expect(sectionOf("/sell")).toBe("sell");
    expect(sectionOf("/sell/")).toBe("sell");
    expect(sectionOf("/sell/tags")).toBe("sell");
    // A seller called "sellers" would be a profile, not the section (the name is not reserved).
    expect(sectionOf("/sellers")).toBe("buy");
  });

  it("gives the pricing page, the docs and the dashboard their own sections", () => {
    expect(sectionOf("/pricing")).toBe("pricing");
    expect(sectionOf("/docs")).toBe("docs");
    expect(sectionOf("/docs/api")).toBe("docs");
    expect(sectionOf("/about")).toBe("docs");
    expect(sectionOf("/dashboard")).toBe("account");
    expect(sectionOf("/dashboard/settings")).toBe("account");
  });

  /**
   * Ruling 3: on long pages the sidebar works as a glossary for quick navigation inside the
   * page, scrolling to the relevant block. So the paths that were `NO_SIDEBAR` now have
   * sections of their own — the legal
   * drafts share one, because they are one document set. `/aup` and `/refunds` are in it
   * and are held to the same bar by being in this list rather than beside it.
   */
  it("gives the legal drafts one section, and the manifesto and the wizard their own", () => {
    for (const path of [
      "/tos",
      "/aup",
      "/refunds",
      "/privacy",
      "/cookies",
      "/dpa",
      "/subprocessors",
      "/security",
    ]) {
      expect(sectionOf(path), path).toBe("legal");
    }
    expect(sectionOf("/manifesto")).toBe("manifesto");
    expect(sectionOf("/start")).toBe("start");
    // A trailing slash is the same page here as everywhere else.
    expect(sectionOf("/tos/")).toBe("legal");
  });

  it("puts the sign-in door in no section", () => {
    for (const path of ["/login", "/login/check"]) expect(sectionOf(path), path).toBe("none");
  });
});

/**
 * Two shells (ruling D128). A signed-in person works in the app: the market, their dashboard. What
 * explains or sells the product, and everything legal, stays the website for them too, and so do
 * the payment pages, whose frame a payment provider's script shares.
 */
describe("isAppRoute", () => {
  it("is the market and the dashboard", () => {
    for (const path of [
      "/",
      "/hire",
      "/today",
      "/daily/2026-08-30",
      "/tags",
      "/tag/rust",
      "/maria",
      "/stats",
      "/dashboard",
      "/dashboard/settings",
      "/dashboard/preferences",
    ]) {
      expect(isAppRoute(path), path).toBe(true);
    }
  });

  it("is not the pages that explain, sell or bind, nor the doors, nor a payment", () => {
    for (const path of [
      "/sell",
      "/sell/tags",
      "/pricing",
      "/docs",
      "/docs/api",
      "/about",
      "/manifesto",
      "/start",
      "/tos",
      "/login",
      "/claim",
      "/activate",
      "/pay/abc",
    ]) {
      expect(isAppRoute(path), path).toBe(false);
    }
  });
});

/** The row under the website's bar: a page's neighbours, where it has any. */
describe("tabsOf", () => {
  const tabs = (path: string, search = "") => tabsOf(path, search).map((item) => item.label);

  const BUYING = ["Hire", "Today", "All-time", "Daily", "Tags", "Stats"];

  it("carries the buyer's pages on the boards, and the drafts on the legal pages", () => {
    for (const path of ["/hire", "/today", "/daily", "/tags", "/tag/rust", "/stats"]) {
      expect(tabs(path), path).toEqual(BUYING);
    }
    expect(tabs("/sell/tags")).toEqual([
      "How selling works",
      "Claim your rank",
      "Start a new tag",
      "Tags for sellers",
      "Pricing for sellers",
    ]);
    expect(tabs("/docs/api")).toEqual(["How it works", "Docs", "API", "MCP", "About"]);
    expect(tabs("/tos")).toHaveLength(8);
  });

  it("is absent on a page that opens with the prompt, until somebody has chosen a board", () => {
    for (const [path, search] of [
      ["/", ""],
      ["/", "?utm_source=news"],
      ["/sell", ""],
    ] as const) {
      expect(hasPrompt(path, search), path + search).toBe(true);
      expect(tabs(path, search), path + search).toEqual([]);
    }
    // The front page with a board's own address is that board.
    for (const search of ["?scope=all", "?market=agents", "?sort=hours", "?hp=2", "?rate=lt25"]) {
      expect(hasPrompt("/", search), search).toBe(false);
      expect(tabs("/", search), search).toEqual(BUYING);
    }
    expect(hasPrompt("/today", "")).toBe(false);
  });

  it("is absent where it would be about something else", () => {
    // A seller's page is not one of the boards' views; the wizard's cards are its own switch.
    for (const path of ["/maria", "/pricing", "/manifesto", "/start", "/login", "/dashboard"]) {
      expect(tabs(path), path).toEqual([]);
    }
  });
});

/** "On this page": for the pages people read rather than look at, where the list earns its place. */
describe("tocOf", () => {
  it("is the registry's sections on every document", () => {
    for (const path of LONG_READS) {
      if (path === "/start" || path === "/about") continue;
      expect(
        tocOf(path).map((item) => item.label),
        path,
      ).toEqual(sectionsOf(path).map((section) => section.label));
    }
  });

  it("is absent from the pages that show rather than tell", () => {
    for (const path of ["/", "/sell", "/pricing", "/about", "/start", "/tags", "/dashboard"]) {
      expect(tocOf(path), path).toEqual([]);
    }
  });
});

/** The app's sidebar: every place a signed-in person works in, in groups. */
describe("appNav", () => {
  const rows = (path: string, search = "") => appNav(path, search).flatMap((group) => group.items);

  it("groups the market, buying, selling and the account", () => {
    expect(appNav("/", "").map((group) => [group.title, group.items.map((i) => i.label)])).toEqual([
      ["", ["Overview"]],
      ["Market", ["Hire", "Today", "All-time", "Daily", "Tags", "Stats"]],
      ["Buying", ["Purchases", "Bids"]],
      ["Selling", ["Sell", "Boards", "Profile", "Sales", "Wallet"]],
      ["Account", ["Developers", "Workspace", "Settings", "Preferences"]],
    ]);
  });

  it("carries every one of the dashboard's views, so none can be reached only by its address", () => {
    const listed = new Set(rows("/").map((item) => item.href));
    for (const item of navItems("/dashboard", "")) expect(listed, item.label).toContain(item.href);
  });

  it("gives every row an icon of its own: collapsed, the icon is all there is", () => {
    const icons = rows("/").map((item) => item.icon);
    expect(new Set(icons).size).toBe(icons.length);
  });

  it("marks one row at most, and the right one", () => {
    const here = (path: string, search = "") =>
      rows(path, search)
        .filter((item) => item.current)
        .map((item) => item.label);
    expect(here("/")).toEqual(["Today"]);
    expect(here("/", "?scope=all")).toEqual(["All-time"]);
    expect(here("/tag/rust")).toEqual(["Tags"]);
    expect(here("/dashboard")).toEqual(["Overview"]);
    expect(here("/dashboard", "?view=wallet")).toEqual(["Wallet"]);
    expect(here("/dashboard/preferences")).toEqual(["Preferences"]);
    expect(here("/maria")).toEqual([]);
  });

  it("loads a page of the market afresh, because it ships no router", () => {
    for (const item of rows("/")) {
      expect(item.reload, item.label).toBe(!item.href.startsWith("/dashboard"));
    }
  });
});

describe("appTitle", () => {
  it("names the place the sidebar marks, and the few the sidebar does not list", () => {
    expect(appTitle("/", "")).toBe("Today");
    expect(appTitle("/dashboard", "?view=bids")).toBe("Bids");
    expect(appTitle("/dashboard/settings", "")).toBe("Settings");
    expect(appTitle("/dashboard/payouts", "")).toBe("Payouts");
    expect(appTitle("/search", "?q=rust")).toBe("Search");
    expect(appTitle("/maria", "")).toBe("Market");
  });
});

describe("headerItems", () => {
  it("names the five destinations, in order, with Buy pointing at today's board", () => {
    expect(headerItems("/").map((item) => [item.label, item.href])).toEqual([
      ["Buy", "/today"],
      ["Sell", "/sell"],
      ["Pricing", "/pricing"],
      ["Docs", "/docs"],
      ["Manifesto", "/manifesto"],
    ]);
  });

  it("opens a menu under the three that have pages of their own", () => {
    const menus = Object.fromEntries(
      headerItems("/").map((item) => [item.label, item.menu.map((row) => row.label)]),
    );
    expect(menus["Buy"]).toEqual(["Hire", "Today", "All-time", "Daily", "Tags", "Stats"]);
    expect(menus["Sell"]).toEqual(labels("/sell"));
    expect(menus["Docs"]).toEqual(labels("/docs"));
    expect(menus["Pricing"]).toEqual([]);
    expect(menus["Manifesto"]).toEqual([]);
  });

  /**
   * Ruling (4): a label leads where it says. "Buy" is today's board, not the
   * all-time view of it — that view keeps its own name in the menu under it. Both halves are held here
   * so the header cannot drift back to `/?scope=all` while the menu still offers "All-time".
   */
  it("keeps All-time as an item of its own rather than hiding it under Buy", () => {
    expect(headerItems("/").find((item) => item.label === "Buy")?.href).toBe("/today");
    const allTime = navItems("/", "").find((item) => item.label === "All-time");
    expect(allTime?.href).toBe("/?scope=all");
  });

  it("marks the section the visitor is in, not only the link they clicked", () => {
    const on = (path: string) =>
      headerItems(path)
        .filter((item) => item.current)
        .map((item) => item.label);
    // On the home page nobody has chosen anything yet, in the bar or in the menu under it.
    expect(on("/")).toEqual([]);
    expect(headerItems("/").flatMap((item) => item.menu.filter((row) => row.current))).toEqual([]);
    expect(on("/today")).toEqual(["Buy"]);
    expect(on("/tag/rust")).toEqual(["Buy"]);
    expect(on("/sell/tags")).toEqual(["Sell"]);
    expect(on("/pricing")).toEqual(["Pricing"]);
    expect(on("/manifesto")).toEqual(["Manifesto"]);
    expect(on("/start")).toEqual([]);
    expect(on("/docs/api")).toEqual(["Docs"]);
  });
});

describe("navItems", () => {
  it("carries the buyer's five pages on the buyer's pages, in reading order", () => {
    for (const path of ["/", "/today", "/tag/rust", "/maria", "/stats"]) {
      expect(labels(path), path).toEqual(["Hire", "Today", "All-time", "Daily", "Tags", "Stats"]);
    }
  });

  it("never offers a buyer the seller's doors", () => {
    for (const path of ["/", "/tags", "/daily", "/maria"]) {
      expect(labels(path), path).not.toContain("Start a new tag");
      expect(labels(path), path).not.toContain("Claim your rank");
    }
  });

  it("carries the seller's doors on the seller's pages, including Start a new tag", () => {
    expect(labels("/sell")).toEqual([
      "How selling works",
      "Claim your rank",
      "Start a new tag",
      "Tags for sellers",
      "Pricing for sellers",
    ]);
    expect(navItems("/sell", "").find((item) => item.label === "Start a new tag")?.href).toBe(
      "/sell#new-tag",
    );
  });

  it("is the pricing page's own table of contents on /pricing", () => {
    expect(labels("/pricing")).toEqual([
      "Buying",
      "Selling",
      "Ranking",
      "The minimum",
      "Questions",
    ]);
    expect(navItems("/pricing", "").every((item) => item.href.startsWith("/pricing#"))).toBe(true);
  });

  it("is the two doors for someone new, plus About, on the docs", () => {
    expect(labels("/docs")).toEqual(["How it works", "Docs", "API", "MCP", "About"]);
  });

  it("is empty at the sign-in door, and on the manifesto, which has no siblings", () => {
    // Two reasons for the same empty list, and both are deliberate: `/login` is a door, and
    // `/manifesto` is one page, whose only list is its own table of contents.
    for (const path of ["/login", "/manifesto"]) {
      expect(labels(path), path).toEqual([]);
    }
  });

  it("carries every legal draft on every legal page, under the footer's names", () => {
    expect(labels("/tos")).toEqual([
      "Terms",
      "Acceptable use",
      "Refunds",
      "Privacy",
      "Cookies",
      "DPA",
      "Sub-processors",
      "Security",
    ]);
    expect(labels("/dpa")).toEqual(labels("/tos"));
    expect(current("/dpa")).toEqual(["DPA"]);
    expect(current("/subprocessors")).toEqual(["Sub-processors"]);
  });

  /**
   * `/start`'s three cards are `?as=` states, which the page's own note calls its principle:
   * "every state is linkable". So the rail is the real switcher and marks the open card — a
   * fragment list could have done neither.
   */
  it("carries the wizard's three choices, and marks the one that is open", () => {
    expect(labels("/start")).toEqual(["Buy time", "Sell time", "Sign in"]);
    expect(current("/start")).toEqual([]);
    expect(current("/start", "?as=seller")).toEqual(["Sell time"]);
    expect(current("/start", "?as=signin")).toEqual(["Sign in"]);
    // A state the page does not have marks nothing rather than falling through to the first card.
    expect(current("/start", "?as=nonsense")).toEqual([]);
  });

  it("marks the front page's two views apart by scope", () => {
    expect(current("/")).toEqual(["Today"]);
    expect(current("/today")).toEqual(["Today"]);
    expect(current("/", "?market=agent")).toEqual(["Today"]);
    expect(current("/", "?scope=all")).toEqual(["All-time"]);
    expect(current("/", "?market=human&scope=all")).toEqual(["All-time"]);
  });

  it("counts a tag board as Tags and a frozen day as Daily", () => {
    expect(current("/tags")).toEqual(["Tags"]);
    expect(current("/tag/rust")).toEqual(["Tags"]);
    expect(current("/daily")).toEqual(["Daily"]);
    expect(current("/daily/2026-08-30")).toEqual(["Daily"]);
  });

  it("keeps How it works and Docs from both lighting up", () => {
    expect(current("/docs/how-it-works")).toEqual(["How it works"]);
    expect(current("/docs")).toEqual(["Docs"]);
    expect(current("/docs/api")).toEqual(["API"]);
    expect(current("/about")).toEqual(["About"]);
  });

  it("marks exactly one item, or none, everywhere", () => {
    for (const path of ["/", "/sell", "/sell/tags", "/pricing", "/docs", "/dashboard", "/maria"]) {
      expect(current(path).length, path).toBeLessThanOrEqual(1);
    }
    // A seller page belongs to no sidebar item; the pricing page's items are fragments; the
    // dashboard lands on its overview.
    expect(current("/maria")).toEqual([]);
    expect(current("/pricing")).toEqual([]);
    expect(current("/sell")).toEqual(["How selling works"]);
    expect(current("/dashboard")).toEqual(["Overview"]);
  });

  /**
   * The dashboard's sidebar IS its section navigation — the page shows one
   * view at a time and this rail is how you switch. TEN items at ONE path, told apart by `?view=`,
   * which is why `navItems` reads the query rather than the path alone.
   *
   * Ten since Developers landed: the operator's credential desk, where an agent's key is issued and
   * capped. It sits after Bids and before Settings because it is an ACCOUNT view rather than a
   * seller one — a key is issued so an agent can buy, and buying needs no handle.
   */
  it("carries the dashboard's own views on the dashboard", () => {
    expect(labels("/dashboard")).toEqual([
      "Overview",
      "Sell",
      "Boards",
      "Profile",
      "Sales",
      "Wallet",
      "Purchases",
      "Bids",
      "Developers",
      "Workspace",
      "Settings",
      "Preferences",
    ]);
    // The buyer's rail is gone from this page: it was there when the dashboard had no sidebar of
    // its own, and the header still carries every one of those destinations.
    expect(labels("/dashboard")).not.toContain("Today");
  });

  it("marks the view named by the query, and only it", () => {
    expect(current("/dashboard", "?view=wallet")).toEqual(["Wallet"]);
    expect(current("/dashboard", "?view=tags")).toEqual(["Boards"]);
    // No `?view=` is the overview — the page's default, so the rail must say so rather than
    // leaving the sidebar with nothing marked on the page you land on.
    expect(current("/dashboard", "")).toEqual(["Overview"]);
    expect(current("/dashboard", "?view=overview")).toEqual(["Overview"]);
    // A view this rail does not carry marks nothing. It must not fall through to Overview: the
    // route resolves an unknown view to the overview PANEL, and a rail that agreed would hide the
    // fact that the URL asked for something that does not exist.
    expect(current("/dashboard", "?view=nonsense")).toEqual([]);
    // The tag hand-off from /sell/tags carries no `?view=`, so the rail stays on the overview
    // while the ROUTE opens the boards panel holding the prefilled form. That split is deliberate
    // and asserted so it cannot drift into two different answers about the same URL.
    expect(current("/dashboard", "?tag=rust")).toEqual(["Overview"]);
  });

  /**
   * Settings is a real page, not a view — so it is current by PATH, and the query-keyed rules must
   * not light up beside it. This is the pair that made the path guard in `dashView` necessary:
   * `/dashboard/settings` carries no `?view=`, which an Overview rule keyed on the query alone
   * would have read as "the overview".
   */
  it("keeps Settings and Overview from both lighting up on /dashboard/settings", () => {
    expect(current("/dashboard/settings")).toEqual(["Settings"]);
    expect(current("/dashboard/workspace")).toEqual(["Workspace"]);
  });

  it("treats a trailing slash as the same page", () => {
    expect(current("/tags/")).toEqual(["Tags"]);
    expect(current("/daily/")).toEqual(["Daily"]);
    expect(labels("/sell/")).toEqual(labels("/sell"));
  });
});

/**
 * The zoned rail (ruling 3). The rules table is unchanged and `navItems` still
 * answers it flat; what is new is that the shell asks for it in two lists, and which list a row
 * lands in is the promise made to the reader about what clicking it does.
 */
describe("rail", () => {
  /**
   * The table of contents IS the registry — the same objects `sections.ssr.test.tsx` proves are
   * rendered as headings on the page. Held for all eight long reads at once rather than for a
   * favourite one, because the failure this catches is a page quietly left out.
   */
  it("lists exactly the registry's sections, in reading order, for every long read", () => {
    for (const path of LONG_READS) {
      const registry = sectionsOf(path);
      expect(toc(path), path).toEqual(registry.map((section) => section.label));
      expect(
        rail(path, "").onThisPage.map((item) => item.href),
        path,
      ).toEqual(registry.map((section) => `#${section.id}`));
    }
  });

  /**
   * Six of the eight have a registry entry; `/start` and `/manifesto` are the two that show the
   * rule from both sides. `/manifesto` is all table of contents and no siblings; `/start` is the
   * reverse — its three cards are `?as=` states, which are navigations, so they are NOT a table of
   * contents however much they look like one from the rail.
   */
  it("gives the manifesto a table of contents and no siblings, and the wizard the opposite", () => {
    expect(toc("/manifesto")).toHaveLength(7);
    expect(toc("/manifesto")[0]).toContain("Time is the only asset");
    expect(pages("/manifesto")).toEqual([]);

    expect(toc("/start")).toEqual([]);
    expect(pages("/start")).toEqual(["Buy time", "Sell time", "Sign in"]);
  });

  it("gives a legal page both zones: its own sections, then the other drafts", () => {
    expect(toc("/dpa")).toEqual(PAGE_SECTIONS["/dpa"].map((section) => section.label));
    expect(pages("/dpa")).toEqual([
      "Terms",
      "Acceptable use",
      "Refunds",
      "Privacy",
      "Cookies",
      "DPA",
      "Sub-processors",
      "Security",
    ]);
  });

  /**
   * The two newest drafts get the same rail as the oldest, asserted by name.
   *
   * `/aup` is the one with a reason beyond symmetry: a moderation refusal cites an AUP section
   * number, so the page a refused seller is sent to has to be reachable from wherever they landed
   * — which in practice is one of the other seven.
   */
  it("gives /aup and /refunds their own sections and the whole legal rail", () => {
    expect(toc("/aup")).toEqual(PAGE_SECTIONS["/aup"].map((section) => section.label));
    expect(toc("/refunds")).toEqual(PAGE_SECTIONS["/refunds"].map((section) => section.label));
    expect(pages("/aup")).toEqual(pages("/tos"));
    expect(current("/aup")).toEqual(["Acceptable use"]);
    expect(current("/refunds")).toEqual(["Refunds"]);
  });

  /**
   * The defect the zoning closes, stated as a test. `/sell`'s rail mixed two page links, two
   * fragments into itself and one fragment into ANOTHER page, all styled alike — so the only way
   * to learn what a row did was to click it.
   *
   * "Pricing for sellers" is the case that makes `isSamePage` more than a check for "#": it is a
   * fragment, and it is a navigation, and it belongs with the pages.
   */
  it("splits the seller's rail by what a click actually does", () => {
    expect(toc("/sell")).toEqual(["Claim your rank", "Start a new tag"]);
    expect(rail("/sell", "").onThisPage.map((item) => item.href)).toEqual([
      "/sell#claim",
      "/sell#new-tag",
    ]);
    expect(pages("/sell")).toEqual([
      "How selling works",
      "Tags for sellers",
      "Pricing for sellers",
    ]);
    // Read from /sell, that last row leaves the document — so it is NOT on this page.
    expect(toc("/sell")).not.toContain("Pricing for sellers");
  });

  /**
   * `/pricing` is the page named as the model, and it is the one place two sources
   * describe the same four sections: the `PRICING` rules (which predate the registry) and
   * `PAGE_SECTIONS["/pricing"]`. The registry wins, and the four appear ONCE — a rail that listed
   * a page's table of contents twice would be the most visible possible way to get this wrong.
   */
  it("does not list the pricing page's sections twice", () => {
    expect(toc("/pricing")).toEqual(["Buying", "Selling", "Ranking", "The minimum", "Questions"]);
    expect(pages("/pricing")).toEqual([]);
    expect(rail("/pricing", "").onThisPage.map((item) => item.href)).toEqual([
      "#buying",
      "#selling",
      "#ranking",
      "#minimum",
      "#faq",
    ]);
  });

  it("gives a docs page both zones: its sections, then the five doors", () => {
    expect(toc("/docs/api")).toEqual(PAGE_SECTIONS["/docs/api"].map((section) => section.label));
    // 13, not the 11 this assertion was written against: the reference gained a Checkout
    // group and a Payouts-and-relay group when it stopped omitting nineteen mounted routes
    // The NUMBER is the point of the assertion — it is what would catch a rail that
    // silently truncated a long page's own zone — so it moves with the page rather than being
    // relaxed into an inequality.
    //
    // 14 since the operator credential landed and the reference gained an "Agent keys and spend
    // caps" group. Kept EXACT for the same reason: a lower bound would still pass while the rail
    // truncated the page's own zone, which is precisely the failure this line exists to catch.
    //
    // 15 since the seller workspace (spec 034) gave the reference a "Seller workspaces" group.
    //
    // 16 since the webhook event catalogue (spec 033) gave it a "Webhook events" section.
    expect(toc("/docs/api")).toHaveLength(16);
    expect(pages("/docs/api")).toEqual(["How it works", "Docs", "API", "MCP", "About"]);
    // The page zone still marks the page, exactly as it did before the split.
    expect(rail("/docs/api", "").inThisSection.filter((item) => item.current)).toHaveLength(1);
  });

  /**
   * The market's rails are UNCHANGED, and that is a requirement rather than an observation: a
   * board has no fragments, so it gets one group, no caption, and the same four rows it has always
   * had. The dashboard is the same case with ten.
   */
  it("leaves a rail with no fragments in it exactly as it was", () => {
    for (const path of ["/", "/tags", "/tag/rust", "/daily", "/maria", "/dashboard"]) {
      expect(toc(path), path).toEqual([]);
      expect(pages(path), path).toEqual(labels(path));
    }
    expect(pages("/dashboard", "?view=wallet").length).toBe(12);
    expect(
      rail("/dashboard", "?view=wallet").inThisSection.filter((item) => item.current),
    ).toHaveLength(1);
  });

  /** Every rail row is reachable: no empty label, no empty href, no duplicate address in a zone. */
  it("mints no dead rows", () => {
    for (const path of [...LONG_READS, "/", "/sell", "/pricing", "/docs", "/about", "/dashboard"]) {
      const { onThisPage, inThisSection } = rail(path, "");
      for (const item of [...onThisPage, ...inThisSection]) {
        expect(item.label.length, path).toBeGreaterThan(0);
        // Greater than zero, not one: the buyer's rail points at the front page, and "/" is a
        // whole address.
        expect(item.href.length, path).toBeGreaterThan(0);
      }
      const hrefs = onThisPage.map((item) => item.href);
      expect(new Set(hrefs).size, path).toBe(hrefs.length);
    }
  });

  it("treats a trailing slash as the same page", () => {
    expect(toc("/tos/")).toEqual(toc("/tos"));
    expect(pages("/tos/")).toEqual(pages("/tos"));
  });

  /**
   * `hasToc` decides who downloads `public/toc.js`, so it has to agree with the list the page
   * draws exactly: a page with a table of contents and no script gets a list that never marks
   * anything, and a page with the script and no list pays for a file whose first query finds
   * nothing. Asserted against the list itself, because a second list is the thing that falls behind.
   */
  it("sends the position script exactly to the pages that draw a table of contents", () => {
    for (const path of [
      ...LONG_READS,
      "/pricing",
      "/sell",
      "/sell/tags",
      "/docs",
      "/docs/api",
      "/about",
      "/",
      "/tags",
      "/dashboard",
      "/login",
    ]) {
      expect(hasToc(path), path).toBe(tocOf(path).length > 0);
    }
    // Named, so the predicate cannot become vacuously true or vacuously false.
    expect(hasToc("/dpa")).toBe(true);
    expect(hasToc("/docs/api")).toBe(true);
    expect(hasToc("/manifesto")).toBe(true);
    expect(hasToc("/pricing")).toBe(false);
    expect(hasToc("/")).toBe(false);
    expect(hasToc("/dashboard")).toBe(false);
  });
});

describe("signInHref", () => {
  it("returns to the page the visitor was on", () => {
    expect(signInHref("/tags", "")).toBe("/login?next=%2Ftags");
    expect(signInHref("/tag/rust", "?market=agent")).toBe(
      "/login?next=%2Ftag%2Frust%3Fmarket%3Dagent",
    );
  });

  it("does not bounce a visitor back to the login door", () => {
    expect(signInHref("/login", "")).toBe("/login");
    expect(signInHref("/login/check", "?to=x")).toBe("/login");
  });

  it("drops a destination the login flow would refuse, and the default one", () => {
    expect(signInHref("/dashboard", "")).toBe("/login");
    expect(signInHref("//evil.example", "")).toBe("/login");
  });
});

describe("initialOf", () => {
  it("is the first letter of the address, upper-cased", () => {
    expect(initialOf("maria@example.test")).toBe("M");
    expect(initialOf("  x@y")).toBe("X");
    expect(initialOf("4ever@x")).toBe("4");
  });

  it("gives a neutral glyph for an address it cannot letter", () => {
    expect(initialOf("")).toBe("·");
    expect(initialOf("@nobody")).toBe("·");
  });
});
