// SPDX-License-Identifier: Apache-2.0
/**
 * The Ever products the footer's strip shows: the shared Ever catalog (`@ever-co/ui/catalog`), in
 * its order and with its names, sites and lines, without Ever Now itself. `products.test.ts` fails
 * when the installed catalog says otherwise.
 *
 * A copy rather than an import: `/login` and the dashboard hydrate, and importing the catalog here
 * would put every app's links, about texts and artwork into their client bundle for one row of
 * cards.
 */
export type Product = {
  readonly id: string;
  readonly name: string;
  readonly site: string;
  readonly line: string;
  /** The near-black tint of the product's tile. */
  readonly tile: string;
  readonly soon: boolean;
};

const product = (
  id: string,
  name: string,
  site: string,
  line: string,
  tile: string,
  soon = false,
): Product => ({ id, name, site, line, tile, soon });

export const PRODUCTS: readonly Product[] = [
  product(
    "platform",
    "Ever Platform",
    "https://ever.co",
    "One account for every Ever app",
    "#000000",
  ),
  product("si", "Ever SI", "https://ever.si", "Shared intelligence for companies", "#000B2F", true),
  product(
    "works",
    "Ever Works",
    "https://ever.works",
    "AI agents that run your business",
    "#2A152B",
  ),
  product("teams", "Ever Teams", "https://ever.team", "Work and project management", "#001C1C"),
  product("gauzy", "Ever Gauzy", "https://gauzy.co", "ERP, CRM and HR in one app", "#001F41"),
  product("demand", "Ever Demand", "https://everdemand.co", "Commerce and marketplaces", "#1F1F21"),
  product("rec", "Ever Rec", "https://rec.so", "Screen capture and recording", "#00232D"),
  product(
    "traduora",
    "Ever Traduora",
    "https://traduora.co",
    "Translation management for teams",
    "#091E0B",
  ),
  product(
    "one",
    "Ever One",
    "https://one.ever.co",
    "The open platform under Ever apps",
    "#1E210F",
    true,
  ),
  product("ops", "Ever Ops", "https://ops.ever.co", "Run AI agents and teams", "#100223", true),
  product(
    "pay",
    "Ever Pay",
    "https://pay.ever.co",
    "Payments that stream by the second",
    "#00261E",
    true,
  ),
  product(
    "fire",
    "Ever Fire",
    "https://fire.ever.co",
    "Local AI, tuned to your machine",
    "#00182B",
    true,
  ),
  product(
    "pinler",
    "Ever Pinler",
    "https://pinler.com",
    "Search and AI visibility research",
    "#011114",
  ),
  product(
    "async",
    "Ever Async",
    "https://async.ever.co",
    "Shared context for async work",
    "#1C1841",
  ),
  product(
    "hust",
    "Ever Hust",
    "https://hust.so",
    "Job search, from first look to offer",
    "#160317",
  ),
  product("tech", "Ever Tech", "https://ever.tech", "Engineers and agents for hire", "#001308"),
  product(
    "labs",
    "Ever Labs",
    "https://labs.ever.co",
    "Where new Ever products are built",
    "#210A30",
  ),
  product(
    "open",
    "Ever Open",
    "https://open.ever.co",
    "Ever's numbers, live and in the open",
    "#090A19",
  ),
];
