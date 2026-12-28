// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { useLocation } from "@solidjs/router";
import { Show } from "solid-js";

import { LoginForm } from "~/login-form";
import { safeNext } from "~/safe-next";
import { EverIdButton, useSignInDoors } from "~/sign-in-doors";
import { siteUrl } from "~/site-origin";

/**
 * `/login` — the only door: a magic link, no passwords (D12, `crates/api/src/auth.rs`).
 *
 * The page is a plain server-rendered form, and it works with JavaScript disabled: the form's
 * `action` attribute serializes to the server function's real URL (`/_server?id=…` — see
 * `@solidjs/start/dist/fns/server.js`, `cloneServerReference`), so a native POST reaches the
 * same handler the hydrated router would call, and the thrown `redirect` comes back as a real
 * 303 (`handleNoJS` in `@solidjs/start/dist/fns/handler.js`). With JavaScript, solid-router's
 * document-level submit listener intercepts and does the same thing without a full reload.
 * Either way the outcome is a redirect, never a page of state this route would have to manage.
 *
 * The route hydrates (it is deliberately NOT in `routes-runtime.ts` — hydration is the default
 * there, and a page with a form is exactly the kind that must not silently lose its runtime),
 * but nothing on it DEPENDS on hydration: the no-JS path above is the complete flow.
 *
 * Every claim in the copy is real: the 15 minutes is `LOGIN_TOKEN_TTL` (crates/auth), the
 * one-use is the consuming UPDATE in `verify_login`, and "signing in creates the account" is
 * that crate's own doc — account created on first login.
 *
 * `?next=` — where to return the visitor afterwards — travels as a hidden field on this form and
 * then as a cookie (`~/server/session::rememberNext`), because the emailed link's URL is minted
 * by the API and the web has nowhere to write a destination into it. It is allowlisted by
 * `~/safe-next` at every one of those hops: a `next` a visitor can name is a `next` an attacker
 * can name, and an open redirect on the sign-in door is a phishing primitive.
 *
 * The form and its action live in `~/login-form` (Feature 025) so the Get Started page can offer
 * the same door; this page is unchanged in what it renders and where it sends the visitor.
 *
 * # The second door (spec 044)
 *
 * Where the deployment offers Ever ID (`EVER_NOW_SIGN_IN_PROVIDERS`, read through
 * `~/sign-in-doors`), a "Sign in with Ever ID" link sits above the form — first, because it is one
 * click where the link is an inbox round trip. A deployment that has closed the e-mail door shows
 * the button alone; one that never configured Ever ID renders exactly what it did before.
 */

export default function LoginPage() {
  const location = useLocation();
  // Same stance as /tags' filter param: a shared or mangled URL must degrade to the plain
  // page, never to an error.
  const rejected = () => location.query.error === "1";
  // Allowlisted at RENDER time, not merely on submit, so the form never echoes an attacker's
  // string back into the page — not even as an escaped attribute value on a URL they chose. A
  // repeated `?next=` arrives as an array: ambiguous, and ambiguity is refused like the rest.
  const next = () => safeNext(typeof location.query.next === "string" ? location.query.next : null);
  const doors = useSignInDoors();

  return (
    <main class="page-prose">
      <Title>Sign in · Ever Now</Title>
      <Meta
        name="description"
        content={
          doors.everId()
            ? "Sign in to Ever Now with Ever ID or a one-time e-mail link."
            : "Sign in to Ever Now with a one-time e-mail link. No passwords."
        }
      />
      {/* noindex: a sign-in form is nobody's search result — robots.txt closes /login too,
          and the two must agree. */}
      <Meta name="robots" content="noindex" />
      <Link rel="canonical" href={siteUrl("/login")} />

      <p class="kicker">
        {doors.everId() ? "Ever ID or an e-mail link" : "One door, no passwords"}
      </p>
      <h1>Sign in</h1>
      <div class="login-card">
        <Show when={doors.everId()}>
          <EverIdButton next={next()} />
          <p class="fineprint">
            Your Ever ID account signs you in. New here? It also creates your Ever Now account.
          </p>
          <Show when={doors.email()}>
            <p class="login-or">or use an e-mail link</p>
          </Show>
        </Show>
        <Show when={doors.email()}>
          <p>
            Enter your e-mail address and Ever Now sends you a sign-in link. It works once and
            expires in 15 minutes.
          </p>
          <p class="fineprint">New here? Following the link also creates your account.</p>

          <LoginForm next={next()} rejected={rejected()} back="login" />
        </Show>
      </div>
    </main>
  );
}
