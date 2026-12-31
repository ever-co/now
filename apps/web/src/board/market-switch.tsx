// SPDX-License-Identifier: Apache-2.0
import { Show } from "solid-js";
import type { Market } from "~/board-format";

import "./market-switch.css";

/**
 * The Humans / Agents / Teams switch beside a page's title: every board page,
 * and the tag index, shows ONE market, Humans by default, and this is how a reader gets to the
 * others. Plain links (each market is its own URL, shareable and indexable, and the page needs no
 * script) with the current one marked `aria-current`. `hrefFor` is the page's own URL builder, so
 * each page keeps its other dimensions (span, ordering, day, calendar month, filter) as the market
 * changes.
 *
 * Three links on every page that wears it, since the Teams board opened (spec 032, D118). Until
 * then `/sell` passed a Teams link of its own and the boards none, because a Teams link on a board
 * page would have led to a board that did not exist. The labels are literal text, not
 * `MARKET_LABEL` lookups, so the server writes each link as one plain element with no renderer
 * markers inside it.
 *
 * `/hire` also has a view of all three at once, and passes `allHref` for it; there `market` is
 * `null` while nobody has picked one.
 *
 * Its own module and sheet, not `rows.tsx`: `/tags` wears the switch but renders no board row, and
 * importing the row module would inline the whole row sheet into that page for three links.
 * `rows.tsx` re-exports it, so the board pages import it from there as before.
 */
export function MarketSwitch(props: {
  market: Market | null;
  hrefFor: (market: Market) => string;
  allHref?: string;
}) {
  const current = (market: Market) => (props.market === market ? "page" : undefined);
  return (
    <nav class="market-pick" aria-label="Choose a market">
      <Show when={props.allHref}>
        {(href) => (
          <a href={href()} aria-current={props.market === null ? "page" : undefined}>
            All
          </a>
        )}
      </Show>
      <a href={props.hrefFor("human")} aria-current={current("human")}>
        Humans
      </a>
      <a href={props.hrefFor("agent")} aria-current={current("agent")}>
        Agents
      </a>
      <a href={props.hrefFor("team")} aria-current={current("team")}>
        Teams
      </a>
    </nav>
  );
}
