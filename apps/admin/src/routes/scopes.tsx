// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, createAsync, query, useSubmission } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { may, SCOPE_PURPOSE, SCOPES, type Scope } from "~/authority";
import { instant } from "~/format";
import { Gate, ReadFailure, Reason } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/scopes` — who holds what, and whether it actually works. Gated by `scope.grant`.
 *
 * # Every row shows the holder's 2FA state, and that is the point of the page
 *
 * A granted capability does nothing until the account holding it has a second factor enrolled
 * (D97). Without that column, granting one and watching nothing happen is a mystery — "I granted
 * it and it did not work" — and the natural next move is to grant it again, or a second one. The
 * `inert` pill answers the question before it is asked.
 *
 * # Self-grant is refused, and the page says so before the attempt
 *
 * Spec 019 US7 AC5: grant administration cannot self-grant. Without that refusal the holder of
 * `scope.grant` is one request away from all nine, and D26 §3's separation — the person doing
 * moderation is not automatically the person who can move money — collapses to a single hop. The
 * hand bootstrap is the only self-grant that exists, which is exactly why it is an out-of-band,
 * documented, audited act.
 *
 * # `refund.issue` is in the vocabulary and no route consumes it
 *
 * It is grantable and auditable because D26 §3 names it. Every refund path belongs to the money
 * lane. Saying so on the page it is granted from is better than letting somebody grant it and
 * wonder where the button is.
 */

const grantsQuery = query(async () => {
  "use server";
  const { grants } = await import("~/server/staff");
  return grants();
}, "scope-grants");

const changeScopeAction = action(async (form: FormData) => {
  "use server";
  const { changeScope } = await import("~/server/staff");
  const accountId = String(form.get("account_id") ?? "").trim();
  const scope = String(form.get("scope") ?? "").trim();
  const granted = form.get("granted") === "yes";
  const reason = String(form.get("reason") ?? "");
  if (accountId.length === 0 || scope.length === 0) {
    return { ok: false as const, message: "Name an account and a capability." };
  }
  try {
    const result = await changeScope(accountId, scope, granted, reason);
    return {
      ok: true as const,
      message: result.changed
        ? result.notice
        : `Nothing changed — that account already ${granted ? "held" : "did not hold"} ${scope}.`,
    };
  } catch (error) {
    return {
      ok: false as const,
      message:
        error instanceof Error && error.message.length > 0
          ? error.message
          : "The change was refused.",
    };
  }
}, "scope-change");

export default function Capabilities() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const grants = createAsync(() => grantsQuery());
  const changing = useSubmission(changeScopeAction);
  const allowed = () => may(session(), "scope.grant");

  return (
    <main>
      <Title>Capabilities — Ever Now admin</Title>
      <Gate session={session()} scope="scope.grant" title="Capabilities">
        <h1>Capabilities</h1>
        <p class="lede">
          Authority comes only from live grants — there is no staff role, no tier and no shortcut. A
          grant is <strong>inert</strong> until the account holding it has a second factor enrolled.
        </p>

        <Suspense fallback={<p class="lede">Reading the grants…</p>}>
          <Show when={grants()} keyed>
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
                    <Show
                      when={data().grants.length > 0}
                      fallback={
                        <div class="empty">
                          <strong>No grants exist.</strong>
                          The first one has no self-service writer — <code>scope.grant</code> is
                          implied by no other capability, so nobody can grant it without already
                          holding it. It is done by hand, once, with{" "}
                          <code>crates/db/bootstrap/staff_scope_bootstrap.sql</code>.
                        </div>
                      }
                    >
                      <section class="table-wrap" aria-label="Grants" tabindex="0">
                        <table>
                          <thead>
                            <tr>
                              <th scope="col">Account</th>
                              <th scope="col">Capability</th>
                              <th scope="col">State</th>
                              <th scope="col">Granted</th>
                              <th scope="col">Revoked</th>
                            </tr>
                          </thead>
                          <tbody>
                            <For each={data().grants}>
                              {(grant) => (
                                <tr>
                                  <td>
                                    {grant.email}
                                    <br />
                                    <span class="reason mono">{grant.account_id}</span>
                                  </td>
                                  <td class="mono">{grant.scope}</td>
                                  <td>
                                    <Show
                                      when={grant.revoked_at === null}
                                      fallback={<span class="pill">revoked</span>}
                                    >
                                      <Show
                                        when={grant.effective}
                                        fallback={
                                          <>
                                            <span class="pill warn">inert</span>
                                            <Reason>
                                              Granted, but this account has no second factor
                                              enrolled — so the capability does nothing yet.
                                            </Reason>
                                          </>
                                        }
                                      >
                                        <span class="pill good">live</span>
                                      </Show>
                                    </Show>
                                  </td>
                                  <td title={grant.granted_at}>
                                    {instant(grant.granted_at)}
                                    <br />
                                    <span class="reason mono">by {grant.granted_by}</span>
                                  </td>
                                  <td>
                                    <Show when={grant.revoked_at} fallback={<span>—</span>}>
                                      {instant(grant.revoked_at)}
                                      <br />
                                      <span class="reason mono">by {grant.revoked_by}</span>
                                    </Show>
                                  </td>
                                </tr>
                              )}
                            </For>
                          </tbody>
                        </table>
                      </section>
                      <p class="reason">
                        A revoked grant keeps its row, stamped — the history stays readable. The
                        sequence of grants and revocations is in <code>staff_audit</code>.
                      </p>
                    </Show>

                    <h2>Grant or revoke</h2>
                    <div class="banner plain">
                      <p>
                        <strong>You cannot change your own capabilities</strong> — grant
                        administration may not self-grant (spec 019 US7 AC5). Without that refusal
                        the holder of <code>scope.grant</code> is one request away from all nine.
                      </p>
                    </div>
                    <Show when={changing.result}>
                      {(outcome) => (
                        <div class={outcome().ok ? "banner good" : "banner danger"} role="alert">
                          <p>{outcome().message}</p>
                        </div>
                      )}
                    </Show>
                    <form method="post" action={changeScopeAction}>
                      <label class="field" for="grant-account">
                        <span>Account id (the ULID, not the address)</span>
                        <input
                          id="grant-account"
                          name="account_id"
                          type="text"
                          required
                          autocomplete="off"
                        />
                      </label>
                      <label class="field" for="grant-scope">
                        <span>Capability</span>
                        <select id="grant-scope" name="scope" required>
                          <For each={SCOPES}>
                            {(scope) => <option value={scope}>{scope}</option>}
                          </For>
                        </select>
                      </label>
                      <label class="field" for="grant-reason">
                        <span>Why — recorded in the audit, never inferred</span>
                        <textarea id="grant-reason" name="reason" />
                      </label>
                      <div class="actions">
                        <button
                          class="primary"
                          type="submit"
                          name="granted"
                          value="yes"
                          disabled={!allowed() || changing.pending}
                        >
                          Grant
                        </button>
                        <button
                          class="danger"
                          type="submit"
                          name="granted"
                          value="no"
                          disabled={!allowed() || changing.pending}
                        >
                          Revoke
                        </button>
                      </div>
                      <Show when={!allowed()}>
                        <Reason>
                          Your session can no longer act. Present your second factor again, or sign
                          in.
                        </Reason>
                      </Show>
                    </form>

                    <h2>What each capability is</h2>
                    <section class="table-wrap" aria-label="What each capability is" tabindex="0">
                      <table>
                        <thead>
                          <tr>
                            <th scope="col">Capability</th>
                            <th scope="col">What it admits</th>
                          </tr>
                        </thead>
                        <tbody>
                          <For each={SCOPES}>
                            {(scope: Scope) => (
                              <tr>
                                <td class="mono">{scope}</td>
                                <td>{SCOPE_PURPOSE[scope]}</td>
                              </tr>
                            )}
                          </For>
                        </tbody>
                      </table>
                    </section>
                    <p class="reason">
                      The vocabulary is closed in three places that cannot drift apart: this list,
                      the <code>Scope</code> enum, and a <code>CHECK</code> constraint on{" "}
                      <code>account_scope.scope</code>. Adding a tenth is a migration and an enum
                      variant, deliberately.
                    </p>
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
