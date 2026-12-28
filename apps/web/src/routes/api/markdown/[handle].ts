// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";
import {
  emptyProfileMarkdown,
  heldProfileMarkdown,
  renderProfileMarkdown,
  retiredProfileMarkdown,
} from "~/profile/markdown";
import { providerMarkdown } from "~/provider/markdown";
import { handleState } from "~/server/handles";
import { marketForSeller } from "~/server/market";
import { profileForSeller } from "~/server/profile";
import { providerFor } from "~/server/provider";

/**
 * The markdown projection of `now.ever.co/{handle}`, rendered inside the app (D62/D73).
 *
 * # Why an internal route rather than a composer in `serve.mjs`
 *
 * `serve.mjs` is plain Node and cannot import TypeScript, so for as long as it composed the
 * markdown itself, that projection stood on no types at all while HTML and JSON-LD stood on
 * `Profile` and `Market`. D73's "one source rendered N ways, never two templates" was true of two
 * of the three. The cost was measurable: `escrow` was on the wire and in the markdown and could
 * not reach the page, because the page's types had never declared it.
 *
 * This route is the seam that fixes it — the same two loaders the page uses, feeding the same
 * renderer a test can call directly. `serve.mjs` keeps everything it is actually good at: the
 * `.md` alias, `Accept: text/markdown` negotiation, `Vary: accept`, the reserved-name gate and
 * the `/t/` redirects. It forwards here and re-emits the body under its own headers.
 *
 * # Why under `/api/`
 *
 * `api` is a reserved root name (`~/reserved`, itself a copy of the Rust `RESERVED` table), so no
 * seller can ever own this path — the namespace-bleed rule that keeps `/docs.md` from answering
 * as a profile applies here too. The route is public because everything it returns is public, but
 * it is not the canonical address for this content: `X-Robots-Tag: noindex` keeps the duplicate
 * out of search results, and `now.ever.co/{handle}.md` stays the address that is advertised.
 */
export async function GET(event: APIEvent) {
  const handle = event.params.handle ?? "";
  if (handle === "") return new Response("Not found\n", { status: 404 });

  // Both halves independently optional, the same rule the HTML route holds: a profile without a
  // listing is a real seller who is not selling, and a listing without a profile is the whole
  // seeded corpus. Only when NEITHER exists is the name a 404.
  //
  // `catch` on the profile only, matching the behaviour `serve.mjs` had: the card is an
  // enrichment, and a profile read that fails should not take down a live market's projection.
  const headers = {
    "content-type": "text/markdown; charset=utf-8",
    "cache-control": "no-store",
    "x-robots-tag": "noindex",
  };

  let market: Awaited<ReturnType<typeof marketForSeller>>;
  let profile: Awaited<ReturnType<typeof profileForSeller>>;
  try {
    [market, profile] = await Promise.all([
      marketForSeller(handle),
      profileForSeller(handle).catch(() => null),
    ]);
  } catch {
    // An upstream failure is not a seller who does not exist, and this reader cannot tell the two
    // apart from a body alone. The composer this route replaced answered the API's own status
    // with a markdown body, so a caller that branches on the status keeps working; what it must
    // never get is an HTML error page under `Accept: text/markdown`.
    return new Response(`# ${handle}\n\nThis market cannot be read right now. Try again.\n`, {
      status: 503,
      headers,
    });
  }

  if (market === null && profile === null) {
    // A provider's page (spec 046) lives at a handle with no card and no market, and it is asked
    // for BEFORE the held branch below: that branch would say "this handle is taken, nobody has
    // opened a market under it" about a provider listing its sellers, while the HTML lists them
    // and every one of those sellers' twins links here. The same order the HTML route decides in.
    let provider: Awaited<ReturnType<typeof providerFor>>;
    try {
      provider = await providerFor(handle);
    } catch {
      return new Response(`# ${handle}\n\nThis page cannot be read right now. Try again.\n`, {
        status: 503,
        headers,
      });
    }
    if (provider !== null) {
      return new Response(providerMarkdown(provider), { status: 200, headers });
    }
    // The claimed handle: neither half exists, so ask the third question the HTML route now asks —
    // does anybody HOLD this name? A claim writes `account.handle` alone, so a seller between
    // claiming their name and their first save is invisible to both reads above, and answering
    // 404 here would tell an agent the name is for sale at the same moment the page tells a
    // person it is taken. D62's parity is a claim about what the two lanes SAY, not only about
    // which fields they carry.
    //
    // `handleState` never throws — an unreachable API answers "available", which is the state
    // this route was already in — so this cannot turn a 404 into a 503.
    const state = await handleState(handle);
    if (state === "held") {
      return new Response(heldProfileMarkdown(handle), { status: 200, headers });
    }
    // A retired name (D88) is gone, not missing: 410 and the page's sentence, never the 404 body
    // above, which tells an agent the name is for sale.
    if (state === "retired") {
      return new Response(retiredProfileMarkdown(handle), { status: 410, headers });
    }
    return new Response(emptyProfileMarkdown(handle), { status: 404, headers });
  }
  return new Response(renderProfileMarkdown({ handle, profile, market }), { status: 200, headers });
}
