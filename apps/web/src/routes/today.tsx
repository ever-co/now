// SPDX-License-Identifier: Apache-2.0
import type { RouteDefinition } from "@solidjs/router";

import GlobalBoardPage, { preloadHome } from "./index";

/**
 * `/today` — a second door onto the same board.
 *
 * The word people will type and the word other pages will link is "today", so the URL must work;
 * but the board's home is `/`, and two indexable URLs for one page split its search equity. The
 * page component computes its canonical from the query alone — never from the pathname — so this
 * route serves the identical markup with `rel=canonical` pointing at `/`, which is exactly the
 * deduplication crawlers ask for.
 *
 * A render, not a redirect, on purpose: a redirect would cost every visitor a round trip to save
 * the crawler a tag, which is the wrong direction to spend the budget.
 *
 * The preload is the home page's own function rather than a copy of it. A second door that
 * preloads a subset renders the same page after extra round trips — a regression no markup
 * assertion would ever catch.
 */

export const route = {
  preload: ({ location }) => preloadHome(location.query, location.search),
} satisfies RouteDefinition;

export default function TodayBoard() {
  return <GlobalBoardPage />;
}
