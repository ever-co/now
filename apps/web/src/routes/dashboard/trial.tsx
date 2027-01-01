// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import {
  action,
  createAsync,
  query,
  type RouteDefinition,
  redirect,
  useSearchParams,
  useSubmission,
} from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Show } from "solid-js";

import { moneyMinor, utcStamp } from "~/market/view";
import { profilePath } from "~/site-origin";
import {
  hoursText,
  requestHref,
  TRIAL_FIELDS,
  TRIAL_LIMITS,
  type TrialTerms,
} from "~/trials/application";
import "./dashboard.css";

/**
 * `/dashboard/trial?seller=` — asks a seller for a trial (spec 040 FR-003, FR-004).
 *
 * The terms come first: how long, when it would start, and the fee, which is charged only when the
 * seller approves and the applicant then pays. The address is not a field: it is the one the
 * applicant signed in with, which is the only proof it is theirs, and the page says the seller sees
 * it. A plain form on a server action, so it works with no script.
 */

const loadRequest = query(async (seller: string) => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  const { profileForSeller } = await import("~/server/profile");
  const { trialTerms } = await import("~/server/trials");
  const [account, terms, profile] = await Promise.all([
    currentAccount(),
    seller ? trialTerms(seller) : null,
    seller ? profileForSeller(seller).catch(() => null) : null,
  ]);
  const members = (profile?.members ?? []).flatMap((member) =>
    member.handle ? [{ handle: member.handle, name: member.display_name }] : [],
  );
  return { email: account?.email ?? null, terms, members };
}, "trial-request");

const applyAction = action(async (form: FormData) => {
  "use server";
  const { applyForTrial } = await import("~/server/trials");
  const sent = await applyForTrial(form);
  if (!sent.ok) return sent;
  throw redirect("/dashboard?view=purchases#trials");
}, "trial-apply");

const oneOf = (value: string | string[] | undefined) =>
  ((Array.isArray(value) ? value[0] : value) ?? "").replace(/^@/, "");

export const route = {
  preload: ({ location }) => void loadRequest(oneOf(location.query.seller)),
} satisfies RouteDefinition;

function Terms(props: { terms: TrialTerms }) {
  const fee = () => moneyMinor(props.terms.fee.amount_minor, props.terms.fee.currency);
  const seller = () => props.terms.seller;
  return (
    <dl class="dash-facts" data-testid="trial-terms">
      <div class="fact">
        <dt>Length</dt>
        <dd>{hoursText(props.terms.hours)}</dd>
      </div>
      <div class="fact">
        <dt>Starts</dt>
        <dd>
          <Show
            when={props.terms.starts_at}
            fallback={`${seller()} has no free start in the next 14 days. You can still ask.`}
          >
            {(at) => <>{utcStamp(at())}, or later if someone books first</>}
          </Show>
        </dd>
      </div>
      <div class="fact">
        <dt>Fee</dt>
        <dd>
          {fee()}, charged only if {seller()} approves and you then pay. It is not refundable,
          unless {seller()} cancels the trial before it starts.
        </dd>
      </div>
      <div class="fact">
        <dt>Answer</dt>
        <dd>
          Within {props.terms.decide_within_days} days. You then have {props.terms.pay_within_hours}{" "}
          hours to pay.
        </dd>
      </div>
    </dl>
  );
}

export default function TrialRequestPage() {
  const [params] = useSearchParams();
  const seller = () => oneOf(params.seller);
  const request = createAsync(() => loadRequest(seller()), { deferStream: true });
  const sending = useSubmission(applyAction);
  /** What was typed, put back after a refusal when no script kept it on the page. */
  const typed = (name: string) => String(sending.input?.[0]?.get(name) ?? "");
  const refusal = () => {
    const { result } = sending;
    return result && !result.ok ? result.error : null;
  };

  return (
    <main class="dash">
      <Title>Ask for a trial · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Show when={request()}>
        {(loaded) => (
          <Show
            when={loaded().terms}
            fallback={
              <>
                <HttpStatusCode code={404} />
                <h1>No trial here</h1>
                <p>
                  {seller() ? `${seller()} offers no trial right now.` : "No seller was named."}{" "}
                  <a href="/hire">See everyone for hire</a>
                </p>
              </>
            }
          >
            {(terms) => (
              <>
                <h1>Ask {terms().seller} for a trial</h1>
                <p class="dash-sub">
                  <a href={profilePath(terms().seller)}>See their page</a>
                </p>
                <section class="dash-panel">
                  <h2>What you get</h2>
                  <Terms terms={terms()} />
                </section>

                <section class="dash-panel">
                  <h2>Your request</h2>
                  <Show when={loaded().email === null}>
                    <HttpStatusCode code={401} />
                    <p>
                      <a href={`/login?next=${encodeURIComponent(requestHref(terms().seller))}`}>
                        Sign in
                      </a>{" "}
                      with your work e-mail to ask for it. {terms().seller} sees which company is
                      asking from that address, and each company gets one trial.
                    </p>
                  </Show>
                  <Show when={terms().paused}>
                    <p class="dash-callout" role="status">
                      {terms().seller} is not taking new work right now, so a request cannot be
                      sent.
                    </p>
                  </Show>
                  <Show when={loaded().email !== null && !terms().paused}>
                    <p class="dash-note">
                      You ask as {loaded().email}. {terms().seller} sees this address and what you
                      write here. Nobody else does.
                    </p>
                    <Show when={terms().intake}>
                      {(intake) => (
                        <p class="dash-note">
                          {terms().seller} asks you to bring: {intake()}
                        </p>
                      )}
                    </Show>
                    <form action={applyAction} method="post" class="dash-form trial-request">
                      <input type="hidden" name={TRIAL_FIELDS.seller} value={terms().seller} />
                      <span class="field">
                        <label for="trial-wants">What do you want done?</label>
                        <textarea
                          id="trial-wants"
                          name={TRIAL_FIELDS.wants}
                          rows={6}
                          maxlength={TRIAL_LIMITS.wants}
                          required
                        >
                          {typed(TRIAL_FIELDS.wants)}
                        </textarea>
                      </span>
                      <span class="field">
                        <label for="trial-company">Company (optional)</label>
                        <input
                          id="trial-company"
                          name={TRIAL_FIELDS.company}
                          type="text"
                          autocomplete="organization"
                          maxlength={TRIAL_LIMITS.company}
                          value={typed(TRIAL_FIELDS.company)}
                        />
                      </span>
                      <span class="field">
                        <label for="trial-website">Website (optional)</label>
                        <input
                          id="trial-website"
                          name={TRIAL_FIELDS.website}
                          type="text"
                          inputmode="url"
                          autocomplete="url"
                          placeholder="acme.example"
                          value={typed(TRIAL_FIELDS.website)}
                        />
                      </span>
                      <span class="field">
                        <label for="trial-repos">Repositories (optional)</label>
                        <textarea
                          id="trial-repos"
                          name={TRIAL_FIELDS.repos}
                          rows={2}
                          aria-describedby="trial-repos-hint"
                        >
                          {typed(TRIAL_FIELDS.repos)}
                        </textarea>
                        <small id="trial-repos-hint" class="field-hint">
                          Up to {TRIAL_LIMITS.repos} addresses, one per line.
                        </small>
                      </span>
                      <span class="field">
                        <label for="trial-tools">Tools you use (optional)</label>
                        <input
                          id="trial-tools"
                          name={TRIAL_FIELDS.tools}
                          type="text"
                          autocomplete="off"
                          placeholder="rust, postgres"
                          aria-describedby="trial-tools-hint"
                          value={typed(TRIAL_FIELDS.tools)}
                        />
                        <small id="trial-tools-hint" class="field-hint">
                          Up to {TRIAL_LIMITS.tools}, with commas between them.
                        </small>
                      </span>
                      <Show when={loaded().members.length > 0}>
                        <fieldset class="dash-links">
                          <legend>Who you would like to work with (optional)</legend>
                          <For each={loaded().members}>
                            {(member) => (
                              <label class="dash-check">
                                <input
                                  type="checkbox"
                                  name={TRIAL_FIELDS.member}
                                  value={member.handle}
                                />
                                <span class="dash-check-text">{member.name}</span>
                              </label>
                            )}
                          </For>
                        </fieldset>
                      </Show>
                      <button type="submit" disabled={sending.pending}>
                        {sending.pending ? "Sending…" : "Send the request"}
                      </button>
                      <p class="dash-quiet">Nothing is charged for asking.</p>
                    </form>
                    <Show when={refusal()}>
                      {(message) => (
                        <p class="dash-error" role="alert" data-testid="trial-refusal">
                          {message()}
                        </p>
                      )}
                    </Show>
                  </Show>
                </section>
              </>
            )}
          </Show>
        )}
      </Show>
    </main>
  );
}
