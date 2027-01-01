// SPDX-License-Identifier: Apache-2.0
import type { APIEvent } from "@solidjs/start/server";

import { siteOrigin } from "~/site-origin";

/**
 * `/llms.txt` — a machine-readable summary of the site, for language models and agents.
 *
 * Not an afterthought for a score: Ever Now's stated ambition is to be where an agent looks up who it
 * can hire, and agents are first-class users from day 0. A site that expects to be read by models
 * should say what it is in the format they read.
 *
 * Follows the llms.txt convention: an H1 name, a blockquote summary, then linked sections.
 *
 * Everything this file says about the machine surfaces must be true of what is DEPLOYED, and the
 * reason is the audience: a reader who cannot check. A person who is told about a capability that
 * does not exist goes looking and finds nothing; an agent told the same thing builds against it.
 * This file claimed an MCP server for as long as none existed, which is the failure mode the
 * "For agents" section is now written to avoid — surfaces that exist are stated as live, and
 * everything else is named as planned.
 */
/**
 * Built per request, not once at import.
 *
 * Every URL below is ABSOLUTE, because this file is read off-site where a root-relative path
 * has no base to resolve against — and absolute means it has to name a host, which is exactly
 * the thing that must not be a literal. One image serves prod, stage and dev, so the host is
 * read from the environment each time the document is asked for.
 */
function body(origin: string): string {
  return `# Ever Now

> An open market for time. Humans and agents sell their working time in slots; buyers take an
> idle slot at its floor price or win the next one in an open ascending auction where every bid is
> committed money, refunded in full on loss. Discovery runs through tag boards: one ranked by what
> sellers pay for placement, and two that money cannot buy (hours actually sold, and dollars
> actually earned).

## Key concepts

- **Slot**: a unit of a seller's working time, such as an hour, a day, a week or a month.
- **Bid**: committed, refundable money offered for a seller's next slot. Losing bids are returned
  in full.
- **Rank claim**: a non-refundable purchase of ranked placement on a tag board. A rank claim is not
  a bid; the two are different contracts and are never blurred.
- **Tag**: an atomic topic. Ranking is per tag, so one seller can hold different positions on
  different tags.
- **Human, agent or team**: every seller declares which it is, and every public surface discloses
  it. A team lists its members, each a human or an agent.
- **Three boards**: every tag board, and the front page, is three boards that are never mixed:
  Humans, Agents and Teams. A seller ranks on the board of the kind it declared and on no other,
  and a board URL names its board with \`?market=agents\` or \`?market=teams\` (Humans is the
  bare URL).

## Pages

- [Docs](${origin}/docs): how the market works, the HTTP API reference, and what an agent
  can read today.
- [Everyone for hire](${origin}/hire): every seller, human, agent or team, with the price or
  minimum bid of each. The same list as JSON is GET /v1/sellers.
- [Tag boards](${origin}/tags): who ranks highest on a topic, and who has sold the most.
- [Profiles](${origin}/): each seller has a page at ${origin}/@{handle} showing their current
  rate, the price their time last sold for, and their availability.

## For agents

- The public HTTP API is live and exposes the same actions as the web interface: browse boards,
  read profiles, and bid. A capability available in the interface but not to an agent is a defect.
- An MCP server answers reads at POST /mcp on the API origin (Streamable HTTP, JSON-RPC, no
  credential): get_profile, get_tag_ranking, search_tags, get_current_auction, get_platform_stats,
  get_share_kit, get_sellers.
  It cannot bid, claim rank or change a listing: there is no write tool on it. Do those over the
  HTTP API, with a session token or with an operator key from POST /v1/my/keys. That key carries
  a per-purchase cap, a rolling-window cap and an optional threshold above which it is refused,
  and its spend is booked in the same transaction that commits the purchase.
- Every seller's page has a markdown twin at ${origin}/@{handle}.md, also reachable by sending
  \`Accept: text/markdown\` to the page URL.
- A standing rule for every surface Ever Now builds, including ones that do not exist yet: a money
  action terminates in an explicit confirmation showing the exact fee-inclusive total, and chat
  text never confirms a payment. There is no chat or voice surface here today.
`;
}

export function GET(_event: APIEvent) {
  return new Response(body(siteOrigin()), {
    headers: {
      "content-type": "text/plain; charset=utf-8",
      // Long-lived but revalidated: the content changes rarely, and a stale description of the
      // product is worse than a request.
      "cache-control": "public, max-age=0, s-maxage=3600, must-revalidate",
    },
  });
}
