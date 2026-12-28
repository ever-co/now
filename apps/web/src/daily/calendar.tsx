// SPDX-License-Identifier: Apache-2.0
import { For, Show } from "solid-js";

/**
 * The daily boards' calendar: ONE month, drawn in the same place at the top of
 * `/daily` and of every `/daily/{date}` page, so a reader switches days without hunting for the
 * way back. Every day with a board is a link; the day whose board the page shows is marked; the
 * neighbouring months are `?month=` on the SAME URL, so browsing the calendar never moves the board
 * under it.
 *
 * Links only, no script: both pages are runtime-free (`routes-runtime.ts`). The styles live in
 * `routes/daily/daily.css`, which both routes import — this module is not a route, so it adds no
 * URL of its own.
 */

/** How many days `/v1/days` lists at most (`day_list` in `crates/api/src/boards.rs`). */
export const DAYS_LISTED = 90;

const MONTHS = [
  "January",
  "February",
  "March",
  "April",
  "May",
  "June",
  "July",
  "August",
  "September",
  "October",
  "November",
  "December",
] as const;

/** Monday first, the ISO week. */
export const WEEKDAYS = [
  ["Mon", "Monday"],
  ["Tue", "Tuesday"],
  ["Wed", "Wednesday"],
  ["Thu", "Thursday"],
  ["Fri", "Friday"],
  ["Sat", "Saturday"],
  ["Sun", "Sunday"],
] as const;

/** A month key, `YYYY-MM`. */
const MONTH_KEY = /^\d{4}-(0[1-9]|1[0-2])$/;

/**
 * One cell of the month grid: padding before the 1st or after the last day, a day with no board,
 * a day with one, or today.
 *
 * Only the two linked kinds carry their ISO date. A day with no board is a bare number, so the
 * page names no date it has nothing for — the calendar's population is "claimed days, plus today".
 */
export type CalendarCell =
  | { readonly kind: "pad" }
  | { readonly kind: "none"; readonly date: number }
  | {
      readonly kind: "board" | "open";
      readonly date: number;
      readonly day: string;
      /** "18 October 2026": the link's accessible name, since its text is only the number. */
      readonly label: string;
      /** The day whose board the page shows under the calendar. */
      readonly selected: boolean;
    };

export type CalendarMonth = {
  /** `YYYY-MM`. */
  readonly key: string;
  /** "October 2026". */
  readonly caption: string;
  /** Monday-first weeks of seven cells. */
  readonly weeks: readonly (readonly CalendarCell[])[];
};

/** `?month=` when it is shaped like a month, else null — whether it is in range is the data's call. */
export function monthParam(value: string | undefined): string | null {
  return value !== undefined && MONTH_KEY.test(value) ? value : null;
}

/** The month a requested day names, when its first seven characters are one — even on a 404. */
export function monthOfRequest(day: string): string | null {
  return monthParam(day.slice(0, 7));
}

/** The month `by` months from `key`, by integer arithmetic (no `Date`, no two-digit-year trap). */
export function shiftMonth(key: string, by: number): string {
  const index = Number(key.slice(0, 4)) * 12 + Number(key.slice(5, 7)) - 1 + by;
  return `${String(Math.floor(index / 12)).padStart(4, "0")}-${String((index % 12) + 1).padStart(2, "0")}`;
}

/**
 * One month's grid. `boards` are the days `/v1/days` listed; `selected` is the day the page shows,
 * drawn as a board even when it is older than the list reaches (the page has its board, so it has
 * one). Computed from the `YYYY-MM-DD` strings with UTC arithmetic, so the server's zone cannot
 * move a day into its neighbour.
 */
export function calendarMonth(
  key: string,
  boards: readonly string[],
  today: string,
  selected?: string,
): CalendarMonth {
  const listed = new Set(boards);
  const year = Number(key.slice(0, 4));
  const month = Number(key.slice(5, 7)) - 1;
  const lead = (new Date(Date.UTC(year, month, 1)).getUTCDay() + 6) % 7;
  const length = new Date(Date.UTC(year, month + 1, 0)).getUTCDate();
  const cells: CalendarCell[] = Array.from({ length: lead }, () => ({ kind: "pad" }) as const);
  for (let date = 1; date <= length; date++) {
    const day = `${key}-${String(date).padStart(2, "0")}`;
    const label = `${date} ${MONTHS[month]} ${year}`;
    const isSelected = day === selected;
    if (day === today) cells.push({ kind: "open", date, day, label, selected: isSelected });
    else if (listed.has(day) || isSelected) {
      cells.push({ kind: "board", date, day, label, selected: isSelected });
    } else cells.push({ kind: "none", date });
  }
  while (cells.length % 7 !== 0) cells.push({ kind: "pad" });
  const weeks: CalendarCell[][] = [];
  for (let at = 0; at < cells.length; at += 7) weeks.push(cells.slice(at, at + 7));
  return { key, caption: `${MONTHS[month]} ${year}`, weeks };
}

/** What the calendar draws: the month, its neighbours (absent at either end), and the cap note. */
export type CalendarView = {
  readonly month: CalendarMonth;
  /** The month drawn when the URL names none — its links omit `?month=`. */
  readonly home: string;
  readonly prev?: string;
  readonly next?: string;
  /** At the first month while `/v1/days` was at its cap: older boards may exist before it. */
  readonly capped: boolean;
};

/**
 * Which month to draw and where its arrows go. The browsable range runs from the oldest listed
 * board's month (or the shown day's, if older) to today's: a month outside it holds no board to
 * click. `asked` (`?month=`) and `home` are clamped into that range, so an arrow always leads to a
 * month with something in it and a stale or hand-typed `?month=` still draws a real calendar.
 */
export function calendarView(input: {
  days: readonly string[];
  today: string;
  selected?: string | undefined;
  asked: string | null;
  home: string;
  complete: boolean;
}): CalendarView {
  const last = input.today.slice(0, 7);
  let first = last;
  for (const day of input.selected ? [...input.days, input.selected] : input.days) {
    if (day.slice(0, 7) < first) first = day.slice(0, 7);
  }
  const clamp = (key: string) => (key < first ? first : key > last ? last : key);
  const home = clamp(input.home);
  const shown = clamp(input.asked ?? home);
  return {
    month: calendarMonth(shown, input.days, input.today, input.selected),
    home,
    ...(shown > first ? { prev: shiftMonth(shown, -1) } : {}),
    ...(shown < last ? { next: shiftMonth(shown, 1) } : {}),
    capped: !input.complete && shown === first,
  };
}

/** The caption of a month key — "September 2026" — for an arrow's accessible name. */
function captionOf(key: string): string {
  return `${MONTHS[Number(key.slice(5, 7)) - 1]} ${Number(key.slice(0, 4))}`;
}

/** One day of the grid. A cell never changes after the server renders it, so a plain switch. */
function DayCell(props: { cell: CalendarCell }) {
  const cell = props.cell;
  switch (cell.kind) {
    case "pad":
      return <td />;
    case "none":
      return <td class="cal-none">{cell.date}</td>;
    case "board":
      return (
        <td>
          <a
            class="day-link"
            href={`/daily/${cell.day}`}
            aria-label={cell.label}
            aria-current={cell.selected ? "date" : undefined}
          >
            {cell.date}
          </a>
        </td>
      );
    case "open":
      // Today's board is `/daily` itself: a static snapshot under the same calendar, with the
      // live board one link away. `/daily/{today}` redirects there, so no frozen-day URL ever
      // names a board that is still changing.
      return (
        <td>
          <a
            class="day-link day-open"
            href="/daily"
            aria-label={`${cell.label}, today, still open`}
            aria-current={cell.selected ? "date" : undefined}
          >
            <time datetime={cell.day}>{cell.date}</time>
          </a>
        </td>
      );
  }
}

/** A month arrow: a link inside the range, an inert glyph at its end. */
function MonthStep(props: { to?: string | undefined; glyph: string; word: string; href: string }) {
  return (
    <Show
      when={props.to}
      fallback={
        <span class="cal-step" aria-hidden="true">
          {props.glyph}
        </span>
      }
    >
      {(to) => (
        <a
          class="cal-step"
          href={props.href}
          aria-label={`${props.word} month, ${captionOf(to())}`}
        >
          {props.glyph}
        </a>
      )}
    </Show>
  );
}

/**
 * The calendar. `href(month)` is the page's own URL with that `?month=` (null for the home month),
 * keeping whatever else the URL says — the board's pages and market stay as the reader left them.
 */
export function DayCalendar(props: { view: CalendarView; href: (month: string | null) => string }) {
  const step = (key: string | undefined) =>
    key === undefined ? "" : props.href(key === props.view.home ? null : key);
  return (
    <nav class="cal" aria-label="Daily boards by date">
      <div class="cal-bar">
        <MonthStep to={props.view.prev} glyph="‹" word="Previous" href={step(props.view.prev)} />
        <h2 id="cal-month" class="cal-month">
          {props.view.month.caption}
        </h2>
        <MonthStep to={props.view.next} glyph="›" word="Next" href={step(props.view.next)} />
      </div>
      <table class="cal-grid" aria-labelledby="cal-month">
        <thead>
          <tr>
            <For each={WEEKDAYS}>
              {([short, long]) => (
                <th scope="col">
                  <abbr title={long}>{short}</abbr>
                </th>
              )}
            </For>
          </tr>
        </thead>
        <tbody>
          <For each={props.view.month.weeks}>
            {(week) => (
              <tr>
                <For each={week}>{(cell) => <DayCell cell={cell} />}</For>
              </tr>
            )}
          </For>
        </tbody>
      </table>
      {/* The three marked kinds, by shape as well as colour: a tile, a ring, a fill. */}
      <p class="cal-legend">
        <span class="cal-key cal-key-board">Has a board</span>
        <span class="cal-key cal-key-open">Today, still open</span>
        <span class="cal-key cal-key-selected">Shown below</span>
      </p>
      {/*
        What the calendar IS. "One board per UTC day" was read on now.ever.co over
        a list with eight days missing and nothing said about why: `/v1/days` lists days that have
        a CLAIM, and today is drawn regardless. A caption that promised a board for every day made
        a quiet week look like lost history (e2e pins this sentence).
      */}
      <p class="cal-note">A day gets a board the moment someone claims rank on it.</p>
      <Show when={props.view.capped}>
        <p class="cal-note">
          Only the latest {DAYS_LISTED} days with a board are listed; older boards are not in this
          calendar yet.
        </p>
      </Show>
    </nav>
  );
}
