// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { createAsync, query } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { ago, instant } from "~/format";
import { Gate, ReadFailure } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/appeals` — the appeals queue (D76), gated by `appeal.rule`.
 *
 * # The empty state says WHY, not "no results"
 *
 * D76 is ruled and **not in force**: the escrow-refusal branch is held, not landed, so nothing can
 * file an appeal yet. A blank table under a heading called "Appeals" would present an unbuilt
 * feature as a working one with nothing in it — which is exactly the shape somebody later reports
 * as "appeals are broken". The API sends the sentence and this page shows it.
 *
 * # Evidence is not on this page at all
 *
 * Not hidden, not truncated — absent. `appeal.rule` and `evidence.review` are separate capabilities
 * over separate data classes (D82, spec 019 FR-034), and the list projection carries no evidence
 * for any caller. The detail page is where the block appears, and only for a session holding both.
 */

const appealsQuery = query(async () => {
  "use server";
  const { appeals } = await import("~/server/staff");
  return appeals(100);
}, "appeals-queue");

export default function Appeals() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const appeals = createAsync(() => appealsQuery());
  const now = new Date();

  return (
    <main>
      <Title>Appeals — Ever Now admin</Title>
      <Gate session={session()} scope="appeal.rule" title="Appeals">
        <h1>Appeals</h1>
        {/* The standing banner. It reads identically on every appeal surface — a rule stated
            differently in two places is two rules. */}
        <div class="banner plain">
          <p>
            <strong>No appeal outcome moves money</strong> (D76 §3, D97 §2). Ruling records the
            outcome and, when upheld, discounts the seller's refusal rate. It does not reverse a
            refund, pay a seller, or re-charge a buyer — the money lane owns every one of those.
          </p>
        </div>

        <Suspense fallback={<p class="lede">Reading the queue…</p>}>
          <Show when={appeals()} keyed>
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
                {(data) => (
                  <Show
                    when={data().rows.length > 0}
                    fallback={
                      <div class="empty">
                        <strong>No appeals — and none can exist yet.</strong>
                        {data().why_empty}
                      </div>
                    }
                  >
                    <p class="lede">{data().open} open</p>
                    <div class="table-wrap">
                      <table>
                        <thead>
                          <tr>
                            <th scope="col">Seller</th>
                            <th scope="col">Slot</th>
                            <th scope="col">Buyer's reason for refusing</th>
                            <th scope="col">Filed</th>
                            <th scope="col">State</th>
                            <th scope="col">
                              <span class="sr-only">Open</span>
                            </th>
                          </tr>
                        </thead>
                        <tbody>
                          <For each={data().rows}>
                            {(row) => (
                              <tr>
                                <td class="mono">{row.seller_handle}</td>
                                <td class="mono">{row.slot_id}</td>
                                <td>{row.refusal_reason}</td>
                                <td title={instant(row.created_at)}>{ago(row.created_at, now)}</td>
                                <td>
                                  <span
                                    class={`pill ${row.state === "open" ? "warn" : row.state === "upheld" ? "good" : ""}`}
                                  >
                                    {row.state}
                                  </span>
                                </td>
                                <td>
                                  <a href={`/appeals/${row.id}`}>
                                    {row.state === "open" ? "Rule" : "Read"}
                                  </a>
                                </td>
                              </tr>
                            )}
                          </For>
                        </tbody>
                      </table>
                    </div>
                  </Show>
                )}
              </Show>
            )}
          </Show>
        </Suspense>
      </Gate>
    </main>
  );
}
