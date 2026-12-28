// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, redirect, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Show } from "solid-js";

/**
 * `/login/verify?token=` — where the magic link lands, and the only place a staff session is born.
 *
 * # `deferStream` is load-bearing, and its absence was a real bug here
 *
 * The redirect and the `Set-Cookie` are produced by the same server function, and both have to
 * happen **before the shell flushes** — solid-router copies a thrown redirect's headers onto the
 * response, but only while there is still a response to copy them onto. Written without
 * `deferStream: true` this route answered `200` with a page and no cookie: the sign-in appeared to
 * work, and the browser was still anonymous. It was caught by driving the real flow through the
 * built container, not by any unit test, which is why it is written down here.
 *
 * # The redirect always goes to `/2fa`, never to the desk
 *
 * A session that has not presented a factor can read nothing and do nothing, so landing on `/`
 * would show a page of refusals — which reads as a broken product rather than as step two of a
 * two-step door.
 *
 * # A dead link is one verdict
 *
 * Expired, already used, and never-issued all answer the same, with a real `401`. Distinguishing
 * them would tell somebody holding a token which kind of wrong it is, and there is no honest use
 * for that.
 *
 * There is deliberately no `route.preload`: preload also fires on link-hover intent, and this
 * query consumes a one-shot credential. The only correct trigger is the actual visit.
 */

const consumeLink = query(async (token: string) => {
  "use server";
  // An absent or shapeless token resolves locally. Real tokens are hex from `crates/auth`; the
  // range is loose so a token-format change does not silently turn every real link into a local
  // rejection.
  if (!/^[0-9a-f]{16,512}$/.test(token)) return { verified: false as const };
  const { verifyLink } = await import("~/server/session");
  const account = await verifyLink(token);
  // Success leaves through the redirect: the cookie is already on this response, and the account
  // stays server-side — `/2fa` asks `/v1/staff/me` itself.
  if (account !== null) throw redirect("/2fa");
  return { verified: false as const };
}, "staff-verify-login");

export default function VerifyLink() {
  const location = useLocation();
  const token = () => (typeof location.query.token === "string" ? location.query.token : "");
  // `deferStream` twice over: the redirect-with-cookie must be decided before the shell flushes,
  // and the 401 below must be a real status line rather than a body afterthought.
  const outcome = createAsync(() => consumeLink(token()), { deferStream: true });

  return (
    <main class="narrow">
      {/* Only the failure branch ever renders — success is a redirect. */}
      <Title>This sign-in link has expired — Ever Now admin</Title>
      <Meta name="robots" content="noindex, nofollow" />
      <Show when={outcome()}>
        <HttpStatusCode code={401} />
        <h1>That link no longer works</h1>
        <div class="banner warn" role="alert">
          <p>
            A sign-in link works exactly once and dies after 15 minutes — a credential sitting in an
            inbox should not outlive its errand. This one has been used, has expired, or was never
            issued; one answer covers all three.
          </p>
        </div>
        <p>
          <a href="/login">Request a fresh link</a>
        </p>
      </Show>
    </main>
  );
}
