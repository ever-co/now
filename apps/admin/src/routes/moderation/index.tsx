// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { createAsync, query } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";
import { ago, instant, screenHealth, surfaceLabel, tierLabel, verdictLabel } from "~/format";
import { Gate, ReadFailure } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/moderation` — the held queue (D85, AUP §8.1), gated by `moderation.review`.
 *
 * # An empty queue and a dead screen must never look alike
 *
 * The screen-health line sits above the table on every render, empty or not. Under strict hold a
 * screening failure holds the submission, so a screen that stopped answering is a marketplace that
 * has quietly stopped publishing — and the queue looks exactly the same as a quiet Tuesday. This
 * page refuses to let those two read the same.
 *
 * # The order is the API's, not this page's
 *
 * Rows arrive ordered by priority, deadline, age, id (FR-023) and are rendered in that order. No
 * client-side sort: a reviewer working top-down is working the deadline, and a column somebody
 * clicked once would silently change what "top of the queue" means.
 */

const queueQuery = query(async () => {
  "use server";
  const { moderationQueue } = await import("~/server/staff");
  return moderationQueue(100);
}, "moderation-queue");

export default function ModerationQueue() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const queue = createAsync(() => queueQuery());
  const now = new Date();

  return (
    <main>
      <Title>Moderation — Ever Now admin</Title>
      <Gate session={session()} scope="moderation.review" title="Moderation queue">
        <h1>Moderation queue</h1>
        <p class="lede">
          Content held before publication. Approving publishes the exact bytes that were submitted;
          rejecting keeps it held and records a reason the submitter is shown.
        </p>

        <Suspense fallback={<p class="lede">Reading the queue…</p>}>
          <Show when={queue()} keyed>
            {(result) => (
              <Show
                when={result.ok ? result.data : null}
                fallback={
                  <ReadFailure
                    status={result.ok ? 0 : result.status}
                    message={result.ok ? "" : result.message}
                  />
                }
              >
                {(data) => {
                  const health = screenHealth(
                    data().screen_last_answered_at,
                    data().screening,
                    now,
                  );
                  return (
                    <>
                      <div
                        class={`banner ${health.level === "ok" ? "plain" : health.level === "warn" ? "warn" : "danger"}`}
                        role={health.level === "ok" ? undefined : "alert"}
                      >
                        <p>
                          <strong>Screen:</strong> {health.line}
                        </p>
                        <p class="mono">
                          last answer {instant(data().screen_last_answered_at)} · policy{" "}
                          {data().policy_version ?? "unknown"}
                        </p>
                      </div>

                      <Show
                        when={data().rows.length > 0}
                        fallback={
                          <div class="empty">
                            <strong>Nothing is held.</strong>
                            {health.level === "ok"
                              ? " The screen is passing what it sees, and it answered recently — this is a genuinely empty queue."
                              : " But read the line above before treating that as calm: an empty queue with a screen that is not answering means nothing is being screened at all."}
                          </div>
                        }
                      >
                        <p class="lede">
                          {data().open} held
                          <Show when={data().overdue > 0}>
                            {" "}
                            · <strong>{data().overdue} past the deadline</strong>
                          </Show>
                        </p>
                        <div class="table-wrap">
                          <table>
                            <thead>
                              <tr>
                                <th scope="col">Surface</th>
                                <th scope="col">Subject</th>
                                <th scope="col">Verdict</th>
                                <th scope="col">Categories</th>
                                <th scope="col">Age</th>
                                <th scope="col">Due</th>
                                <th scope="col">
                                  <span class="sr-only">Decide</span>
                                </th>
                              </tr>
                            </thead>
                            <tbody>
                              <For each={data().rows}>
                                {(row) => (
                                  <tr class={row.overdue ? "overdue" : undefined}>
                                    <td>{surfaceLabel(row.surface)}</td>
                                    <td class="mono">
                                      {row.subject_id}
                                      <br />
                                      <span class="pill">{row.subject_kind}</span>
                                    </td>
                                    <td>
                                      <span
                                        class={`pill ${row.verdict === "unavailable" ? "danger" : "warn"}`}
                                      >
                                        {verdictLabel(row.verdict, row.failure_class)}
                                      </span>
                                    </td>
                                    <td>
                                      <Show
                                        when={row.categories.length > 0}
                                        fallback={<span class="reason">—</span>}
                                      >
                                        {row.categories.join(", ")}
                                      </Show>
                                    </td>
                                    <td title={instant(row.created_at)}>
                                      {ago(row.created_at, now)}
                                    </td>
                                    <td title={instant(row.due_at)}>
                                      <Show when={row.overdue} fallback={tierLabel(row.priority)}>
                                        <span class="pill danger">overdue</span>
                                      </Show>
                                    </td>
                                    <td>
                                      <a href={`/moderation/${row.submission_id}`}>Review</a>
                                    </td>
                                  </tr>
                                )}
                              </For>
                            </tbody>
                          </table>
                        </div>
                      </Show>
                    </>
                  );
                }}
              </Show>
            )}
          </Show>
        </Suspense>
      </Gate>
    </main>
  );
}
