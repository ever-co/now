// SPDX-License-Identifier: Apache-2.0
import { createAsync, query } from "@solidjs/router";

import { DEFAULT_NEXT } from "~/safe-next";

/**
 * Which sign-in doors this deployment offers (spec 044), for the pages that render them: `/login`
 * and the Get Started page's sign-in panel.
 *
 * The API decides (`GET /v1/auth/providers`, `EVER_NOW_SIGN_IN_PROVIDERS`); this only reads it.
 * Until the answer is known — and whenever it cannot be had — the page shows today's door, the
 * e-mail link, and no Ever ID button: a button for a door the API may not be offering is a dead
 * end, while the form always fails honestly on submit.
 */
export const loadSignInDoors = query(async () => {
  "use server";
  const { signInDoors } = await import("~/server/sign-in");
  return (await signInDoors()).map((door) => door.id);
}, "sign-in-doors");

/**
 * The two questions a sign-in page asks. `deferStream`, so a server-rendered page — and the no-JS
 * visitor — gets the button in the first bytes rather than after hydration.
 */
export function useSignInDoors(): { everId: () => boolean; email: () => boolean } {
  const doors = createAsync(() => loadSignInDoors(), { deferStream: true });
  return {
    everId: () => doors()?.includes("ever_id") ?? false,
    email: () => doors()?.includes("email") ?? true,
  };
}

/**
 * The Ever ID door: a plain link to `/login/ever-id`, which leaves for the issuer.
 *
 * `rel="external"` keeps the router's hands off it — no client-side navigation and no hover
 * preload — because every visit to that route mints a sign-in attempt and only a real visit should.
 * `next` is the already-allowlisted destination; the route allowlists it again on arrival.
 */
export function EverIdButton(props: { next: string }) {
  const href = () =>
    props.next === DEFAULT_NEXT
      ? "/login/ever-id"
      : `/login/ever-id?next=${encodeURIComponent(props.next)}`;
  return (
    <a class="btn ever-id-button" href={href()} rel="external">
      Sign in with Ever ID
    </a>
  );
}
