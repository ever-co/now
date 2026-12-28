// SPDX-License-Identifier: Apache-2.0
import { action, useSubmission } from "@solidjs/router";
import { For, Show } from "solid-js";

import { codesLeft, type SecondFactorState, setupKey } from "~/dashboard/workspace";

/**
 * The second factor a workspace's owner needs, enrolled where they need it (spec 047).
 *
 * Attaching a payee, minting a credential and inviting a person each ask for the owner's current
 * code, and without this panel the only way to have one is two API calls with a session cookie. An
 * account holder who took a workspace over could therefore not finish: every form that mattered refused
 * them and none said where to go.
 *
 * # Two forms, one after the other
 *
 * "Set up" answers with the seed and ten recovery codes. They are shown on the page that answered
 * the form and nowhere after — like a freshly minted credential, and by the same path (the
 * action's result). "Confirm" takes a live code from the authenticator that just took the seed and
 * the person's word that the recovery codes are saved; only then is the factor live. A seed nobody
 * confirmed opens nothing.
 *
 * # Replacing is not undoable half way
 *
 * The API keeps one factor per person, and beginning an enrolment overwrites it at once
 * (`begin_enrolment`): the old seed and its recovery codes stop working when "Replace" is
 * pressed, not when the new one is confirmed. So an abandoned replacement leaves NO factor until
 * it is finished or begun again, and the panel says so before the button, not after.
 *
 * # Shown once means once
 *
 * The seed and the codes are on the page that answered "Set up" and nowhere after. Once the
 * confirmation succeeds they are taken off the screen. And a confirm that fails after that page
 * is gone (a mistyped code with JavaScript off, a reload) cannot bring them back: the panel then
 * says to set up again, which gives a new key.
 *
 * # No picture of the seed
 *
 * The seed is printed as its setup key, with a link an authenticator on the same device can open.
 * A scannable code would be the usual third way in; this build draws none, and the panel does not
 * pretend to.
 *
 * Replacing a live factor needs its current code — the API's rule; the panel only asks for it.
 *
 * # Without the authenticator
 *
 * Every other form here needs the authenticator, and so does replacing it. The one way in without
 * it is a recovery code (spec 047 FR-010): "Use a recovery code" spends one, turns the factor OFF
 * and signs every other session of the account out, after which "Set up a second factor" works
 * with no old code. The panel says how many codes are left beside the form, and says what the code
 * does before it is spent: it does not let the owner in on the old factor, it ends it — for
 * whoever holds the lost authenticator too.
 */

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
  return (
    <section class="dash-panel" id="workspace-factor" data-testid="workspace-factor">
      <h2>Second factor</h2>
      <Show
        when={!unavailable()}
        fallback={
          <p class="dash-note" data-factor-unavailable>
            This deployment has no second factor configured, so one cannot be set up here and the
            forms that ask for its code stay closed.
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
                  ? "You have one. Replacing it needs its current code. The old one and its recovery codes stop working as soon as you press the button, so finish in one go: until the new one is confirmed you have no second factor."
                  : "An authenticator app on your phone. Attaching a payee, minting a credential and inviting people each ask for its current code."}
              </p>
              <form
                action={factorEnrolAction}
                method="post"
                class="dash-form"
                data-factor-enrol
                // A new enrolment is a new confirmation: the last one's "done" must not hide it.
                onSubmit={() => confirmed.clear()}
              >
                <Show when={has()}>
                  <label>
                    Your current second-factor code
                    <input name="code" inputmode="numeric" autocomplete="one-time-code" required />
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
              <p class="dash-note" role="status">
                Shown once. Add the key to your authenticator app, save the ten recovery codes
                somewhere safe, then confirm with a code from the app.
              </p>
              <p>
                Setup key:{" "}
                <code data-testid="workspace-factor-key">
                  {setupKey(enrolment().provisioning_uri) ?? enrolment().provisioning_uri}
                </code>
              </p>
              <p class="dash-note">
                <a href={enrolment().provisioning_uri}>
                  Open it in an authenticator on this device
                </a>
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
              <form
                action={factorConfirmAction}
                method="post"
                class="dash-form"
                data-factor-confirm
              >
                <label>
                  A code from the app
                  <input name="code" inputmode="numeric" autocomplete="one-time-code" required />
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
                  The setup key was shown once and is no longer on this page. Set up again to get a
                  new key and new recovery codes; the ones from before open nothing.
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
              That recovery code is spent and your second factor is off. The authenticator you lost
              no longer opens anything, and{" "}
              {done().sessions_signed_out === 0
                ? "no other session of your account was signed in."
                : done().sessions_signed_out === 1
                  ? "the 1 other session of your account was signed out."
                  : `the ${done().sessions_signed_out} other sessions of your account were signed out.`}{" "}
              Set up a new second factor above before the next payee, credential or invitation: each
              will ask for it. The other recovery codes of that set no longer work; new ones come
              with the new factor. We also sent a mail to your address saying this happened.
            </p>
          )}
        </Show>
        <Show when={has()}>
          <form action={factorRecoverAction} method="post" class="dash-form" data-factor-recover>
            <p class="dash-note">
              Lost your authenticator? One of the recovery codes you saved turns this second factor
              off and signs every other session of your account out, so you can set up a new one
              without the old code. It does not stand in for a code from the app.
              <Show when={left() !== undefined}>
                {" "}
                <span data-factor-codes-left>You have {codesLeft(left() ?? 0)} left.</span>
              </Show>
            </p>
            <label>
              A recovery code
              <input name="recovery" autocomplete="off" autocapitalize="none" required />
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
    </section>
  );
}
