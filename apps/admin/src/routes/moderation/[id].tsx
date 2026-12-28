// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, createAsync, query, useParams, useSubmission } from "@solidjs/router";
import { Show, Suspense } from "solid-js";

import { may } from "~/authority";
import { instant, surfaceLabel, tierLabel, verdictLabel } from "~/format";
import { Gate, ReadFailure, Reason } from "~/gate";
import { deskState, sessionOf } from "~/session-query";

/**
 * `/moderation/{id}` — the content, the model's verdict, and the two decisions.
 *
 * # The content is rendered verbatim, as text, and never as markup
 *
 * A reviewer has to see exactly the bytes that were submitted, including the ones an HTML renderer
 * would swallow. Solid escapes text children by construction, and the `.verbatim` block preserves
 * whitespace — so a display name padded with zero-width characters, or a bio containing what looks
 * like a tag, reads as what it is.
 *
 * # Approving publishes the SUBMITTED bytes, not the live row
 *
 * The API takes the pending version under a lock and refuses anything superseded (spec 019 US3
 * AC5): file bio A, file bio B, approve A — A is refused, because approving it would publish B's
 * bytes under A's decision. This page surfaces that refusal rather than swallowing it.
 *
 * # Two surfaces approve into nothing, and the page says so
 *
 * A handle and a tag name are refused at submission rather than held, because a handle is an
 * address and a tag board is created by a payment. Approving one records the decision and unblocks
 * the submitter's retry; it publishes nothing by itself. The API's `notice` says this and is shown
 * verbatim, rather than being paraphrased into "published".
 */

const submissionQuery = query(async (id: string) => {
  "use server";
  const { submission } = await import("~/server/staff");
  return submission(id);
}, "moderation-submission");

const decideAction = action(async (form: FormData) => {
  "use server";
  const { decide } = await import("~/server/staff");
  const id = String(form.get("submission_id") ?? "");
  const approve = form.get("decision") === "approve";
  const reason = String(form.get("reason") ?? "");
  if (!approve && reason.trim().length === 0) {
    // Refused here as well as at the API. Not duplication for its own sake: a rejection with no
    // reason is a refusal the submitter cannot act on, and catching it before the round
    // trip keeps the half-written note in the textarea instead of losing it to a 422.
    return {
      ok: false as const,
      message:
        "A rejection needs a reason — the submitter is shown it, and a refusal they cannot act on is one they will simply retry.",
    };
  }
  try {
    const outcome = await decide(id, approve, reason);
    return { ok: true as const, message: outcome.notice };
  } catch (error) {
    return {
      ok: false as const,
      message:
        error instanceof Error && error.message.length > 0
          ? error.message
          : "The decision was refused.",
    };
  }
}, "moderation-decide");

export default function SubmissionReview() {
  const params = useParams();
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const record = createAsync(() => submissionQuery(params.id ?? ""));
  const deciding = useSubmission(decideAction);
  const allowed = () => may(session(), "moderation.review");

  return (
    <main>
      <Title>Review — Ever Now admin</Title>
      <Gate session={session()} scope="moderation.review" title="Submission">
        <p>
          <a href="/moderation">← Back to the queue</a>
        </p>

        <Suspense fallback={<p class="lede">Reading the submission…</p>}>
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
                    <h1>{surfaceLabel(row().surface)}</h1>
                    <p class="lede">
                      Submitted for <code>{row().subject_id}</code> ({row().subject_kind}) ·{" "}
                      {instant(row().created_at)}
                    </p>

                    <h2>What was submitted</h2>
                    <p class="verbatim">{row().content}</p>
                    <Reason>
                      Shown exactly as submitted — never rendered as markup, never linkified. A
                      reviewer has to see the bytes, including the ones a renderer would swallow.
                    </Reason>

                    <h2>What the screen said</h2>
                    <dl class="facts">
                      <dt>Verdict</dt>
                      <dd>
                        <span
                          class={`pill ${row().screen.verdict === "pass" ? "good" : row().screen.verdict === "unavailable" ? "danger" : "warn"}`}
                        >
                          {verdictLabel(row().screen.verdict, row().screen.failure_class)}
                        </span>
                      </dd>
                      <dt>Categories</dt>
                      <dd>
                        {row().screen.categories.length > 0
                          ? row().screen.categories.join(", ")
                          : "—"}
                      </dd>
                      <dt>Model</dt>
                      {/*
                        What ACTUALLY answered, which is not necessarily what was asked for.
                        Recording the requested slug would make an unexpected route invisible.
                      */}
                      <dd class="mono">
                        {row().screen.model}
                        <Show when={row().screen.provider}> · via {row().screen.provider}</Show>
                      </dd>
                      <dt>Policy</dt>
                      <dd class="mono">{row().screen.policy_version}</dd>
                      <dt>Answered</dt>
                      <dd>
                        {instant(row().screen.at)}
                        <Show when={row().screen.latency_ms !== null}>
                          {" "}
                          · {row().screen.latency_ms} ms
                        </Show>
                      </dd>
                      <dt>State</dt>
                      <dd>
                        <span class="pill">{row().state}</span>
                      </dd>
                      <Show when={row().review}>
                        {(review) => (
                          <>
                            <dt>Tier</dt>
                            <dd>
                              {tierLabel(review().priority ?? 1)}
                              <Show when={review().overdue}>
                                {" "}
                                · <span class="pill danger">overdue</span>
                              </Show>
                            </dd>
                            <dt>Due</dt>
                            <dd>{instant(review().due_at)}</dd>
                            <Show when={review().decided_at}>
                              <dt>Decided</dt>
                              <dd>
                                {instant(review().decided_at)} by{" "}
                                <span class="mono">{review().decided_by}</span>
                              </dd>
                              <dt>Reason recorded</dt>
                              <dd>{review().reason ?? "—"}</dd>
                            </Show>
                          </>
                        )}
                      </Show>
                    </dl>

                    <Show when={row().screen.verdict === "unavailable"}>
                      <div class="banner danger">
                        <p>
                          <strong>This was held by an outage, not by a category.</strong> The screen
                          could not answer ({row().screen.failure_class ?? "unclassified"}), and
                          under strict hold that holds the submission. The content itself has never
                          been assessed — read it on its merits.
                        </p>
                      </div>
                    </Show>

                    <h2>Decide</h2>
                    {/*
                      Outside the decidable branch, for the reason the appeal page records: a
                      decision settles the submission, so a confirmation rendered INSIDE that
                      branch vanishes at the exact moment it was earned, leaving the reviewer
                      reading "this version can no longer be decided" — which reads as a refusal
                      of the thing that just succeeded.
                    */}
                    <Show when={deciding.result}>
                      {(result) => (
                        <div class={result().ok ? "banner good" : "banner danger"} role="alert">
                          <p>{result().message}</p>
                        </div>
                      )}
                    </Show>
                    <Show
                      when={row().decidable}
                      fallback={
                        <div class="banner plain">
                          <p>
                            <Show
                              when={deciding.result?.ok}
                              fallback={
                                <>
                                  This version is <strong>{row().state}</strong> and can no longer
                                  be decided. A superseded version cannot be approved: doing so
                                  would publish the newer bytes under this decision.
                                </>
                              }
                            >
                              Decided. The outcome is above; this version cannot be decided twice.
                            </Show>
                          </p>
                        </div>
                      }
                    >
                      <form method="post" action={decideAction}>
                        <input type="hidden" name="submission_id" value={row().submission_id} />
                        <label class="field" for="decision-reason">
                          <span>
                            Reason — required to reject, recorded either way, and readable by the
                            submitter
                          </span>
                          <textarea id="decision-reason" name="reason" />
                        </label>
                        <div class="actions">
                          <button
                            class="primary"
                            type="submit"
                            name="decision"
                            value="approve"
                            disabled={!allowed() || deciding.pending}
                          >
                            Approve and publish
                          </button>
                          <button
                            class="danger"
                            type="submit"
                            name="decision"
                            value="reject"
                            disabled={!allowed() || deciding.pending}
                          >
                            Reject — keep held
                          </button>
                        </div>
                        <Show when={!allowed()}>
                          <Reason>
                            {/* The one reason. `Gate` above has already admitted the page, so this
                                only appears in the narrow window where the session lapsed while it
                                was open — which is exactly when a silent disabled button is worst. */}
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
