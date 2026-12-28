// SPDX-License-Identifier: Apache-2.0
import type { RouteDefinition } from "@solidjs/router";

import "./daily.css";
import { DailyPage, dailyParams, loadDaily } from "~/daily/page";

/**
 * `/daily/{date}` — one UTC day's boards, frozen, under the daily calendar with that day marked.
 *
 * The outcomes (404 for a non-date or a day with no board, a 302 to `/daily` for today, the
 * frozen boards for a closed day) are decided by the shared loader in `~/daily/page`, which
 * `/daily` renders too — one layout, so the calendar never moves between the two.
 */

export const route = {
  preload: ({ params, location }) => {
    void loadDaily(params.date ?? "", dailyParams(location.query));
  },
} satisfies RouteDefinition;

export default function DailyDay(props: { params: { date: string } }) {
  return <DailyPage day={props.params.date ?? ""} />;
}
