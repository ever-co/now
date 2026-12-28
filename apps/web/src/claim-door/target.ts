// SPDX-License-Identifier: Apache-2.0
import { query } from "@solidjs/router";

/**
 * The claim posture, asked on the server, because only the API knows.
 *
 * A web-side environment variable answering the same question is a second source of truth that
 * drifts the moment one of the two deployments is updated and the other is not — `~/server/checkout`
 * carries that argument in full, along with the cache and the two failure rules. One fetch per
 * process per 30 s, and every caller is rendering a page that has to exist either way, so it
 * never throws.
 *
 * Read with `deferStream` at each call site, for the crawler reason the boards use it: the door
 * has to be decided before the response streams, not patched in after. No card box and no
 * checkout script reaches any of these pages — a board is not a payment page, and the checkout is
 * a page of its own precisely so it can carry a Content-Security-Policy the others do not.
 *
 * It is its own module because `./door` must stay importable from a vitest run, and
 * `@solidjs/router`'s module body calls a client-only API that throws under the server build. One
 * query and one key, shared by every surface — the dashboard keeps its own (`dash-claim-target`)
 * because that panel decides something different with the same fact.
 */
export const loadClaimTarget = query(async () => {
  "use server";
  const { checkoutPosture } = await import("~/server/checkout");
  return { element: (await checkoutPosture()).element };
}, "claim-target");
