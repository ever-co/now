// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";
import { renderSellerBuy } from "~/provider/view";
import { HANDLE } from "~/reserved";
import { sellersNamed } from "~/server/sellers";

/**
 * `GET /api/hire-rows?handles=wren,maria`: the price and state of the named rows of `/hire`, each as
 * the markup its row holds: `{"wren": "<span …", "maria": "…"}` (spec 050 FR-007).
 *
 * Markup, so that `hire.js` needs no second copy of how a price is written. A seller that is no
 * longer listed answers with the words for one with nothing to buy.
 */
const MAX_ROWS = 32;

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
      "x-robots-tag": "noindex",
    },
  });

export async function GET({ request }: APIEvent) {
  const asked = new URL(request.url).searchParams.get("handles") ?? "";
  const handles = [...new Set(asked.split(","))];
  const areHandles = handles.every((handle) => HANDLE.test(handle));
  if (handles.length > MAX_ROWS || !areHandles) {
    return json(422, { error: "handles is 1 to 32 handles, separated by commas" });
  }
  try {
    const sellers = await sellersNamed(handles);
    const rows = handles.map((handle) => [handle, renderSellerBuy(sellers.get(handle) ?? null)]);
    return json(200, Object.fromEntries(rows));
  } catch {
    return json(503, { error: "The list cannot be read right now." });
  }
}
