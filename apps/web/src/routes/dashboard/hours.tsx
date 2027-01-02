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
import { For, Match, Show, Switch } from "solid-js";

import { viewHref } from "~/dashboard/summary";
import {
  boughtState,
  hoursFacts,
  hoursHref,
  hoursText,
  moneyBackLine,
  type PurchaseUsage,
} from "~/pools/hours";
import { profilePath } from "~/site-origin";
import "./dashboard.css";

/**
 * `/dashboard/hours?purchase=` — the hours of one purchase, as its buyer reads them (spec 039 FR-025):
 * how many were bought, used and returned, what was done each day, and the two things a buyer can ask
 * for while they are used.
 *
 * Plain forms on server actions, so both work with no script.
 */

const loadHours = query(async (slot: string) => {
  "use server";
  const { currentAccount } = await import("~/server/session");
  const { purchaseUsage } = await import("~/server/hours");
  const account = await currentAccount();
  if (!account) return { state: "signed-out" as const };
  const answer = await purchaseUsage(slot).catch(() => null);
  if (!answer) return { state: "refused" as const, code: "unreachable" };
  if (answer.ok) return { state: "read" as const, buyer: account.id, usage: answer.value };
  return { state: "refused" as const, code: answer.code ?? null };
}, "purchase-hours");

const moneyBackAction = action(async (form: FormData) => {
  "use server";
  const { askMoneyBack } = await import("~/server/hours");
  const slot = String(form.get("slot") ?? "");
  const asked = await askMoneyBack(slot);
  if (!asked.ok) return asked;
  throw redirect(hoursHref(slot));
}, "money-back");

const reportAction = action(async (form: FormData) => {
  "use server";
  const { disputeSlot } = await import("~/server/my");
  const slot = String(form.get("slot") ?? "");
  const note = String(form.get("note") ?? "").trim();
  const told = await disputeSlot(slot, String(form.get("buyer") ?? ""), note || null);
  if (!told.ok) return told;
  throw redirect(hoursHref(slot));
}, "report-hours");

const oneOf = (value: string | string[] | undefined) =>
  (Array.isArray(value) ? value[0] : value) ?? "";

export const route = {
  preload: ({ location }) => void loadHours(oneOf(location.query.purchase)),
} satisfies RouteDefinition;

type Refused = { readonly ok: false; readonly error: string } | { readonly ok: true } | undefined;

function Refusal(props: { result: Refused }) {
  const message = () => (props.result && !props.result.ok ? props.result.error : null);
  return (
    <Show when={message()}>
      {(said) => (
        <p class="dash-error" role="alert">
          {said()}
        </p>
      )}
    </Show>
  );
}

function MoneyBackPanel(props: { usage: PurchaseUsage }) {
  const asking = useSubmission(moneyBackAction);
  const line = () => moneyBackLine(props.usage);
  return (
    <Show when={line()}>
      {(said) => (
        <section class="dash-panel" data-money-back={props.usage.money_back.state}>
          <h2>{props.usage.trial ? "The fee" : "Unused hours"}</h2>
          <p class="dash-note">
            {said()}
            <Show when={props.usage.money_back.state === "available"}>
              {" "}
              Returning them ends the purchase: no more hours can be used after it.
            </Show>
          </p>
          <Show when={props.usage.money_back.state === "available"}>
            <form action={moneyBackAction} method="post" class="dash-form">
              <input type="hidden" name="slot" value={props.usage.slot_id} />
              <button type="submit" disabled={asking.pending}>
                {asking.pending ? "Asking…" : "Return my unused hours"}
              </button>
            </form>
          </Show>
          <Refusal result={asking.result} />
        </section>
      )}
    </Show>
  );
}

function ReportPanel(props: { usage: PurchaseUsage; buyer: string }) {
  const telling = useSubmission(reportAction);
  return (
    <Show when={props.usage.can_report}>
      <section class="dash-panel" data-report-hours>
        <h2>Did you get these hours?</h2>
        <p class="dash-note">
          If {props.usage.seller} did not give you hours that are counted here, tell us. No more
          hours are counted and the seller is paid nothing more until we have answered. This is
          about time not given, never about how good the work was.
        </p>
        <form action={reportAction} method="post" class="dash-form hours-report">
          <input type="hidden" name="slot" value={props.usage.slot_id} />
          <input type="hidden" name="buyer" value={props.buyer} />
          <span class="field">
            <label for="hours-note">What happened? (links allowed)</label>
            <textarea id="hours-note" name="note" rows={3} required />
          </span>
          <button type="submit" disabled={telling.pending}>
            {telling.pending ? "Sending…" : "Tell us the time was not given"}
          </button>
        </form>
        <Refusal result={telling.result} />
      </section>
    </Show>
  );
}

function Days(props: { usage: PurchaseUsage }) {
  return (
    <section class="dash-panel">
      <h2>Each day</h2>
      <Show
        when={props.usage.days.length > 0}
        fallback={
          <p class="dash-note">
            No day has been counted yet. A day appears here once the seller's report of it is final.
          </p>
        }
      >
        <section class="dash-scroll" tabindex="0" aria-label="Hours used each day">
          <table class="dash-table hours-days" aria-label="Hours used each day">
            <thead>
              <tr>
                <th scope="col">Day</th>
                <th scope="col">Used</th>
                <th scope="col">What was done</th>
              </tr>
            </thead>
            <tbody>
              <For each={props.usage.days}>
                {(day) => (
                  <tr>
                    <td class="hours-day">{day.billing_day}</td>
                    <td class="hours-used">{hoursText(day.minutes)}</td>
                    <td>{day.work_summary ?? "The seller wrote nothing for this day."}</td>
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </section>
      </Show>
    </section>
  );
}

function Hours(props: { usage: PurchaseUsage; buyer: string }) {
  const state = () => boughtState(props.usage, new Date());
  return (
    <>
      <h1>
        Your {props.usage.trial ? "trial" : "hours"} with {props.usage.seller}
      </h1>
      <p class="dash-sub hours-links">
        <a href={viewHref("purchases")}>All your purchases</a>
        <a href={profilePath(props.usage.seller)}>See their page</a>
      </p>
      <section class="dash-panel" data-hours-state={state().key}>
        <h2>{state().label}</h2>
        <p class="dash-note">{state().detail}</p>
        <dl class="dash-facts">
          <For each={hoursFacts(props.usage)}>
            {(fact) => (
              <div class="fact">
                <dt>{fact.label}</dt>
                <dd class="hours-fact">{fact.value}</dd>
              </div>
            )}
          </For>
        </dl>
      </section>
      <Days usage={props.usage} />
      <MoneyBackPanel usage={props.usage} />
      <ReportPanel usage={props.usage} buyer={props.buyer} />
    </>
  );
}

/** The purchase may well exist: nothing is said about it that was not read. */
function NotLoaded() {
  return (
    <>
      <HttpStatusCode code={503} />
      <h1>Your hours</h1>
      <p class="dash-error" role="alert">
        Your hours could not be loaded. Nothing about your purchase has changed. Reload the page to
        try again.
      </p>
      <p>
        <a href={viewHref("purchases")}>All your purchases</a>
      </p>
    </>
  );
}

const NO_HOURS_CODES: readonly string[] = ["unknown_purchase", "not_a_pool"];

/** What a buyer reads in place of hours, when the purchase has none to show. */
function NoHours(props: { code: string | null }) {
  const isBlock = () => props.code === "not_a_pool";
  return (
    <>
      <HttpStatusCode code={404} />
      <h1>No hours here</h1>
      <p>
        {isBlock()
          ? "This purchase is one block of time, so its hours are not counted."
          : "You have no purchase at this address."}{" "}
        <a href={viewHref("purchases")}>All your purchases</a>
      </p>
    </>
  );
}

export default function HoursPage() {
  const [params] = useSearchParams();
  const slot = () => oneOf(params.purchase);
  const loaded = createAsync(() => loadHours(slot()), { deferStream: true });
  const read = () => {
    const answer = loaded();
    return answer?.state === "read" ? answer : null;
  };
  const refusal = () => {
    const answer = loaded();
    return answer?.state === "refused" ? { code: answer.code } : null;
  };
  const hasNone = () => {
    const refused = refusal();
    return refused && NO_HOURS_CODES.includes(refused.code ?? "") ? refused : null;
  };
  return (
    <main class="dash">
      <Title>Your hours · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Switch>
        <Match when={read()}>
          {(answer) => <Hours usage={answer().usage} buyer={answer().buyer} />}
        </Match>
        <Match when={hasNone()}>{(answer) => <NoHours code={answer().code} />}</Match>
        <Match when={refusal()}>
          <NotLoaded />
        </Match>
        <Match when={loaded()?.state === "signed-out"}>
          <HttpStatusCode code={401} />
          <h1>Your hours</h1>
          <p>
            <a href={`/login?next=${encodeURIComponent(hoursHref(slot()))}`}>Sign in</a> to see the
            hours you bought.
          </p>
        </Match>
      </Switch>
    </main>
  );
}
