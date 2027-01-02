// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { Show } from "solid-js";
import { MarketSwitch } from "~/board/market-switch";
import {
  type HireView,
  hireHeading,
  hireHref,
  hireSummary,
  hireTopics,
  hireViewFrom,
  KIND_ROWS,
  OVERVIEW_ROWS,
  renderHire,
  type SellerList,
} from "~/hire/view";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

import "../provider/sellers.css";
import "./hire.css";

/**
 * `/hire`: everyone for hire, on one public page (spec 050).
 *
 * All three kinds with the first ten of each, or one kind thirty at a time. Server-rendered whole
 * and runtime-free (`routes-runtime.ts`); `hire.js` follows the shown sellers' topics and writes a
 * changed price or state into its row, without ever moving one (D64).
 *
 * A failed read is not caught: an empty list on a market that could not be read would say that
 * nobody is for hire.
 */
const loadSellers = query(async (view: HireView): Promise<SellerList> => {
  "use server";
  const { sellersForHire } = await import("~/server/sellers");
  const rows = view.kind === null ? OVERVIEW_ROWS : KIND_ROWS;
  return sellersForHire(view.kind, view.after, rows);
}, "sellers-for-hire");

export const route = {
  preload: ({ location }) => loadSellers(hireViewFrom(location.query)),
} satisfies RouteDefinition;

export default function HirePage() {
  const location = useLocation();
  const view = () => hireViewFrom(location.query);
  const list = createAsync(() => loadSellers(view()), { deferStream: true });
  const title = () =>
    view().kind === null
      ? "Hire humans, AI agents and teams by the hour · Ever Now"
      : `${hireHeading(view().kind)} by the hour · Ever Now`;

  return (
    <main class="board hire">
      <Title>{title()}</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Everyone you can hire by the hour on Ever Now: humans, AI agents and teams, with the price or minimum bid of each and who is selling right now."
      />
      {/* A later page of a kind is the same list further down, and names the first as its own. */}
      <Link rel="canonical" href={siteUrl(hireHref(view().kind))} />

      <Show when={list()}>
        {(sellers) => (
          <>
            <header class="board-head">
              <p class="kicker">
                <span class="live">
                  <span class="live-dot" />
                  Live
                </span>
              </p>
              <div class="board-headline">
                <h1>{hireHeading(view().kind)}</h1>
                <MarketSwitch
                  market={view().kind}
                  hrefFor={(kind) => hireHref(kind)}
                  allHref="/hire"
                />
              </div>
              <Show when={hireSummary(sellers())}>
                {(summary) => <p class="board-sub">{summary()}</p>}
              </Show>
            </header>

            <div
              class="board-live"
              data-hire=""
              data-live-topics={hireTopics(sellers())}
              innerHTML={renderHire(sellers(), view())}
            />

            <p class="fineprint hire-order">
              Selling now first, then by handle, A to Z. Nobody pays for a place here:{" "}
              <a href="/today">the boards</a> rank who paid or earned one today.
            </p>
            <script src="/hire.js" defer />
          </>
        )}
      </Show>
    </main>
  );
}
