// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, createAsync, query, useParams, useSubmission } from "@solidjs/router";
import { Show, Suspense } from "solid-js";

import { may } from "~/authority";
import { instant } from "~/format";
import { Gate, ReadFailure, Reason } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/accounts/{id}` — one account: its suspension, and its payout tier.
 *
 * # Two capabilities on one page, and they do not imply each other
 *
 * The page needs `account.suspend`. The payout-tier control needs `payout.promote`, and it is
 * drawn **only** when the API says this session holds it (`may_promote`) — because D26 §3's whole
 * argument is that the person doing enforcement is not automatically the person who can change
 * what a seller is paid. A greyed-out tier control for an enforcement-only holder would imply the
 * two travel together.
 *
 * # Suspension is not a soft state
 *
 * It refuses the money and action lanes — claims, bids, listing changes (D78 §2). Reading, the
 * dashboard and signing in stay open, because a suspended person must still be able to see what
 * happened and read the reason. The page says which is which before the button, since the natural
 * assumption is that "suspend" means "locked out".
 *
 * # The reason survives the lift
 *
 * Un-suspending also takes a reason, and neither reason is erased. "Why was this account suspended
 * in March" is a question the record has to answer after the suspension is over.
 */

const accountQuery = query(async (id: string) => {
  "use server";
  const { account } = await import("~/server/staff");
  return account(id);
}, "account-detail");

const suspendAction = action(async (form: FormData) => {
  "use server";
  const { setSuspended } = await import("~/server/staff");
  const id = String(form.get("id") ?? "");
  const suspended = form.get("suspended") === "yes";
  const reason = String(form.get("reason") ?? "");
  if (reason.trim().length === 0) {
    return {
      ok: false as const,
      message: "A reason is required in both directions — the person is entitled to know it.",
    };
  }
  try {
    const result = await setSuspended(id, suspended, reason);
    return { ok: true as const, message: result.notice };
  } catch (error) {
    return { ok: false as const, message: messageOf(error, "The change was refused.") };
  }
}, "account-suspend");

const tierAction = action(async (form: FormData) => {
  "use server";
  const { setPayoutTier } = await import("~/server/staff");
  const id = String(form.get("id") ?? "");
  const tier = Number(form.get("tier") ?? Number.NaN);
  const reason = String(form.get("reason") ?? "");
  if (!Number.isInteger(tier)) {
    return { ok: false as const, message: "Choose a tier." };
  }
  if (reason.trim().length === 0) {
    return {
      ok: false as const,
      message: "A tier change needs a reason — a faster payout is a decision somebody made.",
    };
  }
  try {
    const result = await setPayoutTier(id, tier, reason);
    return {
      ok: true as const,
      message: `Tier ${result.from} → ${result.to}. ${result.notice}`,
    };
  } catch (error) {
    return { ok: false as const, message: messageOf(error, "The tier change was refused.") };
  }
}, "account-payout-tier");

function messageOf(error: unknown, fallback: string): string {
  return error instanceof Error && error.message.length > 0 ? error.message : fallback;
}

export default function AccountDetail() {
  const params = useParams();
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const record = createAsync(() => accountQuery(params.id ?? ""));
  const suspending = useSubmission(suspendAction);
  const promoting = useSubmission(tierAction);
  const maySuspend = () => may(session(), "account.suspend");

  return (
    <main>
      <Title>Account — Ever Now admin</Title>
      <Gate session={session()} scope="account.suspend" title="Account">
        <p>
          <a href="/accounts">← Find another account</a>
        </p>

        <Suspense fallback={<p class="lede">Reading the account…</p>}>
          <Show when={record()} keyed>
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
                {(row) => (
                  <>
                    <h1>{row().handle ?? row().email}</h1>
                    <Show when={row().suspended}>
                      <div class="banner danger" role="alert">
                        <p>
                          <strong>Suspended</strong> {instant(row().suspended_at)} — “
                          {row().suspended_reason ?? "no reason recorded"}”
                        </p>
                      </div>
                    </Show>

                    <dl class="facts">
                      <dt>Account id</dt>
                      <dd class="mono">{row().id}</dd>
                      <dt>Address</dt>
                      <dd class="mono">{row().email}</dd>
                      <dt>Handle</dt>
                      <dd class="mono">{row().handle ?? "— (buys only; no handle claimed)"}</dd>
                      <dt>Joined</dt>
                      <dd>{instant(row().created_at)}</dd>
                      <dt>Payout tier</dt>
                      <dd>
                        <Show
                          when={row().payout_tier !== null}
                          fallback={<span class="reason">n/a — a tier belongs to a seller</span>}
                        >
                          <span class="pill">
                            {row().payout_tier} ·{" "}
                            {row().payout_tier === 0
                              ? "new"
                              : row().payout_tier === 1
                                ? "ID-verified"
                                : "proven"}
                          </span>
                        </Show>
                      </dd>
                      <Show when={row().suspended_by}>
                        <dt>Suspended by</dt>
                        <dd class="mono">{row().suspended_by}</dd>
                      </Show>
                    </dl>

                    <h2>{row().suspended ? "Lift the suspension" : "Suspend"}</h2>
                    <div class="banner plain">
                      <p>{row().enforcement_note}</p>
                    </div>
                    <Show when={suspending.result}>
                      {(outcome) => (
                        <div class={outcome().ok ? "banner good" : "banner danger"} role="alert">
                          <p>{outcome().message}</p>
                        </div>
                      )}
                    </Show>
                    <form method="post" action={suspendAction}>
                      <input type="hidden" name="id" value={row().id} />
                      <input
                        type="hidden"
                        name="suspended"
                        value={row().suspended ? "no" : "yes"}
                      />
                      <label class="field" for="suspend-reason">
                        <span>
                          Reason — required in both directions, and kept on the record after a lift
                        </span>
                        <textarea id="suspend-reason" name="reason" required />
                      </label>
                      <div class="actions">
                        <button
                          class={row().suspended ? "primary" : "danger"}
                          type="submit"
                          disabled={!maySuspend() || suspending.pending}
                        >
                          {row().suspended ? "Lift the suspension" : "Suspend this account"}
                        </button>
                      </div>
                      <Show when={!maySuspend()}>
                        <Reason>
                          Your session can no longer act. Present your second factor again, or sign
                          in.
                        </Reason>
                      </Show>
                    </form>

                    <h2>Payout tier</h2>
                    <Show
                      when={row().may_promote}
                      fallback={
                        <p class="reason">
                          {/* THE one reason, for the control that is not drawn at all. Not a greyed
                              button: a disabled control implies the two capabilities travel
                              together, and D26 §3 is the argument that they must not. */}
                          You do not hold payout.promote, so the tier cannot be changed from this
                          session. It is a separate capability from account.suspend on purpose.
                        </p>
                      }
                    >
                      <Show
                        when={row().handle !== null}
                        fallback={
                          <p class="reason">
                            This account has no handle, so it has no payout tier — a tier belongs to
                            a seller.
                          </p>
                        }
                      >
                        <Show when={promoting.result}>
                          {(outcome) => (
                            <div
                              class={outcome().ok ? "banner good" : "banner danger"}
                              role="alert"
                            >
                              <p>{outcome().message}</p>
                            </div>
                          )}
                        </Show>
                        <form method="post" action={tierAction}>
                          <input type="hidden" name="id" value={row().id} />
                          <label class="field" for="tier">
                            <span>Tier (D3's ladder — cumulative)</span>
                            <select id="tier" name="tier">
                              <option value="0" selected={row().payout_tier === 0}>
                                0 — new
                              </option>
                              <option value="1" selected={row().payout_tier === 1}>
                                1 — ID-verified
                              </option>
                              <option value="2" selected={row().payout_tier === 2}>
                                2 — proven
                              </option>
                            </select>
                          </label>
                          <label class="field" for="tier-reason">
                            <span>What was assessed</span>
                            <textarea id="tier-reason" name="reason" required />
                          </label>
                          <div class="actions">
                            <button class="primary" type="submit" disabled={promoting.pending}>
                              Set the tier
                            </button>
                          </div>
                        </form>
                      </Show>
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
