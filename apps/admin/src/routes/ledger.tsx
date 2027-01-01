// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { createAsync, query, useLocation } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { instant, money } from "~/format";
import { Gate, ReadFailure } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/ledger` — the money record, read-only, gated by `ledger.read`.
 *
 * # There is no control on this page that could write
 *
 * Not a disabled one — none at all. The ledger is append-only in the database (`UPDATE` and
 * `DELETE` raise), a correction is a compensating entry posted by the money lane, and a button
 * here that looked like it could adjust something would be a lie about what this capability is.
 * `ledger.read` reads.
 *
 * # The filters are a GET, deliberately
 *
 * A filtered view is a thing somebody pastes into a ticket, so it has to be a URL. The form
 * submits with `method="get"`, which means it also works with no JavaScript and produces a
 * shareable address rather than a piece of client state.
 *
 * A malformed `since` is refused by the API rather than ignored. That matters more than it looks:
 * silently dropping the filter would answer with the WHOLE ledger under a heading that says it was
 * filtered — the wrong direction for a page somebody reads to decide whether money moved.
 */

const ledgerQuery = query(async (reference: string, since: string) => {
  "use server";
  const { ledger } = await import("~/server/staff");
  return ledger({
    ...(reference.length > 0 ? { reference } : {}),
    ...(since.length > 0 ? { since } : {}),
  });
}, "ledger-entries");

export default function Ledger() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const location = useLocation();
  const reference = () =>
    typeof location.query.reference === "string" ? location.query.reference : "";
  const since = () => (typeof location.query.since === "string" ? location.query.since : "");
  const entries = createAsync(() => ledgerQuery(reference(), since()));

  return (
    <main>
      <Title>Ledger — Ever Now admin</Title>
      <Gate session={session()} scope="ledger.read" title="Ledger">
        <h1>Ledger</h1>
        <p class="lede">
          Every entry, newest first, with its postings. Double-entry: the postings of one entry sum
          to zero, and the entries are hash-chained so an altered history does not verify.
        </p>

        <form method="get" class="row-form">
          <label class="field" for="ledger-reference">
            <span>Reference contains</span>
            <input
              id="ledger-reference"
              name="reference"
              type="search"
              value={reference()}
              placeholder="auction:01J…"
            />
          </label>
          <label class="field" for="ledger-since">
            <span>Since (RFC 3339)</span>
            <input
              id="ledger-since"
              name="since"
              type="text"
              value={since()}
              placeholder="2026-09-01T00:00:00Z"
            />
          </label>
          <div class="actions">
            <button type="submit">Filter</button>
            <Show when={reference().length > 0 || since().length > 0}>
              <a href="/ledger">Clear</a>
            </Show>
          </div>
        </form>

        <Suspense fallback={<p class="lede">Reading the ledger…</p>}>
          <Show when={entries()} keyed>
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
                  <>
                    <div class="banner plain">
                      <p>{data().notice}</p>
                    </div>
                    <Show
                      when={data().entries.length > 0}
                      fallback={
                        <div class="empty">
                          <strong>No entries match.</strong>
                          {reference().length > 0 || since().length > 0
                            ? " The filter is applied — clear it to see whether the ledger has entries at all."
                            : " The ledger is empty in this deployment; nothing has moved money yet."}
                        </div>
                      }
                    >
                      <section class="table-wrap" aria-label="Ledger entries" tabindex="0">
                        <table>
                          <thead>
                            <tr>
                              <th scope="col">When</th>
                              <th scope="col">Kind</th>
                              <th scope="col">Reference</th>
                              <th scope="col">Postings</th>
                              <th scope="col">Entry</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={data().entries}>
                              {(entry) => (
                                <tr>
                                  <td title={entry.occurred_at}>{instant(entry.occurred_at)}</td>
                                  <td>{entry.kind}</td>
                                  <td class="mono">{entry.reference ?? "—"}</td>
                                  <td>
                                    <table>
                                      <tbody>
                                        <For each={entry.postings}>
                                          {(posting) => (
                                            <tr>
                                              <td class="mono">{posting.account}</td>
                                              <td>
                                                <span class="pill">{posting.account_kind}</span>
                                              </td>
                                              <td class="num">
                                                {money(posting.amount_minor, posting.currency)}
                                              </td>
                                            </tr>
                                          )}
                                        </For>
                                      </tbody>
                                    </table>
                                  </td>
                                  <td class="mono">
                                    {entry.ulid}
                                    <br />
                                    {/* The chain hash, truncated for the column but complete in the
                                        title: it is what a verification run compares. */}
                                    <span class="reason" title={entry.hash}>
                                      {entry.hash.slice(0, 16)}…
                                    </span>
                                  </td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </section>
                    </Show>
                  </>
                )}
              </Show>
            )}
          </Show>
        </Suspense>
      </Gate>
    </main>
  );
}
