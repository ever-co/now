// SPDX-License-Identifier: Apache-2.0
import { Meta, Title } from "@solidjs/meta";
import { createAsync, query, redirect, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Show } from "solid-js";

import { safeNext } from "~/safe-next";

/**
 * `/login/ever-id?next=` — leaves for Ever ID (spec 044).
 *
 * Same shape as `/login/verify`, for the same reasons: the work happens in a server query during
 * SSR, `deferStream` holds the shell until it is decided, and success leaves as a real 302 —
 * here to the issuer's authorization URL, with the attempt's binding cookie and the remembered
 * destination beside it (`~/server/sign-in::startEverId`). The `/login` button links here with
 * `rel="external"` so the router never intercepts it and never preloads it: each visit mints an
 * attempt, and only an actual visit should.
 *
 * Only the failure renders: the door is closed on this deployment, or Ever ID or the API cannot
 * start a sign-in just now. Either way the honest answer is a 503 and the e-mail link.
 */

const leave = query(async (next: string) => {
  "use server";
  const { startEverId } = await import("~/server/sign-in");
  const url = await startEverId(next);
  if (url !== null) throw redirect(url);
  return { started: false as const };
}, "ever-id-start");

export default function EverIdStartPage() {
  const location = useLocation();
  const next = () => safeNext(typeof location.query.next === "string" ? location.query.next : null);
  const outcome = createAsync(() => leave(next()), { deferStream: true });

  return (
    <main class="page-prose">
      <Title>Ever ID is unavailable · Ever Now</Title>
      <Meta name="robots" content="noindex" />
      <Meta
        name="description"
        content="Signing in to Ever Now with Ever ID is not available right now. Sign in with a one-time e-mail link instead."
      />

      <Show when={outcome()}>
        <HttpStatusCode code={503} />
        <h1>Ever ID sign-in is not available right now</h1>
        <p>Try again in a moment, or sign in with a one-time e-mail link.</p>
        <p>
          <a href={`/login?next=${encodeURIComponent(next())}`}>Sign in with an e-mail link</a>
        </p>
      </Show>
    </main>
  );
}
