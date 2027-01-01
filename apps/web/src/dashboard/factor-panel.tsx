// SPDX-License-Identifier: Apache-2.0
import { action, useSubmission } from "@solidjs/router";
import { createEffect, ErrorBoundary, For, lazy, Show, Suspense } from "solid-js";

import { codesLeft, type SecondFactorState, setupKey } from "~/dashboard/workspace";

// Load the encoder only for the one-time setup screen.
const FactorQr = lazy(() => import("./factor-qr"));

const field = (form: FormData, name: string) => String(form.get(name) ?? "").trim();

/** Begins the enrolment. The current code travels only when a live factor is being replaced. */
export const factorEnrolAction = action(async (form: FormData) => {
  "use server";
  const { enrolSecondFactor } = await import("~/server/workspace");
  return enrolSecondFactor(field(form, "code"));
}, "second-factor-enrol");

/** Completes it: a live code, and the person's word that the recovery codes are saved. */
export const factorConfirmAction = action(async (form: FormData) => {
  "use server";
  const { confirmSecondFactor } = await import("~/server/workspace");
  return confirmSecondFactor(field(form, "code"), form.get("saved") === "on");
}, "second-factor-confirm");

/** Spends one recovery code: the factor is turned off, to be set up again. */
export const factorRecoverAction = action(async (form: FormData) => {
  "use server";
  const { recoverSecondFactor } = await import("~/server/workspace");
  const code = field(form, "recovery");
  if (!code) return { ok: false as const, error: "Enter one of your recovery codes." };
  return recoverSecondFactor(code);
}, "second-factor-recover");

/** The panel. `state` is what the workspace overview says about this person's factor. */
export function FactorPanel(props: { state: SecondFactorState | undefined }) {
  const enrolled = useSubmission(factorEnrolAction);
  const confirmed = useSubmission(factorConfirmAction);
  const recovered = useSubmission(factorRecoverAction);
  /** The codes left, when the overview says: absent on an API that does not count them. */
  const left = () => props.state?.recovery_codes_left;
  const has = () => props.state?.enrolled === true;
  const unavailable = () => props.state?.available === false;
  createEffect(() => {
    if (confirmed.result?.ok && enrolled.result?.ok) enrolled.clear();
  });
  return (
    <section class="dash-panel" id="workspace-factor" data-testid="workspace-factor">
      <div class="workspace-heading">
        <h2>Two-factor authentication</h2>
        <span class="workspace-status" data-state={has() ? "On" : "Off"}>
          {has() ? "On" : props.state?.staff ? "Required" : "Optional"}
        </span>
      </div>
      <Show
        when={!props.state?.staff}
        fallback={
          <p class="dash-note">
            Manage two-factor authentication on the admin site. Staff accounts require an
            authenticator code.
          </p>
        }
      >
        <Show
          when={!unavailable()}
          fallback={
            <p class="dash-note" data-factor-unavailable>
              {has()
                ? "Authenticator verification is unavailable. Contact the administrator to restore access to protected actions."
                : "Two-factor authentication is unavailable here. You can continue using your workspace without it."}
            </p>
          }
        >
          <Show
            when={
              // Taken off the screen once the confirmation succeeds: shown once means once.
              !confirmed.result?.ok && enrolled.result?.ok ? enrolled.result.value : undefined
            }
            fallback={
              <>
                <p class="dash-note">
                  {has()
                    ? "To replace your authenticator, enter its current code. Your current app and recovery codes keep working until you confirm the new app."
                    : "Add a code from your authenticator app to protect payee, credential, membership and ownership changes."}
                </p>
                <form
                  action={factorEnrolAction}
                  method="post"
                  class="dash-form"
                  data-factor-enrol
                  // A new enrolment is a new confirmation: the last one's "done" must not hide it.
                  onSubmit={() => {
                    confirmed.clear();
                    recovered.clear();
                  }}
                >
                  <Show when={has()}>
                    <label>
                      Your current second-factor code
                      <input
                        class="input"
                        name="code"
                        maxlength="6"
                        pattern="[0-9]{6}"
                        inputmode="numeric"
                        autocomplete="one-time-code"
                        required
                      />
                    </label>
                  </Show>
                  <button type="submit" disabled={enrolled.pending}>
                    {has() ? "Replace your second factor" : "Set up a second factor"}
                  </button>
                </form>
                <Show when={enrolled.result && !enrolled.result.ok ? enrolled.result : undefined}>
                  {(refused) => (
                    <p class="dash-error" role="alert">
                      {refused().error}
                    </p>
                  )}
                </Show>
              </>
            }
          >
            {(enrolment) => (
              <>
                <div class="factor-pair">
                  <ErrorBoundary
                    fallback={
                      <p class="dash-note">QR code unavailable. Enter the setup key manually.</p>
                    }
                  >
                    <Suspense
                      fallback={
                        <p class="dash-note" role="status">
                          Preparing QR code…
                        </p>
                      }
                    >
                      <FactorQr uri={enrolment().provisioning_uri} />
                    </Suspense>
                  </ErrorBoundary>
                  <div>
                    <h3>1. Add Ever Now to your authenticator</h3>
                    <p class="dash-note">
                      Open your authenticator app, add an account and scan the QR code. You can also
                      enter the setup key manually.
                    </p>
                    <details>
                      <summary>Show setup key</summary>
                      <code data-testid="workspace-factor-key">
                        {setupKey(enrolment().provisioning_uri) ?? enrolment().provisioning_uri}
                      </code>
                    </details>
                    <a href={enrolment().provisioning_uri}>
                      Open it in an authenticator on this device
                    </a>
                  </div>
                </div>
                <h3>2. Save your recovery codes</h3>
                <p class="dash-note" role="status">
                  Store these codes somewhere safe. They appear only once and can turn off
                  two-factor authentication if you lose your device.
                </p>
                <ul class="dash-codes" data-testid="workspace-factor-codes">
                  <For each={enrolment().recovery_codes}>
                    {(code) => (
                      <li>
                        <code>{code}</code>
                      </li>
                    )}
                  </For>
                </ul>
                <h3>3. Confirm setup</h3>
                <form
                  action={factorConfirmAction}
                  method="post"
                  class="dash-form"
                  data-factor-confirm
                >
                  <label>
                    6-digit code from your app
                    <input
                      class="input"
                      name="code"
                      maxlength="6"
                      pattern="[0-9]{6}"
                      inputmode="numeric"
                      autocomplete="one-time-code"
                      required
                    />
                  </label>
                  <label class="dash-check">
                    <input type="checkbox" name="saved" required /> I saved the recovery codes
                  </label>
                  <button type="submit" disabled={confirmed.pending}>
                    Confirm the second factor
                  </button>
                </form>
              </>
            )}
          </Show>
          <Show when={confirmed.result && !confirmed.result.ok ? confirmed.result : undefined}>
            {(refused) => (
              <>
                <p class="dash-error" role="alert">
                  {refused().error}
                </p>
                <Show when={!enrolled.result?.ok}>
                  <p class="dash-note" data-factor-restart>
                    {has()
                      ? "The setup key was shown once and is no longer on this page. Your current authenticator and its recovery codes still work. Replace it again to get a new key and new recovery codes."
                      : "The setup key was shown once and is no longer on this page. Set up again to get a new key and new recovery codes; the ones from before open nothing."}
                  </p>
                </Show>
              </>
            )}
          </Show>
          <Show when={confirmed.result?.ok}>
            <p class="dash-note" role="status" data-testid="workspace-factor-done">
              Your second factor is set up.
            </p>
          </Show>
          <Show when={recovered.result?.ok ? recovered.result.value : undefined}>
            {(done) => (
              <p class="dash-note" role="status" data-testid="workspace-factor-recovered">
                That recovery code is spent and your second factor is off. The authenticator you
                lost no longer opens anything, and{" "}
                {done().sessions_signed_out === 0
                  ? "no other session of your account was signed in."
                  : done().sessions_signed_out === 1
                    ? "the 1 other session of your account was signed out."
                    : `the ${done().sessions_signed_out} other sessions of your account were signed out.`}{" "}
                The other recovery codes of that set no longer work. We sent a notification to your
                email. You can enable protection again at any time.
              </p>
            )}
          </Show>
          <Show when={has()}>
            <h3>Turn off two-factor authentication</h3>
            <form
              action={factorRecoverAction}
              method="post"
              class="dash-form"
              data-factor-recover
              onSubmit={() => confirmed.clear()}
            >
              <p class="dash-note">
                Lost your authenticator? One of the recovery codes you saved turns this second
                factor off and signs every other session of your account out, so you can set up a
                new one without the old code. It does not stand in for a code from the app.
                <Show when={left() !== undefined}>
                  {" "}
                  <span data-factor-codes-left>You have {codesLeft(left() ?? 0)} left.</span>
                </Show>
              </p>
              <label>
                A recovery code
                <input
                  class="input"
                  name="recovery"
                  autocomplete="off"
                  autocapitalize="none"
                  required
                />
              </label>
              <button type="submit" disabled={recovered.pending}>
                Use a recovery code
              </button>
            </form>
          </Show>
          <Show when={recovered.result && !recovered.result.ok ? recovered.result : undefined}>
            {(refused) => (
              <p class="dash-error" role="alert" data-factor-recover-refused>
                {refused().error}
              </p>
            )}
          </Show>
        </Show>
      </Show>
    </section>
  );
}
