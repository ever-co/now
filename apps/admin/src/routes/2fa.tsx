// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, createAsync, useLocation, useSubmission } from "@solidjs/router";
import { For, Show, Suspense } from "solid-js";

import { deskState, sessionOf } from "~/session-query";

/**
 * `/2fa` — enrol a second factor, present it, or spend a recovery code (D97, D99).
 *
 * # This page is deliberately behind the WEAKER predicate
 *
 * The API serves it through `require_scope_grant`, not `require_scope`: a first grant is inert
 * until a factor is enrolled, and an enrolment route behind a gate that requires enrolment is
 * unreachable. Without that pair the bootstrap deadlocks. It is the most bypassable seam in the
 * whole design, which is why both predicates are named in `crates/api/src/staff.rs` and why this
 * page says out loud that it is the exception.
 *
 * # The ten codes exist in exactly one HTTP response
 *
 * D99: *"a code the server can display twice is not a recovery code"*. Ever Now stores only SHA-256
 * hashes. So the codes are rendered once, here, immediately after enrolment begins — and the page
 * says where they go (a password manager AND paper) and where they must not (this system, the
 * deployment's secret store,
 * a screenshot in a chat). Enrolment does not COMPLETE until a live code is confirmed below, which
 * is D99's "shown and acknowledged" made structural rather than promised.
 *
 * # ⚠ Where the codes travel, measured rather than assumed
 *
 * On the hydrated path — the normal one, since this app ships a runtime — the ten codes come
 * back in the action's RPC response and touch nothing else. On the **no-JS fallback** they ride
 * SolidStart's `flash` cookie: the framework answers a native form POST with a 302 and the
 * action's return value in a cookie marked `Secure` and `HttpOnly`, which the next render
 * consumes. That was checked against the running container, not assumed.
 *
 * So on that path the codes exist briefly in the browser's own cookie jar. It is not a leak to
 * Ever Now — the server stores only SHA-256 hashes, and the `HttpOnly` flag keeps every script out —
 * but it is a copy the person did not choose, and it is written here rather than left for
 * somebody to find. The mitigation that matters is unchanged and structural: the codes are shown
 * once, and nothing here or on the server can show them again.
 *
 * # Recovery rotates the factor rather than restoring it
 *
 * Spending a code presumes the authenticator is lost, so it clears the enrolment: every capability
 * goes inert again until a fresh seed is enrolled. Leaving the old seed live would leave a
 * credential nobody controls.
 */

const beginEnrolmentAction = action(async () => {
  "use server";
  const { beginEnrolment } = await import("~/server/staff");
  try {
    return { ok: true as const, enrolment: await beginEnrolment() };
  } catch (error) {
    return { ok: false as const, message: messageOf(error) };
  }
}, "staff-begin-enrolment");

const confirmEnrolmentAction = action(async (form: FormData) => {
  "use server";
  const { confirmEnrolment } = await import("~/server/staff");
  const code = String(form.get("code") ?? "").trim();
  const acknowledged = form.get("acknowledged") === "on";
  if (!acknowledged) {
    return {
      ok: false as const,
      message:
        "Tick the box first. Enrolment does not complete until the recovery codes have been shown and acknowledged — they cannot be shown again.",
    };
  }
  try {
    await confirmEnrolment(code);
    return { ok: true as const, message: "Enrolled. Every capability you hold is now live." };
  } catch (error) {
    return { ok: false as const, message: messageOf(error) };
  }
}, "staff-confirm-enrolment");

const presentAction = action(async (form: FormData) => {
  "use server";
  const { presentFactor } = await import("~/server/staff");
  try {
    await presentFactor(String(form.get("code") ?? "").trim());
    return { ok: true as const, message: "Factor presented. This session can act now." };
  } catch (error) {
    return { ok: false as const, message: messageOf(error) };
  }
}, "staff-present-factor");

const recoverAction = action(async (form: FormData) => {
  "use server";
  const { spendRecoveryCode } = await import("~/server/staff");
  try {
    const outcome = await spendRecoveryCode(String(form.get("code") ?? "").trim());
    return { ok: true as const, message: outcome.notice };
  } catch (error) {
    return { ok: false as const, message: messageOf(error) };
  }
}, "staff-spend-recovery-code");

/** The API's own sentence where there is one — it is written for the person who will read it. */
function messageOf(error: unknown): string {
  return error instanceof Error && error.message.length > 0
    ? error.message
    : "That did not work. Try again.";
}

export default function SecondFactor() {
  const state = createAsync(() => deskState());
  const session = () => sessionOf(state());
  const location = useLocation();
  const enrolling = useSubmission(beginEnrolmentAction);
  const confirming = useSubmission(confirmEnrolmentAction);
  const presenting = useSubmission(presentAction);
  const recovering = useSubmission(recoverAction);

  return (
    <main class="narrow">
      <Title>Second factor — Ever Now admin</Title>
      <h1>Second factor</h1>

      <Suspense fallback={<p class="lede">Reading your session…</p>}>
        <Show
          when={session()}
          fallback={
            <>
              {/*
                The no-capability branch is the one that matters here. This page is served
                behind the API's WEAKER predicate, which still requires at least one grant — so
                an account with none gets a 403 from /v1/staff/me and would otherwise be told,
                wrongly, to sign in. It is signed in. It simply holds nothing yet.
              */}
              <Show when={state()?.kind === "no-capability"}>
                <div class="banner warn">
                  <p>
                    <strong>You are signed in, and your account holds no capability.</strong> There
                    is nothing to enrol a factor for yet: a second factor protects capabilities, and
                    this account has none.
                  </p>
                  <p>
                    A holder of <code>scope.grant</code> grants the first one. Come back here
                    afterwards — the grant will be inert until you do.
                  </p>
                </div>
              </Show>
              <Show when={state()?.kind === "unreachable"}>
                <div class="banner danger" role="alert">
                  <p>The staff API is unreachable from this server. Try again shortly.</p>
                </div>
              </Show>
              <Show when={state()?.kind === "anonymous"}>
                <p class="lede">
                  This page needs a staff session. It is the one page a session with no WORKING
                  capability can still reach — that is deliberate, and it is what stops the first
                  grant deadlocking.
                </p>
                <p>
                  <a href="/login">Sign in</a>
                </p>
              </Show>
            </>
          }
        >
          {(who) => (
            <>
              <p class="lede">
                Signed in as <strong>{who().account.email}</strong>. You hold {who().scopes.length}{" "}
                {who().scopes.length === 1 ? "capability" : "capabilities"}; they are{" "}
                {who().effective ? "live on this session" : "inert until the steps below"}.
              </p>

              <Show when={!who().factor.enrolled}>
                <div class="banner warn">
                  <p>
                    <strong>No factor is enrolled</strong>, so every capability you hold does
                    nothing. Enrol below — this is D97's enrol-before-effect, and it is what stops a
                    first grant creating an unprotected privileged account.
                  </p>
                </div>
              </Show>
              <Show when={who().factor.locked}>
                <div class="banner danger" role="alert">
                  <p>
                    Too many wrong codes. The factor is locked for a few minutes — the lock expires
                    on its own; there is nothing to reset.
                  </p>
                </div>
              </Show>

              {/* ── Enrol ─────────────────────────────────────────────────────────── */}
              <Show when={!who().factor.enrolled || location.query.reenrol === "1"}>
                <h2>1 · Enrol</h2>
                <form method="post" action={beginEnrolmentAction}>
                  <div class="actions">
                    <button class="primary" type="submit" disabled={enrolling.pending}>
                      {enrolling.pending ? "Minting…" : "Mint a seed and ten recovery codes"}
                    </button>
                  </div>
                </form>

                <Show when={enrolling.result?.ok === false}>
                  <div class="banner danger" role="alert">
                    <p>{enrolling.result?.ok === false ? enrolling.result.message : ""}</p>
                  </div>
                </Show>

                <Show when={enrolling.result?.ok === true && enrolling.result.enrolment}>
                  {(enrolment) => (
                    <>
                      <div class="banner danger">
                        <p>
                          <strong>These ten codes are shown once.</strong> Ever Now stores only
                          their hashes — nothing here, and nobody, can show them to you again.
                        </p>
                        <p>
                          Put them in your password manager <strong>and</strong> on paper. Not in
                          the deployment's secret store, not in this system, not in a chat: a
                          recovery path that shares a failure mode with the thing it recovers is not
                          a recovery path.
                        </p>
                      </div>
                      <p>
                        Add this to your authenticator — the URI is the enrolment; scan it or paste
                        it:
                      </p>
                      <p class="verbatim">{enrolment().provisioning_uri}</p>
                      <p>Your recovery codes:</p>
                      <p class="verbatim">
                        <For each={enrolment().recovery_codes}>
                          {(code) => (
                            <>
                              {code}
                              {"\n"}
                            </>
                          )}
                        </For>
                      </p>

                      <h3>Confirm</h3>
                      <p class="lede">
                        Enrolment is <strong>not complete</strong> until a live code from that
                        authenticator is confirmed here. Until then nothing has changed:{" "}
                        {who().factor.enrolled
                          ? "your current authenticator and its recovery codes still work."
                          : "your capabilities are still inert."}
                      </p>
                      <form method="post" action={confirmEnrolmentAction}>
                        <label class="field" for="confirm-code">
                          <span>Six-digit code</span>
                          <input
                            id="confirm-code"
                            name="code"
                            type="text"
                            inputmode="numeric"
                            autocomplete="one-time-code"
                            pattern="[0-9]{6}"
                            maxlength="6"
                            required
                          />
                        </label>
                        <label class="field" for="acknowledged">
                          <input id="acknowledged" name="acknowledged" type="checkbox" required />{" "}
                          <span style="display:inline">
                            I have stored the ten recovery codes somewhere off this system.
                          </span>
                        </label>
                        <div class="actions">
                          <button class="primary" type="submit" disabled={confirming.pending}>
                            Complete enrolment
                          </button>
                        </div>
                      </form>
                    </>
                  )}
                </Show>
              </Show>

              <Show when={confirming.result}>
                {(result) => (
                  <div class={result().ok ? "banner good" : "banner danger"} role="alert">
                    <p>{result().message}</p>
                  </div>
                )}
              </Show>

              {/* ── Present ───────────────────────────────────────────────────────── */}
              <Show when={who().factor.enrolled}>
                <h2>{who().factor.presented_on_this_session ? "Presented" : "2 · Present"}</h2>
                <Show
                  when={!who().factor.presented_on_this_session}
                  fallback={
                    <div class="banner good">
                      <p>
                        This session has presented the factor. It expires with the session — twelve
                        hours from sign-in, absolute, with no renewal on activity.
                      </p>
                    </div>
                  }
                >
                  <p class="lede">
                    Your capabilities are enrolled but this session has not presented the factor
                    yet.
                  </p>
                  <form method="post" action={presentAction}>
                    <label class="field" for="present-code">
                      <span>Six-digit code</span>
                      <input
                        id="present-code"
                        name="code"
                        type="text"
                        inputmode="numeric"
                        autocomplete="one-time-code"
                        pattern="[0-9]{6}"
                        maxlength="6"
                        required
                      />
                    </label>
                    <div class="actions">
                      <button class="primary" type="submit" disabled={presenting.pending}>
                        Present it
                      </button>
                    </div>
                  </form>
                </Show>
                <Show when={presenting.result}>
                  {(result) => (
                    <div class={result().ok ? "banner good" : "banner danger"} role="alert">
                      <p>{result().message}</p>
                    </div>
                  )}
                </Show>

                <h2>Lost the authenticator?</h2>
                <p class="lede">
                  Spend one recovery code. It signs this session in{" "}
                  <strong>and rotates the factor</strong>: the old authenticator stops working and
                  every capability goes inert until you enrol a fresh seed. You have{" "}
                  {who().factor.recovery_codes_remaining} unused{" "}
                  {who().factor.recovery_codes_remaining === 1 ? "code" : "codes"} left.
                </p>
                <form method="post" action={recoverAction}>
                  <label class="field" for="recovery-code">
                    <span>Recovery code</span>
                    <input id="recovery-code" name="code" type="text" required />
                  </label>
                  <div class="actions">
                    <button type="submit" disabled={recovering.pending}>
                      Spend a recovery code
                    </button>
                  </div>
                </form>
                <Show when={recovering.result}>
                  {(result) => (
                    <div class={result().ok ? "banner warn" : "banner danger"} role="alert">
                      <p>{result().message}</p>
                      <Show when={result().ok}>
                        <p>
                          <a href="/2fa?reenrol=1">Enrol a new factor now</a>.
                        </p>
                      </Show>
                    </div>
                  )}
                </Show>
              </Show>

              <p style="margin-top:2rem">
                <a href="/">Go to the desk</a>
              </p>
            </>
          )}
        </Show>
      </Suspense>
    </main>
  );
}
