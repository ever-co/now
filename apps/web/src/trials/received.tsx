// SPDX-License-Identifier: Apache-2.0
import { action, createAsync, query, useSubmission } from "@solidjs/router";
import { For, Show } from "solid-js";

import { utcStamp } from "~/market/view";
import type { TrialDesk } from "~/server/trials";
import {
  applicantName,
  canCancel,
  canDecide,
  hoursText,
  sellerWords,
  TRIAL_LIMITS,
  type TrialApplication,
} from "./application";
import { decisionFrom } from "./decision";

/**
 * The trial requests a seller received (spec 040 FR-008, FR-016), drawn in the Sales view for a
 * seller who signs in as themselves and in the workspace console for a workspace's accounts.
 *
 * Everything an applicant wrote is rendered as text. Every control is a form on a server action, so
 * the panel works with no script, and the API decides who may use it.
 */

const loadReceived = query(async (kind: TrialDesk["kind"], id: string, before?: string) => {
  "use server";
  const { receivedTrials } = await import("~/server/trials");
  return receivedTrials({ kind, id }, before);
}, "trials-received");

const deskOf = (form: FormData): TrialDesk => ({
  kind: form.get("desk") === "workspace" ? "workspace" : "seller",
  id: String(form.get("scope") ?? ""),
});

const decideAction = action(async (form: FormData) => {
  "use server";
  const { decideTrial } = await import("~/server/trials");
  const decision = decisionFrom(form);
  if (!decision.ok) return decision;
  return decideTrial(deskOf(form), String(form.get("application") ?? ""), decision.body);
}, "trial-decide");

const cancelAction = action(async (form: FormData) => {
  "use server";
  const { cancelTrial } = await import("~/server/trials");
  return cancelTrial(deskOf(form), String(form.get("application") ?? ""));
}, "trial-cancel");

/** The hidden fields every form here carries: whose list, and which application. */
function Target(props: { desk: TrialDesk; application: string }) {
  return (
    <>
      <input type="hidden" name="desk" value={props.desk.kind} />
      <input type="hidden" name="scope" value={props.desk.id} />
      <input type="hidden" name="application" value={props.application} />
    </>
  );
}

/** What the applicant wrote. Their address is shown: applying tells them it will be. */
function Answers(props: { application: TrialApplication }) {
  const links = () => [
    ...(props.application.website ? [props.application.website] : []),
    ...props.application.repo_urls,
  ];
  return (
    <dl class="dash-facts">
      <div class="fact">
        <dt>From</dt>
        <dd>{props.application.work_email}</dd>
      </div>
      <div class="fact">
        <dt>Wants</dt>
        <dd class="trial-wants">{props.application.what_they_want_to_do}</dd>
      </div>
      <Show when={links().length > 0}>
        <div class="fact">
          <dt>Links</dt>
          <dd class="trial-links">
            <For each={links()}>
              {(link) => (
                <a href={link} rel="noopener noreferrer nofollow" target="_blank">
                  {link}
                </a>
              )}
            </For>
          </dd>
        </div>
      </Show>
      <Show when={props.application.tools.length > 0}>
        <div class="fact">
          <dt>Tools</dt>
          <dd>{props.application.tools.join(", ")}</dd>
        </div>
      </Show>
      <Show when={props.application.requested_members?.length}>
        <div class="fact">
          <dt>Asks for</dt>
          <dd>{props.application.requested_members?.map((handle) => `@${handle}`).join(", ")}</dd>
        </div>
      </Show>
    </dl>
  );
}

/** Approve, with the two choices an approval can need, and decline, with a reason. */
function Decide(props: { desk: TrialDesk; application: TrialApplication }) {
  const deciding = useSubmission(
    decideAction,
    ([form]) => form.get("application") === props.application.id,
  );
  const id = () => props.application.id;
  return (
    <div class="trial-decide">
      <form action={decideAction} method="post" class="dash-inline-form">
        <Target desk={props.desk} application={id()} />
        <input type="hidden" name="decision" value="approve" />
        <Show when={props.application.start_basis === "operator_slot"}>
          <label for={`trial-start-${id()}`}>
            Start, in UTC (leave it empty for the next free one)
          </label>
          <input id={`trial-start-${id()}`} name="start" type="datetime-local" />
        </Show>
        <Show when={props.application.free_mail}>
          <label class="dash-check">
            <input type="checkbox" name="free_mail" required />
            <span class="dash-check-text">
              Approve it although this address names no company
              <small class="field-hint">
                It is at a free mail provider, so one trial per company counts this address alone.
              </small>
            </span>
          </label>
        </Show>
        <button type="submit" disabled={deciding.pending}>
          Approve
        </button>
      </form>
      <form action={decideAction} method="post" class="dash-inline-form">
        <Target desk={props.desk} application={id()} />
        <input type="hidden" name="decision" value="decline" />
        <label for={`trial-reason-${id()}`}>Reason (optional, they read it)</label>
        <input
          id={`trial-reason-${id()}`}
          name="reason"
          type="text"
          autocomplete="off"
          maxlength={TRIAL_LIMITS.reason}
        />
        <button type="submit" disabled={deciding.pending}>
          Decline
        </button>
      </form>
      <Refused result={deciding.result} />
    </div>
  );
}

function Cancel(props: { desk: TrialDesk; application: TrialApplication }) {
  const cancelling = useSubmission(
    cancelAction,
    ([form]) => form.get("application") === props.application.id,
  );
  return (
    <div class="dash-cancel">
      <form action={cancelAction} method="post" class="dash-inline-form">
        <Target desk={props.desk} application={props.application.id} />
        <button type="submit" disabled={cancelling.pending}>
          Cancel this trial
        </button>
      </form>
      <p class="dash-quiet">The fee goes back to them and your time is free again.</p>
      <Refused result={cancelling.result} />
    </div>
  );
}

function Refused(props: { result: { readonly ok: boolean; readonly error?: string } | undefined }) {
  return (
    <Show when={props.result?.ok === false}>
      <p class="dash-error" role="alert">
        {props.result?.error}
      </p>
    </Show>
  );
}

function Request(props: {
  desk: TrialDesk;
  application: TrialApplication;
  canWrite: boolean;
  now: Date;
}) {
  const words = () => sellerWords(props.application, props.now);
  return (
    <li class="dash-sale" data-trial={props.application.id} data-trial-status={words().key}>
      <p class="dash-purchase-line">
        <strong>{applicantName(props.application)}</strong>
        <Show when={props.desk.kind === "workspace"}>
          <span>for @{props.application.seller}</span>
        </Show>
        <span class="dash-amount">{hoursText(props.application.hours)}</span>
        <span class="dash-quiet">{words().label}</span>
      </p>
      <p class="dash-note" data-trial-detail>
        {words().detail}
      </p>
      <details class="dash-details" open={canDecide(props.application, props.now)}>
        <summary>What they asked for, sent {utcStamp(props.application.created_at)}</summary>
        <Answers application={props.application} />
      </details>
      <Show when={props.canWrite && canDecide(props.application, props.now)}>
        <Decide desk={props.desk} application={props.application} />
      </Show>
      <Show when={props.canWrite && canCancel(props.application, props.now)}>
        <Cancel desk={props.desk} application={props.application} />
      </Show>
    </li>
  );
}

/**
 * The panel. Silent for a seller who offers no trial and never had a request: a heading over nothing
 * would announce a feature they did not turn on.
 */
export function TrialRequests(props: {
  desk: TrialDesk;
  /** Whether the seller offers a trial now, which makes an empty list worth a sentence. */
  offered: boolean;
  canWrite: boolean;
  before?: string | undefined;
  /** The same page, resumed at a cursor or, with `null`, at the newest. */
  pageHref: (before: string | null) => string;
}) {
  const page = createAsync(() => loadReceived(props.desk.kind, props.desk.id, props.before), {
    deferStream: true,
  });
  const now = new Date();
  const requests = () => page()?.applications ?? [];
  const shown = () =>
    page() === null || props.offered || requests().length > 0 || props.before !== undefined;
  return (
    <Show when={page() !== undefined && shown()}>
      <section class="dash-panel" id="trial-requests" data-testid="trial-requests">
        <h2>Trial requests</h2>
        <Show when={page() === null}>
          <p class="dash-error" role="alert">
            The trial requests could not be loaded. Reload the page to try again.
          </p>
        </Show>
        <Show when={page() !== null && requests().length === 0}>
          <p class="dash-note">
            Nobody has asked for a trial yet. Requests land here, and nothing is charged until you
            approve one and the applicant pays.
          </p>
        </Show>
        <Show when={requests().length > 0}>
          <ul class="dash-purchases">
            <For each={requests()}>
              {(application) => (
                <Request
                  desk={props.desk}
                  application={application}
                  canWrite={props.canWrite}
                  now={now}
                />
              )}
            </For>
          </ul>
        </Show>
        <Show when={page()?.next_before || props.before}>
          <p class="dash-note">
            <Show when={page()?.next_before}>
              {(cursor) => <a href={props.pageHref(cursor())}>Show older requests</a>}
            </Show>{" "}
            <Show when={props.before}>
              <a href={props.pageHref(null)}>Back to newest</a>
            </Show>
          </p>
        </Show>
      </section>
    </Show>
  );
}
