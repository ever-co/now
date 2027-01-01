// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useSearchParams } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Show } from "solid-js";

import "~/checkout/checkout.css";
import { renderTrialCheckout } from "~/checkout/view";
import { moneyMinor } from "~/market/view";
import { applicantWords, canPay, hoursText, payHref, startText } from "~/trials/application";

/**
 * `/pay/trial?application=` — where an approved applicant pays a trial's fee (spec 040 FR-011).
 *
 * Runtime-free like the other payment pages (`routes-runtime.ts`), so its policy needs no inline
 * script. It reads the applicant's own applications, so the address shows nothing to anybody else:
 * an application that is not theirs and one that does not exist get the same answer.
 */

const loadTrialCheckout = query(async (id: string) => {
  "use server";
  const { checkoutPosture } = await import("~/server/checkout");
  const { currentAccount } = await import("~/server/session");
  const { sentTrials } = await import("~/server/trials");
  const [posture, account] = await Promise.all([checkoutPosture(), currentAccount()]);
  const sent = account === null ? [] : await sentTrials();
  return {
    element: posture.element,
    tos: posture.tos,
    privacy: posture.privacy,
    signedIn: account !== null,
    unread: sent === null,
    application: sent?.find((application) => application.id === id) ?? null,
  };
}, "checkout-trial");

const oneOf = (value: string | string[] | undefined) =>
  (Array.isArray(value) ? value[0] : value) ?? "";

export const route = {
  preload: ({ location }) => void loadTrialCheckout(oneOf(location.query.application)),
} satisfies RouteDefinition;

const YOUR_TRIALS = "/dashboard?view=purchases#trials";

export default function PayTrialPage() {
  const [params] = useSearchParams();
  const id = () => oneOf(params.application);
  const checkout = createAsync(() => loadTrialCheckout(id()), { deferStream: true });
  const now = new Date();
  const payable = () => {
    const application = checkout()?.application;
    return application && canPay(application, now) ? application : null;
  };

  return (
    <main class="checkout-page">
      <Title>Pay the trial fee · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="Pay the verification fee of a trial its seller approved. The amount, the start and the refund terms are shown before anything is charged."
      />

      <Show when={checkout()}>
        {(state) => (
          <>
            <Show when={!state().signedIn}>
              <HttpStatusCode code={401} />
              <h1>Pay the trial fee</h1>
              <p class="checkout-lede">
                <a href={`/login?next=${encodeURIComponent(payHref(id()))}`}>Sign in</a> with the
                address you applied with. Only the person who applied can pay for a trial.
              </p>
            </Show>

            <Show when={state().signedIn && state().application === null}>
              <HttpStatusCode code={state().unread ? 503 : 404} />
              <h1>Pay the trial fee</h1>
              <p class="checkout-lede">
                {state().unread
                  ? "Your trials could not be loaded. Nothing was charged. Reload the page to try again."
                  : "This is not one of the trials you applied for."}{" "}
                <a href={YOUR_TRIALS}>Your trials</a>
              </p>
            </Show>

            <Show when={payable() === null && state().application}>
              {(application) => (
                <>
                  <h1>
                    {applicantWords(application(), now).label}: {application().seller}'s trial
                  </h1>
                  <p class="checkout-lede">
                    {applicantWords(application(), now).detail}{" "}
                    <a href={YOUR_TRIALS}>Your trials</a>
                  </p>
                </>
              )}
            </Show>

            <Show when={payable()}>
              {(application) => (
                <>
                  <h1>Your trial with {application().seller}</h1>
                  <p class="checkout-lede">
                    {application().seller} approved it: {hoursText(application().hours)} for a{" "}
                    {moneyMinor(
                      application().fee?.amount_minor ?? 0,
                      application().fee?.currency ?? "USD",
                    )}{" "}
                    fee. {startText(application())}
                    <Show when={application().valid_days}>
                      {(days) => (
                        <>
                          {" "}
                          You can use the hours for {days()} days from then. Hours not used by then
                          expire.
                        </>
                      )}
                    </Show>
                  </p>
                  <Show
                    when={state().element}
                    fallback={
                      <p class="checkout-status">
                        Cards are not accepted here yet, so this trial cannot be paid. Nothing was
                        charged. <a href={YOUR_TRIALS}>Your trials</a>
                      </p>
                    }
                  >
                    <div
                      innerHTML={renderTrialCheckout(
                        {
                          kind: "trial",
                          tos: state().tos,
                          privacy: state().privacy,
                          signedIn: true,
                          hidden: false,
                          doneUrl: YOUR_TRIALS,
                        },
                        application().id,
                      )}
                    />
                    <script src="/checkout.js" defer />
                  </Show>
                </>
              )}
            </Show>
          </>
        )}
      </Show>
    </main>
  );
}
