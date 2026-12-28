// SPDX-License-Identifier: Apache-2.0
import type { RouteDefinition } from "@solidjs/router";

import "./daily.css";
import { DailyPage, dailyParams, loadDaily } from "~/daily/page";

/**
 * `/daily` — today's boards under the daily calendar.
 *
 * The calendar on top links every UTC day that has a board, one month at a time (`?month=`), in the
 * same place as on every `/daily/{date}` page; under it, today's two boards as a static snapshot,
 * with the live front page one link away. Server-rendered complete like every board surface, so a
 * crawler reaches every day from here by following the month arrows. The body is shared with
 * `[date].tsx` (`~/daily/page`), so the two pages cannot drift apart.
 */

export const route = {
  preload: ({ location }) => {
    void loadDaily(null, dailyParams(location.query));
  },
} satisfies RouteDefinition;

export default function DailyToday() {
  return <DailyPage />;
}
