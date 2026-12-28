// SPDX-License-Identifier: Apache-2.0
import { action, redirect } from "@solidjs/router";
import { Show } from "solid-js";

import { DEFAULT_NEXT, safeNext } from "~/safe-next";

/**
 * The one door, as a reusable piece: the magic-link request form and its server action.
 *
 * Lifted out of `/login` (Feature 025) so the Get Started page can offer the same door — the same
 * action, the same fields, the same no-JS path — without a second copy of the flow. `/login`
 * stays the canonical page and still renders exactly this.
 *
 * The form works with JavaScript disabled: the `action` attribute serializes to the server
 * function's real URL, a native POST reaches the same handler the hydrated router would call, and
 * the thrown `redirect` comes back as a real 303. Every claim in the copy is real: the 15 minutes
 * is `LOGIN_TOKEN_TTL` (crates/auth), the one-use is the consuming UPDATE in `verify_login`, and
 * "following it creates the account" is that crate's own doc.
 *
 * `?next=` — where to return the visitor afterwards — travels as a hidden field and then as a
 * cookie (`~/server/session::rememberNext`), allowlisted by `~/safe-next` at every hop: an open
 * redirect on the sign-in door is a phishing primitive.
 */
export const requestLink = action(async (form: FormData) => {
  "use server";
  // Typed FormData (the hydrated submit posts one), but the no-JS path posts urlencoded and
  // arrives as URLSearchParams — both carry .get(), which is all this reads.
  const email = String(form.get("email") ?? "").trim();
  const next = safeNext(String(form.get("next") ?? ""));
  // Where the form lives decides where a rejection lands: the page that rendered it.
  const back = String(form.get("back") ?? "") === "start" ? "/start?as=signin" : "/login";
  // Dynamic import so the server module (and its process.env) never reaches a client bundle.
  const { login, rememberNext } = await import("~/server/session");
  // Recorded BEFORE the upstream call: an API outage throws below, and the destination the
  // visitor arrived with should still be waiting when they try again.
  rememberNext(next);
  const outcome = await login(email);
  // The API's 422 shape veto bounces back to the form as a query flag: a redirect, not a
  // rendered error, so the no-JS submit lands somewhere honest instead of on the raw endpoint.
  if (!outcome.sent) {
    const keep = next === DEFAULT_NEXT ? "" : `&next=${encodeURIComponent(next)}`;
    throw redirect(`${back}${back.includes("?") ? "&" : "?"}error=1${keep}`);
  }
  // The check page needs the address (to display) and the dev-door fact (to be honest about
  // where the mail went). The dev TOKEN itself never leaves the server — see ~/server/session.
  const dev = outcome.dev ? "&dev=1" : "";
  throw redirect(`/login/check?to=${encodeURIComponent(email)}${dev}`);
}, "request-login-link");

export function LoginForm(props: {
  /** The allowlisted return destination, already passed through `safeNext`. */
  next: string;
  /** Whether the previous submit was refused (the `?error=1` flag). */
  rejected: boolean;
  /** Which page rendered the form, so a refusal returns there. */
  back?: "login" | "start";
  /** The field id — two forms on one page must not share one. */
  id?: string;
}) {
  const id = () => props.id ?? "login-email";
  return (
    <>
      <Show when={props.rejected}>
        {/* role="alert" so a screen reader announces the rejection on arrival — this renders
            server-side after the redirect, so there is no live announcement to rely on. */}
        <p class="note-danger" role="alert">
          That does not look like an e-mail address. Check it and try again.
        </p>
      </Show>
      <form method="post" action={requestLink}>
        {/* The destination, carried across the POST the same way the address is — a hidden
            field, so the no-JS urlencoded submit brings it too. Always present and always
            allowlisted: `/dashboard` is what a visitor who named nowhere gets. */}
        <input type="hidden" name="next" value={props.next} />
        <input type="hidden" name="back" value={props.back ?? "login"} />
        <label for={id()}>E-mail address</label>{" "}
        <input
          id={id()}
          name="email"
          type="email"
          required
          autocomplete="email"
          placeholder="you@example.com"
        />{" "}
        <button type="submit" class="btn btn-primary">
          Send my sign-in link
        </button>
      </form>
    </>
  );
}
