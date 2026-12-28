// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, createAsync, query, useParams, useSubmission } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { may } from "~/authority";
import { instant } from "~/format";
import { Gate, ReadFailure, Reason } from "~/gate";
import type { AppealDetail } from "~/server/staff";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/appeals/{id}` — one appeal: the filing, the evidence (if this session may see it), the ruling.
 *
 * # Three rules this page exists to keep visible
 *
 * 1. **No outcome moves money** (D76 §3, D97 §2). The banner is above the form, not below it, and
 *    it is the same sentence the API sends. There is no control here that could pay anybody: the
 *    ruling route holds no `MoneyCommand` and the appeal table has no amount column.
 * 2. **Evidence needs its own capability** (D82, spec 019 FR-034). Without `evidence.review` the
 *    block says which capability is missing rather than pretending the appeal has no evidence —
 *    "there is nothing here" and "you may not see what is here" are different facts, and a
 *    reviewer ruling on the second while believing the first would rule wrongly.
 * 3. **Evidence is an unverified assertion** (D87). Every link is labelled as submitted by the
 *    seller, carries the moment it was submitted, and is `rel="nofollow noreferrer"` — a link is
 *    not immutable, so what staff read may not be what was filed.
 */

const appealQuery = query(async (id: string) => {
  "use server";
  const { appeal } = await import("~/server/staff");
  return appeal(id);
}, "appeal-detail");

const ruleAction = action(async (form: FormData) => {
  "use server";
  const { ruleAppeal } = await import("~/server/staff");
  const id = String(form.get("id") ?? "");
  const outcome = form.get("outcome") === "upheld" ? "upheld" : "declined";
  const reason = String(form.get("reason") ?? "");
  if (reason.trim().length === 0) {
    return {
      ok: false as const,
      message: "A ruling needs a reason — the seller reads it whichever way it goes.",
    };
  }
  try {
    const result = await ruleAppeal(id, outcome, reason);
    return { ok: true as const, message: result.notice };
  } catch (error) {
    return {
      ok: false as const,
      message:
        error instanceof Error && error.message.length > 0
          ? error.message
          : "The ruling was refused.",
    };
  }
}, "appeal-rule");

export default function AppealPage() {
  const params = useParams();
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const record = createAsync(() => appealQuery(params.id ?? ""));
  const ruling = useSubmission(ruleAction);
  const allowed = () => may(session(), "appeal.rule");

  return (
    <main>
      <Title>Appeal — Ever Now admin</Title>
      <Gate session={session()} scope="appeal.rule" title="Appeal">
        <p>
          <a href="/appeals">← Back to appeals</a>
        </p>

        <Suspense fallback={<p class="lede">Reading the appeal…</p>}>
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
                    <h1>Appeal by {row().seller_handle}</h1>
                    <div class="banner plain">
                      <p>
                        <strong>No appeal outcome moves money</strong> (D76 §3, D97 §2). Upholding
                        this discounts the seller's refusal rate. It does not reverse the refund,
                        pay the seller, or re-charge the buyer.
                      </p>
                    </div>

                    <dl class="facts">
                      <dt>Slot</dt>
                      <dd class="mono">{row().slot_id}</dd>
                      <dt>Seller</dt>
                      <dd class="mono">{row().seller_handle}</dd>
                      <dt>Buyer</dt>
                      <dd class="mono">{row().buyer_account_id}</dd>
                      <dt>Refused because</dt>
                      <dd>{row().refusal_reason}</dd>
                      <dt>Filed</dt>
                      <dd>{instant(row().created_at)}</dd>
                      <dt>State</dt>
                      <dd>
                        <span
                          class={`pill ${row().state === "open" ? "warn" : row().state === "upheld" ? "good" : ""}`}
                        >
                          {row().state}
                        </span>
                      </dd>
                      <Show when={row().ruled_at}>
                        <dt>Ruled</dt>
                        <dd>
                          {instant(row().ruled_at)} by <span class="mono">{row().ruled_by}</span>
                        </dd>
                        <dt>Ruling reason</dt>
                        <dd>{row().ruling_reason ?? "—"}</dd>
                        <dt>Discounts refusal rate</dt>
                        <dd>{row().discounts_refusal ? "yes (D97 §2)" : "no"}</dd>
                      </Show>
                    </dl>

                    <h2>The seller's evidence</h2>
                    <EvidenceBlock evidence={row().evidence} />
                    <h2>Rule</h2>
                    {/*
                      The outcome banner sits OUTSIDE the open/closed branch, and that placement is
                      the fix for a real defect the e2e caught: a successful ruling closes the
                      appeal, so the branch that held the confirmation stopped rendering the
                      instant it was earned — and the reviewer was left reading "this appeal was
                      already upheld", which is the sentence for somebody ELSE's decision. The
                      confirmation has to outlive the state change it causes.
                    */}
                    <Show when={ruling.result}>
                      {(result) => (
                        <div class={result().ok ? "banner good" : "banner danger"} role="alert">
                          <p>{result().message}</p>
                        </div>
                      )}
                    </Show>
                    <Show
                      when={row().state === "open"}
                      fallback={
                        <div class="banner plain">
                          <p>
                            <Show
                              when={ruling.result?.ok}
                              fallback={
                                "This appeal was already " +
                                row().state +
                                ". A second ruling is refused rather than overwriting somebody's decision."
                              }
                            >
                              Ruled. The outcome is on the record above; a second ruling is refused
                              rather than overwriting it.
                            </Show>
                          </p>
                        </div>
                      }
                    >
                      <form method="post" action={ruleAction}>
                        <input type="hidden" name="id" value={row().id} />
                        <label class="field" for="ruling-reason">
                          <span>Reason — required either way; the seller reads it</span>
                          <textarea id="ruling-reason" name="reason" required />
                        </label>
                        <div class="actions">
                          <button
                            class="primary"
                            type="submit"
                            name="outcome"
                            value="upheld"
                            disabled={!allowed() || ruling.pending}
                          >
                            Uphold — the refusal was wrong
                          </button>
                          <button
                            type="submit"
                            name="outcome"
                            value="declined"
                            disabled={!allowed() || ruling.pending}
                          >
                            Decline — the refusal stands
                          </button>
                        </div>
                        <Show when={!allowed()}>
                          <Reason>
                            Your session can no longer act. Present your second factor again, or
                            sign in.
                          </Reason>
                        </Show>
                      </form>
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

/**
 * The evidence block — one of two shapes, chosen by whether this session holds
 * `evidence.review`.
 *
 * Two components rather than one with optional fields, mirroring the store split on the server
 * side: a single component reading `props.evidence.seller_statement` behind a runtime check is
 * one careless edit away from rendering material the session may not see, and TypeScript cannot
 * help once the fields exist on the type at all.
 */
function EvidenceBlock(props: { evidence: AppealDetail["evidence"] }) {
  const held = () => (props.evidence.held ? props.evidence : null);
  const withheld = () => (props.evidence.held ? null : props.evidence);
  return (
    <>
      <Show when={withheld()}>
        {(missing) => (
          <div class="banner warn">
            <p>
              {missing().label} It needs <code>{missing().missing_scope}</code>, which is a
              different capability from <code>appeal.rule</code> on purpose.
            </p>
            <p>This appeal may well have evidence attached — you are not being told it has none.</p>
          </div>
        )}
      </Show>
      <Show when={held()}>
        {(evidence) => (
          <>
            <div class="banner warn">
              <p>{evidence().label}</p>
            </div>
            <h3>Statement</h3>
            <p class="verbatim">{evidence().seller_statement}</p>
            <h3>Links</h3>
            <Show
              when={evidence().links.length > 0}
              fallback={<p class="reason">No links were submitted.</p>}
            >
              <ul>
                <For each={evidence().links}>
                  {(link) => (
                    <li>
                      {/*
                        `nofollow noreferrer` and a new tab: this URL was typed by a seller who is
                        arguing a case, so it is neither trusted nor endorsed, and the desk must
                        not leak its own URL to it as a referrer.
                      */}
                      <a
                        href={link.url_as_submitted}
                        rel="nofollow noreferrer external"
                        target="_blank"
                      >
                        {link.url_as_submitted}
                      </a>{" "}
                      <span class="pill warn">unverified</span>
                      <Reason>
                        Submitted {instant(link.submitted_at)}. Recorded as submitted — a link is
                        not immutable, so what you open may not be what was filed.
                      </Reason>
                    </li>
                  )}
                </For>
              </ul>
            </Show>
          </>
        )}
      </Show>
    </>
  );
}
