// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, redirect, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Show } from "solid-js";

/**
 * `/login/verify?token=` — where the magic link lands, and the only place a session is born.
 *
 * The API's auth module doc rules the shape: the session cookie must be set on the WEB origin
 * (the only origin a browser will send it back to), so the link points here, this route's
 * server function POSTs `/v1/auth/verify`, receives the raw session token ONCE, and
 * `~/server/session::verify` sets the HttpOnly cookie on this very response. On success the
 * user never sees this page — the thrown `redirect` reaches the browser as a real 302 with the
 * Set-Cookie beside it (solid-router copies the redirect's headers onto the response and
 * `deferStream` guarantees all of it happens before the shell flushes).
 *
 * On failure the page IS the answer: an honest dead end with a real 401 — `HttpStatusCode` is
 * the same mechanism the root handle route uses for its 404s, set during SSR so a crawler or
 * an agent reading the raw response sees the refusal, not a soft 200.
 *
 * There is deliberately NO `route.preload` here: preload also fires on link-hover intent, and
 * this query consumes a one-shot credential — the only correct trigger is the actual visit.
 * Nothing on the site links here anyway; mail clients do.
 */

const consumeLink = query(async (token: string) => {
  "use server";
  // An absent or shapeless token resolves locally — bare `/login/verify` is a URL crawlers
  // will eventually find, and a route-shaped probe must not generate an upstream POST (the
  // root handle route holds the same line). Real tokens are 64 lowercase hex chars
  // (crates/auth mints 256-bit hex); the range is loose so a token-format change does not
  // silently turn every real link into a local rejection.
  if (!/^[0-9a-f]{16,512}$/.test(token)) return { verified: false as const };
  const { consumeNext, verify } = await import("~/server/session");
  // ORDER IS LOad-BEARING: the destination cookie is read and cleared BEFORE the session is
  // minted, because both operations write `Set-Cookie` on this one response and the later write
  // wins — clearing afterwards silently dropped the session cookie, so every sign-in "succeeded"
  // and left the visitor anonymous. The e2e caught it as a missing cookie on the verify response;
  // the cost of this order is that a DEAD link also forgets the pending destination, which is a
  // nicety, while the session is the entire point.
  const destination = consumeNext();
  const account = await verify(token);
  // Success leaves through the redirect: the cookie is already on this response, and the
  // account object stays server-side — the dashboard asks /v1/me itself. WHERE it goes was
  // allowlisted on the way in and again on the way out (`~/safe-next`) — `/dashboard` whenever
  // they named nowhere, or named somewhere this site refuses to send a browser.
  if (account !== null) throw redirect(destination);
  return { verified: false as const };
}, "verify-login");

export default function VerifyPage() {
  const location = useLocation();
  const token = () => (typeof location.query.token === "string" ? location.query.token : "");
  // `deferStream` is load-bearing twice here: the redirect-with-cookie must be decided before
  // the shell flushes, and the 401 below must be a real status line, not a body afterthought.
  const outcome = createAsync(() => consumeLink(token()), { deferStream: true });

  return (
    <main class="page-prose">
      {/* Only the failure branch ever renders — success is a redirect — so the metadata is the
          failure's. noindex regardless: a credential URL must never be a search result. */}
      <Title>This sign-in link has expired · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="Sign-in links to Ever Now work exactly once and expire after 15 minutes. Request a fresh one. If you already followed this link, you are probably signed in on that device now."
      />

      <Show when={outcome()}>
        <HttpStatusCode code={401} />
        <h1>This link is expired or already used</h1>
        <p>
          Sign-in links work exactly once and expire after 15 minutes. If you already followed this
          link, you are probably signed in on that device right now.
        </p>
        <p>
          <a href="/login">Request a fresh link</a>
        </p>
      </Show>
    </main>
  );
}
