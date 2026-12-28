// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { For, Match, Show, Switch } from "solid-js";

import { marketFrom, tagBoardHref } from "~/board-format";
import { KIND_BADGE, parseKind } from "~/profile/kind";
import type { SearchOutcome, SearchResults, SearchSeller } from "~/server/search";
import { profilePath, siteUrl } from "~/site-origin";

import "./search.css";

/**
 * `/search` — sellers and tags, as a page.
 *
 * The header's field submits here (it is a plain GET form on every page), and so does the
 * palette's "Search for …" row. The page is the full answer the palette's six suggestions are a
 * preview of: every seller whose name or handle contains the query, with the tags they rank on,
 * and every tag that contains it.
 *
 * # Three properties, the same three every discovery page here holds
 *
 *  1. **Server-rendered complete.** The form, the results and the empty state are in the initial
 *     HTML. A reader with no JavaScript, a text browser and an agent speaking only HTTP all get the
 *     whole page — which is FR001, and is why the form is a plain GET rather than a fetch.
 *  2. **Nothing is recorded.** The API keeps no store of what was searched for, and neither does
 *     the server layer this page reads through. The query appears in the URL the visitor typed it
 *     into, and nowhere else.
 *  3. **The order is the API's**, which is predictable from the query and from nothing else.
 *
 * # Minimal
 *
 * The page does not explain itself with a paragraph on prefix matching and a caveat that it "does
 * not read profiles … will not find them yet" under every result set. The lookup matches
 * anywhere in a name, a handle or a tag, and the site's rule is that a page says only
 * what it is for. So: the form, the results, and one line of fine print when a list is cut short.
 */

const loadSearch = query(async (q: string) => {
  "use server";
  const { lookUp } = await import("~/server/search");
  return lookUp(q);
}, "search");

/** The `q` parameter, flattened — a repeated `?q=a&q=b` arrives as an array. */
function paramOf(value: string | string[] | undefined): string {
  return (Array.isArray(value) ? value[0] : value) ?? "";
}

export const route = {
  preload: ({ location }) => loadSearch(paramOf(location.query.q)),
} satisfies RouteDefinition;

/**
 * A seller as the reworked lookup returns one: the public projection plus the tags they rank on.
 * Every addition is optional, so an API that has not shipped a field yet drops a detail rather
 * than the row.
 */
type SellerHit = SearchSeller & { readonly tags?: readonly (string | { readonly tag: string })[] };
/** A tag, with how many ranks were claimed on it today when the API says. */
type TagHit = { readonly tag: string; readonly claims_today?: number };
/** The answer, with every field this page reads made optional — see `SellerHit`. */
type Hits = Omit<SearchResults, "sellers" | "tags" | "limit" | "matching"> & {
  readonly sellers?: readonly SellerHit[];
  readonly tags?: readonly TagHit[];
  readonly limit?: number;
};

/** The lookup's own per-kind ceiling when it does not say (`crates/api/src/search.rs`). */
const DEFAULT_LIMIT = 25;

/** The results half, or `undefined` — one predicate per branch, so the narrowing is visible. */
function found(outcome: SearchOutcome): Hits | undefined {
  return outcome.state === "results" ? (outcome.results as Hits) : undefined;
}

/** A tag name out of either shape the seller's list may carry. */
function tagName(tag: string | { readonly tag: string }): string {
  return typeof tag === "string" ? tag : tag.tag;
}

export default function SearchPage() {
  const location = useLocation();
  const typed = () => paramOf(location.query.q);
  // `deferStream` for the reason every page here uses it: the results must be in the response, not
  // patched in after it. A search page that streams its own answer is a search page a crawler and
  // a no-script reader see empty.
  const outcome = createAsync(() => loadSearch(typed()), { deferStream: true });

  return (
    <main class="page-prose search-page">
      <Title>{typed() ? `${typed()} · Search · Ever Now` : "Search · Ever Now"}</Title>
      <Meta name="description" content="Find sellers by name or handle, and tags, on Ever Now." />
      {/*
        Canonical without the query. Every distinct `?q=` would otherwise be a separate indexable
        URL for a page whose content is a visitor's own typing — thousands of thin pages, and a
        record in somebody's index of what people searched for on this site, which is the retention
        this whole lane refuses.
      */}
      <Link rel="canonical" href={siteUrl("/search")} />
      <Meta name="robots" content="noindex, follow" />

      <h1>Search</h1>

      <search>
        <form class="tag-filter" action="/search" method="get">
          <label for="search-q">Seller, handle or tag</label>
          <input
            id="search-q"
            name="q"
            type="search"
            value={typed()}
            maxlength="64"
            autocomplete="off"
            placeholder="maria, rust, design…"
          />
          <button type="submit">Search</button>
        </form>
      </search>

      <Show
        when={typed().trim() !== ""}
        fallback={
          <p class="search-browse">
            Or browse <a href="/tags">every tag</a>.
          </p>
        }
      >
        <Switch>
          <Match when={outcome()?.state === "unavailable"}>
            <p class="tags-empty" data-search-unavailable>
              Search is not answering right now. Try again in a moment, or browse{" "}
              <a href="/tags">every tag</a>.
            </p>
          </Match>
          {/*
            The page's own sentence rather than the API's refusal text: the only query this page
            sends that the lookup refuses is one longer than any name (the field stops at 64
            characters, so it takes a hand-made URL), and the reader needs the rule, not the wire.
          */}
          <Match when={outcome()?.state === "refused"}>
            <p class="tags-empty" data-search-refused>
              That is longer than any name here. Try a shorter search.
            </p>
          </Match>
          <Match when={found(outcome() ?? { state: "unavailable" })}>
            {(hit) => {
              const sellers = () => hit().sellers ?? [];
              const tags = () => hit().tags ?? [];
              const limit = () => hit().limit ?? DEFAULT_LIMIT;
              return (
                <Show
                  when={sellers().length > 0 || tags().length > 0}
                  fallback={
                    <p class="tags-empty" data-search-empty>
                      No seller or tag matches “{hit().query ?? typed()}”. Browse{" "}
                      <a href="/tags">every tag</a>.
                    </p>
                  }
                >
                  <Show when={sellers().length > 0}>
                    <h2>Sellers</h2>
                    <ul class="search-sellers" data-search-sellers>
                      <For each={sellers()}>
                        {(seller) => (
                          <li data-search-seller={seller.handle}>
                            <p class="search-who">
                              <a class="search-name" href={profilePath(seller.handle)}>
                                {seller.display_name ?? `@${seller.handle}`}
                              </a>
                              {/* The handle opens the profile too, as it does on the boards. One
                                  tab stop per row: the name is the keyboard's way in. */}
                              <Show when={seller.display_name}>
                                <a
                                  class="search-handle"
                                  href={profilePath(seller.handle)}
                                  tabIndex={-1}
                                >
                                  @{seller.handle}
                                </a>
                              </Show>
                              {/*
                                The human/agent disclosure, on the result row. A buyer scanning a
                                list has not opened a page yet, so this is the surface where its
                                absence would matter most.
                              */}
                              <span class="badge" data-search-kind={seller.kind}>
                                {/* The kind table's own word, lower-cased for the row. A value
                                    this build does not know keeps reading as before. */}
                                {KIND_BADGE[parseKind(seller.kind) ?? "human"].toLowerCase()}
                              </span>
                            </p>
                            <Show when={(seller.tags ?? []).length > 0}>
                              <ul
                                class="search-seller-tags"
                                aria-label={`Tags ${seller.display_name ?? seller.handle} ranks on`}
                              >
                                {/*
                                  Each chip opens the board THIS seller ranks on there: a seller
                                  ranks on the board of the kind they declared (D54, spec 032), and
                                  the bare tag URL is the Humans board — so a team's chip without it would
                                  land on the one board of that tag the team is not on.
                                */}
                                <For each={seller.tags ?? []}>
                                  {(tag) => (
                                    <li>
                                      <a
                                        class="tag-chip"
                                        href={tagBoardHref(tagName(tag), marketFrom(seller.kind))}
                                      >
                                        {tagName(tag)}
                                      </a>
                                    </li>
                                  )}
                                </For>
                              </ul>
                            </Show>
                          </li>
                        )}
                      </For>
                    </ul>
                  </Show>

                  <Show when={tags().length > 0}>
                    <h2>Tags</h2>
                    <ul class="search-tags" data-search-tags>
                      <For each={tags()}>
                        {(row) => (
                          <li>
                            <a class="tag-chip" href={`/tag/${encodeURIComponent(row.tag)}`}>
                              {row.tag}
                              {/* Today's ranks claimed, when the API says and there are any. The
                                  unit is said for a screen reader, which would otherwise hear
                                  "rust 4". */}
                              <Show when={(row.claims_today ?? 0) > 0}>
                                <span class="search-count">
                                  {(row.claims_today ?? 0).toLocaleString("en-US")}
                                  <span class="sr-only">
                                    {" "}
                                    {row.claims_today === 1 ? "rank" : "ranks"} claimed today
                                  </span>
                                </span>
                              </Show>
                            </a>
                          </li>
                        )}
                      </For>
                    </ul>
                  </Show>

                  {/* Said only when a list was cut short, which is the one time it is news. */}
                  <Show when={sellers().length >= limit() || tags().length >= limit()}>
                    <p class="fineprint search-more" data-search-matching>
                      Showing the first {limit()} of each. Type more to narrow it.
                    </p>
                  </Show>
                </Show>
              );
            }}
          </Match>
        </Switch>
      </Show>
    </main>
  );
}
