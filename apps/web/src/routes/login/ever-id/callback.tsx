// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, redirect, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Match, Show, Switch } from "solid-js";

import { DEFAULT_NEXT } from "~/safe-next";
import { useSignInDoors } from "~/sign-in-doors";

/**
 * `/login/ever-id/callback?state=&code=` — where Ever ID sends the browser back (spec 044), and
 * the second place a session is born.
 *
 * Built exactly like `/login/verify`: the server query redeems the callback through the API
 * (`~/server/sign-in::finishEverId`), the session cookie is set on this very response, and success
 * leaves through a thrown `redirect` that reaches the browser as a real 302. No `route.preload`:
 * the query spends a one-shot attempt, and nothing on the site links here — the issuer does.
 *
 * Only a failure renders, each with its own sentence and status, so a crawler or an agent reading
 * the raw response sees the refusal rather than a soft 200.
 */

const redeem = query(async (state: string, code: string, error: string) => {
  "use server";
  // Shapeless values never reach the API: a state, a code or an error code is printable ASCII
  // without spaces (RFC 6749's VSCHAR, less the space) and short. A malformed callback is redeemed
  // as an empty one, which costs no upstream call and still clears this browser's attempt.
  const shaped = (value: string) => value === "" || /^[\x21-\x7E]{1,2048}$/.test(value);
  const usable = shaped(state) && shaped(code) && shaped(error);
  const { FAILURE_STATUS, finishEverId } = await import("~/server/sign-in");
  const outcome = await finishEverId(
    usable ? { state, code, error } : { state: "", code: "", error: "" },
  );
  if (outcome.ok) throw redirect(outcome.destination);
  return {
    failure: outcome.failure,
    status: FAILURE_STATUS[outcome.failure],
    next: outcome.destination,
  };
}, "ever-id-callback");

export default function EverIdCallbackPage() {
  const location = useLocation();
  const param = (name: string) => {
    const value = location.query[name];
    return typeof value === "string" ? value : "";
  };
  const outcome = createAsync(() => redeem(param("state"), param("code"), param("error")), {
    deferStream: true,
  });
  const doors = useSignInDoors();
  // Where the visitor was going survives a failed attempt: "start again" carries it back.
  const again = (path: string, next: string) =>
    next === DEFAULT_NEXT ? path : `${path}?next=${encodeURIComponent(next)}`;

  return (
    <main class="page-prose">
      <Title>Ever ID sign-in did not finish · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="An Ever ID sign-in to Ever Now did not finish. Start it again, or sign in with a one-time e-mail link."
      />

      <Show when={outcome()}>
        {(result) => (
          <>
            <HttpStatusCode code={result().status} />
            <Switch>
              <Match when={result().failure === "expired"}>
                <h1>This sign-in has expired</h1>
                <p>
                  An Ever ID sign-in works once, for ten minutes, in the browser that started it. If
                  you already finished it, you are probably signed in on that device now.
                </p>
              </Match>
              <Match when={result().failure === "denied"}>
                <h1>Ever ID did not sign you in</h1>
                <p>The sign-in was cancelled or refused at Ever ID. Nothing changed here.</p>
              </Match>
              <Match when={result().failure === "unverified"}>
                <h1>Verify your e-mail address at Ever ID first</h1>
                <p>
                  Ever ID has not verified an e-mail address for your account yet, and Ever Now
                  signs you in through that address. Verify it at Ever ID and try again, or sign in
                  with an e-mail link.
                </p>
              </Match>
              <Match when={result().failure === "in_use"}>
                <h1>Sign in with an e-mail link instead</h1>
                <p>
                  An Ever Now account already uses this e-mail address, and it is not connected to
                  this Ever ID account. Sign in to it with a one-time e-mail link.
                </p>
              </Match>
              <Match when={result().failure === "unavailable"}>
                <h1>Ever ID is not answering right now</h1>
                <p>Nothing changed here. Try again in a moment, or sign in with an e-mail link.</p>
              </Match>
            </Switch>
            <p>
              <a href={again("/login/ever-id", result().next)} rel="external">
                Start again with Ever ID
              </a>
              <Show when={doors.email()}>
                {" "}
                · <a href={again("/login", result().next)}>Sign in with an e-mail link</a>
              </Show>
            </p>
          </>
        )}
      </Show>
    </main>
  );
}
