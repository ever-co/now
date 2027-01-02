// SPDX-License-Identifier: Apache-2.0
import { createAsync, query } from "@solidjs/router";
import { For, Show } from "solid-js";

import { hoursHref } from "~/pools/hours";
import { profilePath } from "~/site-origin";
import { applicantWords, canPay, hoursText, payHref } from "./application";

/** The trials a person asked for, in the Purchases view (spec 040 FR-020). */

export const loadSent = query(async () => {
  "use server";
  const { sentTrials } = await import("~/server/trials");
  return sentTrials();
}, "trials-sent");

/** Silent for an account that never asked for a trial. */
export function SentTrials() {
  const sent = createAsync(() => loadSent(), { deferStream: true });
  const now = new Date();
  return (
    <Show when={sent() === null || (sent()?.length ?? 0) > 0}>
      <section class="dash-panel" id="trials" data-testid="trials-sent">
        <h2>Trials</h2>
        <Show when={sent() === null}>
          <p class="dash-error" role="alert">
            Your trials could not be loaded. Reload the page to try again.
          </p>
        </Show>
        <ul class="dash-purchases">
          <For each={sent() ?? []}>
            {(application) => {
              const words = () => applicantWords(application, now);
              return (
                <li
                  class="dash-purchase"
                  data-trial={application.id}
                  data-trial-status={words().key}
                >
                  <p class="dash-purchase-line">
                    <a href={profilePath(application.seller)}>{application.seller}</a>
                    <span class="dash-amount">{hoursText(application.hours)}</span>
                    <span class="dash-quiet">{words().label}</span>
                  </p>
                  <p class="dash-note" data-trial-detail>
                    {words().detail}
                    <Show when={application.pool}>
                      {(pool) => (
                        <>
                          {" "}
                          <a href={hoursHref(pool().slot_id)}>See each day's hours</a>
                        </>
                      )}
                    </Show>
                  </p>
                  <Show when={canPay(application, now)}>
                    <p>
                      <a class="btn btn-primary" href={payHref(application.id)} data-trial-pay>
                        Pay the fee
                      </a>
                    </p>
                  </Show>
                </li>
              );
            }}
          </For>
        </ul>
      </section>
    </Show>
  );
}
