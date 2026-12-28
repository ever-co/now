// SPDX-License-Identifier: Apache-2.0
import { query } from "@solidjs/router";

import type { StaffSession } from "~/authority";

/**
 * What this browser is, to the staff API. **Four states, not two.**
 *
 * A boolean here would be wrong, and the wrong half is the one that matters: an account that has
 * signed in but holds no grant gets a `403` from `GET /v1/staff/me`, and collapsing that into
 * "signed out" tells a real person to sign in again — which they then do, successfully, and land
 * in the same place. Naming the state is what lets the desk say the true thing instead ("your
 * account holds no live capability"), and it is exactly the case a brand-new staff account is in
 * before its first grant.
 *
 * `unreachable` is separated for the same reason in the other direction: an API that is down must
 * not render as "you are not allowed".
 */
export type DeskState =
  | { kind: "anonymous" }
  | { kind: "no-capability" }
  | { kind: "unreachable"; message: string }
  | { kind: "signed-in"; session: StaffSession };

/**
 * Asked **once per request**, shared by the shell and every page.
 *
 * `query` de-duplicates by key within a request, which is why this lives in its own module rather
 * than being declared twice: the shell needs it to draw the navigation and every page needs it to
 * decide which controls are live, and two declarations would mean two `GET /v1/staff/me` calls on
 * every page view.
 */
export const deskState = query(async (): Promise<DeskState> => {
  "use server";
  // Dynamic imports so the server modules (and their process.env) never reach a client bundle —
  // the same pattern every route's loader uses.
  const { hasSession } = await import("~/server/session");
  if (!hasSession()) return { kind: "anonymous" };
  const { me } = await import("~/server/staff");
  const result = await me();
  if (result.ok) return { kind: "signed-in", session: result.data };
  // 403 with a live session means the account holds nothing — the API's `require_scope_grant`
  // refuses an empty grant set. 401 means the session itself is gone (expired, revoked, or past
  // the twelve-hour ceiling), which really is "sign in again".
  if (result.status === 403) return { kind: "no-capability" };
  if (result.status === 401) return { kind: "anonymous" };
  return { kind: "unreachable", message: result.message };
}, "desk-state");

/** The session behind a state, or `null` — what `~/authority` reasons over. */
export function sessionOf(state: DeskState | undefined): StaffSession | null {
  return state?.kind === "signed-in" ? state.session : null;
}
