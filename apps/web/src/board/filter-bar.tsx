// SPDX-License-Identifier: Apache-2.0
import { For, Show } from "solid-js";

import {
  type BoardFilter,
  type Facet,
  type FilterMarket,
  MAX_OPERATOR_TEXT,
  OFFERED,
  RATE,
  RUN,
  STARTS,
} from "~/board-filter";

import "./filter-bar.css";

/** What each value is called in the bar: FR-013's words, which are the product lexicon's. */
const RUN_LABEL: Readonly<Record<(typeof RUN)[number], string>> = {
  operated: "Operated",
  automated: "Automated",
};

/**
 * The bands as a reader reads them. Half-open, as the API judges them: a $50 listing is in the
 * band that starts at $50, so the band below says it stops UNDER $50 rather than "to $50".
 */
const RATE_LABEL: Readonly<Record<(typeof RATE)[number], string>> = {
  lt25: "Under $25",
  "25-50": "$25 to under $50",
  "50-100": "$50 to under $100",
  "100-plus": "$100 and over",
};

const STARTS_LABEL: Readonly<Record<(typeof STARTS)[number], string>> = {
  "24h": "24 hours",
  "7d": "7 days",
};

/**
 * A board's filter bar (spec 036 FR-013): an ordinary `GET` form, rendered by the server, that
 * works with no JavaScript at all.
 *
 * Its address and its hidden fields are the page's own canonical URL for the board as shown — tag,
 * market, ordering, every board's page — so a submission keeps every coordinate the reader had
 * (spec 016 FR-032) and changes only the filter. What the browser sends is never quite canonical
 * (an untouched control sends `run=`), and the route answers that with one `308` to the URL that
 * is (FR-002), so the address a reader shares is the canonical one.
 *
 * It offers only what the board shown can read (`OFFERED`): nothing about how a seller is run on
 * the people's board, and no billing mode anywhere until a team can choose one. A facet the board
 * cannot read would be a control whose every answer is a refusal.
 */
export function FilterBar(props: {
  /** The page's canonical URL for this board, unfiltered: the form's address and its coordinates. */
  base: string;
  market: FilterMarket;
  /** The filter shown, canonical — empty when none is set or the API refused it. */
  filter: BoardFilter;
  /** What the reader typed into "Operated by", kept in the box when it was refused. */
  typedHost?: string | undefined;
  /** Whether this is a filtered view, which is when "Clear filters" has something to clear. */
  filtered: boolean;
}) {
  const at = () => props.base.indexOf("?");
  const action = () => (at() < 0 ? props.base : props.base.slice(0, at()));
  const keep = () => [...new URLSearchParams(at() < 0 ? "" : props.base.slice(at()))];
  const offers = (facet: Facet) => OFFERED[props.market].includes(facet);
  return (
    <form class="board-filters" method="get" action={action()} aria-label="Filter this board">
      <For each={keep()}>
        {([name, value]) => <input type="hidden" name={name} value={value} />}
      </For>
      <Show when={offers("run")}>
        {/* Radios rather than a select, so the two words a reader is choosing between are the
            two visible labels; "Any" is how a form with no JavaScript takes a choice back. */}
        <fieldset class="filter-run">
          <legend class="sr-only">Operated or automated</legend>
          <label>
            <input type="radio" name="run" value="" checked={props.filter.run === undefined} />
            Any
          </label>
          <For each={RUN}>
            {(run) => (
              <label>
                <input type="radio" name="run" value={run} checked={props.filter.run === run} />
                {RUN_LABEL[run]}
              </label>
            )}
          </For>
        </fieldset>
      </Show>
      <Show when={offers("operated_by")}>
        <span class="field">
          <label class="label" for="filter-operated-by">
            Operated by
          </label>
          <input
            class="input"
            id="filter-operated-by"
            name="operated_by"
            type="text"
            inputmode="url"
            autocomplete="off"
            spellcheck={false}
            maxlength={MAX_OPERATOR_TEXT}
            placeholder="e.g. ever.tech"
            value={props.filter.operated_by ?? props.typedHost ?? ""}
          />
        </span>
      </Show>
      <span class="field">
        <label class="label" for="filter-rate">
          Rate per hour
        </label>
        <select class="select" id="filter-rate" name="rate">
          <option value="" selected={props.filter.rate === undefined}>
            Any
          </option>
          <For each={RATE}>
            {(band) => (
              <option value={band} selected={props.filter.rate === band}>
                {RATE_LABEL[band]}
              </option>
            )}
          </For>
        </select>
      </span>
      <span class="field">
        <label class="label" for="filter-starts">
          Starts within
        </label>
        <select class="select" id="filter-starts" name="starts">
          <option value="" selected={props.filter.starts === undefined}>
            Any time
          </option>
          <For each={STARTS}>
            {(within) => (
              <option value={within} selected={props.filter.starts === within}>
                {STARTS_LABEL[within]}
              </option>
            )}
          </For>
        </select>
      </span>
      <span class="filter-actions">
        <button class="btn" type="submit">
          Filter
        </button>
        <Show when={props.filtered}>
          <a class="filter-clear" href={props.base}>
            Clear filters
          </a>
        </Show>
      </span>
      {/* The edge case the spec names: a band is in dollars, and a price in another currency is
          not converted into one (D72), so it is in none — said where the bands are chosen. */}
      <p class="fineprint filter-note">
        Rates are per hour, in US dollars. A listing priced in another currency is in no band.
      </p>
    </form>
  );
}
