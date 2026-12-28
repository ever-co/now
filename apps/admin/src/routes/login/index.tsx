// SPDX-License-Identifier: Apache-2.0
import { Title } from "@solidjs/meta";
import { action, redirect, useLocation } from "@solidjs/router";
import { Show } from "solid-js";

/**
 * `/login` — the staff door: a magic link, then a second factor (D12, D26, D97).
 *
 * # Two steps, and the page says so before the first one
 *
 * The link alone does **not** produce a staff-grade session. It mints an admin-audience session
 * with a twelve-hour ceiling, and every capability stays inert until a second factor has been
 * enrolled and presented on it. Saying that here rather than at `/2fa` is deliberate: somebody who
 * expects one step and gets two assumes something is broken.
 *
 * # This endpoint is not a "who is staff" oracle
 *
 * The API answers identically for every plausible address — known or not, granted or not — and so
 * does this page. There is exactly one success message, and it is the same whether the address
 * belongs to a staff member or to nobody at all.
 *
 * The form is a plain server-rendered POST and works with JavaScript disabled: the `action`
 * attribute serialises to the server function's real URL, so a native submit reaches the same
 * handler and the thrown `redirect` comes back as a real 303.
 */

const requestLinkAction = action(async (form: FormData) => {
  "use server";
  const email = String(form.get("email") ?? "").trim();
  const { requestLink } = await import("~/server/session");
  let outcome: { sent: boolean; dev: boolean };
  try {
    outcome = await requestLink(email);
  } catch (error) {
    // An API failure must never render as a typo in the address. The reason travels as a flag,
    // never as text from the exception — an error string leaks whatever the throwing code
    // interpolated.
    const closed = error instanceof Error && error.message.includes("second-factor key");
    const limited = error instanceof Error && error.message.includes("rate-limited");
    throw redirect(`/login?error=${closed ? "closed" : limited ? "rate" : "upstream"}`);
  }
  if (!outcome.sent) throw redirect("/login?error=address");
  throw redirect(`/login/check?to=${encodeURIComponent(email)}${outcome.dev ? "&dev=1" : ""}`);
}, "staff-request-link");

export default function StaffLogin() {
  const location = useLocation();
  const error = () => (typeof location.query.error === "string" ? location.query.error : null);

  return (
    <main class="narrow">
      <Title>Sign in — Ever Now admin</Title>
      <h1>Staff sign-in</h1>
      <p class="lede">
        No passwords. Enter your address and Ever Now sends a sign-in link; it works once and
        expires in 15 minutes. The link signs you in — it does <strong>not</strong> switch your
        capabilities on. Those stay inert until you enrol and present a second factor.
      </p>

      <Show when={error() === "address"}>
        <div class="banner warn" role="alert">
          <p>That does not look like an e-mail address — check it and try again.</p>
        </div>
      </Show>
      <Show when={error() === "rate"}>
        <div class="banner warn" role="alert">
          <p>
            Too many links have been requested for that address recently. Wait a few minutes and try
            again — the last link that was sent still works.
          </p>
        </div>
      </Show>
      <Show when={error() === "closed"}>
        <div class="banner danger" role="alert">
          <p>
            This deployment has no second-factor key configured, so the staff surface is closed
            entirely. That is deliberate: a deployment that cannot verify a second factor must not
            serve a desk that depends on one.
          </p>
          <p>
            An operator fixes it by setting <code>EVER_NOW_TOTP_KEY</code> and restarting the API.
          </p>
        </div>
      </Show>
      <Show when={error() === "upstream"}>
        <div class="banner danger" role="alert">
          <p>
            The API could not be reached, so no link was sent. This is not a problem with your
            address — try again in a moment.
          </p>
        </div>
      </Show>

      <form method="post" action={requestLinkAction}>
        <label class="field" for="staff-email">
          <span>E-mail address</span>
          <input
            id="staff-email"
            name="email"
            type="email"
            required
            autocomplete="email"
            placeholder="you@ever.co"
          />
        </label>
        <div class="actions">
          <button class="primary" type="submit">
            Send my sign-in link
          </button>
        </div>
      </form>
    </main>
  );
}
