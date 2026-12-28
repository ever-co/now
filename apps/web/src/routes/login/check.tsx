// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { useLocation } from "@solidjs/router";
import { Show } from "solid-js";

/**
 * `/login/check` — "the link is in your inbox", after the form on `/login` succeeds.
 *
 * Pure display: the address comes from the query string (the login action put it there), and
 * the page fetches nothing — the mail was already queued in the same transaction that minted
 * the token (`crates/auth::issue_login`), so there is no status to poll and pretending to poll
 * one would be theatre.
 *
 * The dev-door note renders ONLY when the login action saw a `dev_token` in the API's answer
 * (`?dev=1`): with `EVER_NOW_DEV_MAIL=1` no real mail leaves the stack, and a page that says
 * "check your e-mail" while nothing is in transit would be lying to the one audience — a
 * developer — who most needs the truth. The note says where the link actually is; it
 * deliberately does NOT show or follow it, so this page behaves exactly as production does
 * and the e2e suite exercises the link the way a human would: from the mail.
 */
export default function CheckMailPage() {
  const location = useLocation();
  // Anything that is not a string is no address at all — shared URLs get mangled, and a
  // malformed param must degrade to generic copy, never to an error.
  const to = () => (typeof location.query.to === "string" ? location.query.to : "");
  const dev = () => location.query.dev === "1";

  return (
    <main class="page-prose">
      <Title>Check your e-mail · Ever Now</Title>
      {/* noindex: a transient instruction page addressed to one person. */}
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="A sign-in link is on its way to your address. It works once and expires in 15 minutes. Open it on the device you want to be signed in on."
      />

      <h1>Check your e-mail</h1>
      <p>
        <Show when={to() !== ""} fallback={<>A sign-in link is on its way to your address.</>}>
          A sign-in link is on its way to <strong>{to()}</strong>.
        </Show>{" "}
        It works once and expires in 15 minutes. Open it on the device you want to be signed in on.
      </p>
      <p>
        Nothing arriving? Check the spam folder, or <a href="/login">try a different address</a>.
      </p>
      <p class="fineprint">
        Nothing happens without the link, so a request you did not make is safe to ignore.
      </p>

      <Show when={dev()}>
        <section>
          <h2>Development stack note</h2>
          <p>
            This stack runs with the dev mail door open (<code>EVER_NOW_DEV_MAIL=1</code>), so no
            real e-mail was sent. The link is waiting in the API's dev outbox: fetch{" "}
            <code>GET /v1/dev/mail?to={to()}</code> and follow it from there. It is deliberately not
            shown here: this page behaves exactly as production does.
          </p>
        </section>
      </Show>
    </main>
  );
}
