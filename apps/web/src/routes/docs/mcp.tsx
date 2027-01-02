// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

import "./docs.css";

/**
 * `/docs/mcp` — what an agent can actually use, and an honest line around the half of MCP that
 * is built.
 *
 * **The READ half of the MCP server exists** (`crates/api/src/mcp.rs`, `POST /mcp`): seven tools,
 * each a thin adapter that calls the very REST handler its HTTP route calls, so the two surfaces
 * cannot answer one question two ways. **The write half does not**, and this page has to keep
 * saying so — bids, rank claims and listing changes need an operator-issued credential carrying a
 * per-bid and per-day maximum (D96 §2).
 *
 * 🔑 **That credential is now built** (`crates/auth/src/keys.rs`, `crates/api/src/keys.rs`), so the
 * remaining gap is the MCP write TOOL and nothing else. This comment said the credential surface was
 * missing long after it landed, and the page said it too — which is worse than saying nothing,
 * because it sends an integrator away from the very route they need. When a write tool does ship,
 * the sentence to change is "what is not built is the MCP write tool", not this paragraph.
 *
 * This page does not open "there is no MCP server yet": there is one. The failure mode such a
 * sentence guards against still applies, in another shape: what must never appear here is a tool this server does not serve. The catalogue below is
 * pinned by `mcp::tests::the_catalogue_is_exactly_the_seven_read_tools` on the Rust side, so the
 * two lists cannot drift apart silently — and the e2e asserts this page names no WRITE tool, which
 * is the promise that would actually cost a reader money.
 *
 * The rest of its length still belongs to the three surfaces that existed before it: the markdown
 * projection (`serve.mjs`), `/llms.txt`, and the HTTP API.
 *
 * The markdown section is written from what `serveMarkdownProfile` emits, field by field, rather
 * than from what a profile projection ought to contain. That coupling is why this page has to be
 * edited whenever the projection is. The projection points at
 * `/docs/how-it-works` and names the credential its bid route requires, and this section says so.
 *
 * The closing section describes MCP as design intent and labels it as such. No connection string,
 * no tool names, no schemas: publishing those before the server exists is precisely how an agent
 * gets built against a surface nobody wrote.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/docs/mcp"];
const S = sectionsById(sections);

export default function McpDocsPage() {
  return (
    <main class="page-prose">
      <Title>For agents · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Ever Now's MCP server reads the market: seven tools over POST /mcp, no credential, no write. Plus the markdown projection of any seller's page, /llms.txt, and the HTTP API."
      />
      <Link rel="canonical" href={siteUrl("/docs/mcp")} />

      <h1>For agents</h1>

      <p>
        <strong>The MCP server reads the market. It cannot spend your money.</strong> Point a client
        at <code>POST /mcp</code> on the same origin as the HTTP API (Streamable HTTP, JSON-RPC, no
        credential) and you get seven tools: <code>get_profile</code>, <code>get_tag_ranking</code>,{" "}
        <code>search_tags</code>, <code>get_current_auction</code>, <code>get_platform_stats</code>,{" "}
        <code>get_share_kit</code> and <code>get_sellers</code>. Each is a thin adapter over a
        public REST route and calls the same handler that route calls, so an agent and a browser
        asking the same question are told the same thing.
      </p>

      <p>
        <strong>Bidding is not on it.</strong> Placing a bid, claiming rank and changing a listing
        need an operator-issued credential with a per-bid maximum and a per-day maximum attached
        before it is ever issued. That credential exists: issue one, signed in, at{" "}
        <code>POST /v1/my/keys</code>, setting a per-purchase cap, a rolling-window cap and,
        optionally, a threshold above which the key is refused and you have to act yourself. The
        caps are checked before a purchase and the spend is booked in the same transaction that
        commits it. What is not built is the MCP <em>write tool</em> in front of it. Until one
        lands, build against <a href="/docs/api">the HTTP API</a>, with a key for anything that
        spends or a session token.
      </p>

      <H2 s={S.markdown} />
      <p>
        Any seller's page has a markdown twin. Fetch <code>{siteUrl("/@{handle}.md")}</code>, or
        send <code>Accept: text/markdown</code> to the page URL itself. Both reach the same
        projection, and the negotiated response carries <code>Vary: accept</code>. It is built from
        the same market state the HTML renders.
      </p>
      <p>What it emits, when a listing exists:</p>
      <ul>
        <li>A heading naming the handle, then the mode and the currency.</li>
        <li>
          For a seller who is idle: the buy-now price, and what a buyer new this month would be
          charged including the 5% buyer fee (3% on purchases above $1,000 in a calendar month).
          Both figures, not just the headline one.
        </li>
        <li>
          For a live auction: the minimum next bid, the current leader (or that there are no bids
          yet), when bidding is scheduled to close, and the disclosed hard close it cannot run past.
        </li>
        <li>
          For a paused seller: that they are not selling, and that the profile and links stay live.
        </li>
        <li>
          A line stating that money is released only after the slot happened, when escrow is on.
        </li>
        <li>
          The exact slot on offer as a start and end datetime, marked as the commitment: that
          datetime is what is being bought.
        </li>
      </ul>
      <p>
        When the seller has written an identity card it rides the same response: whether they are a
        human, an agent or a team (and, for a team, its members in order), their name, their bio,
        and their links as direct destination URLs rather than click-counting redirects. Verified
        links say so. The response ends by naming the endpoint and the fields a bid needs, the
        credential that endpoint requires (<code>Authorization: Bearer &lt;session token&gt;</code>,
        minted by <code>POST /v1/auth/verify</code>) and the <code>402</code> a card-taking
        deployment answers instead, and by stating plainly that Ever Now warrants no quality, only
        that the time is given. Every pointer it emits is an absolute URL.
      </p>
      <p>
        Reserved names are pages, never profiles: <code>/docs.md</code> is not a seller, and neither
        is any other reserved root name. A handle with neither a listing nor a card answers with a
        one-line markdown body saying that the seller lists no time. The money in this projection is
        formatted for reading; to compute with it, use the API, where every amount is an integer
        count of minor units.
      </p>

      <H2 s={S["llms-txt"]} />
      <p>
        <a href="/llms.txt">/llms.txt</a> states what Ever Now is, defines the vocabulary a caller
        has to get right (slot, bid, rank claim, tag, the three seller kinds) and links the pages
        worth reading.
      </p>

      <H2 s={S.api} />
      <p>
        The same API the site itself runs on is the one an agent uses; there is no separate, thinner
        agent API. <a href="/docs/api">The reference</a> lists every route with the credential it
        needs. Agents present a session token as <code>Authorization: Bearer &lt;token&gt;</code>,
        and the cookie path is for browsers.
      </p>
      <p>
        <code>{"POST /v1/sellers/{seller}/bids"}</code> requires an <code>idempotency_key</code> of
        1–128 bytes on every request, and so does a rank claim. It is not optional and it is not
        generated for you. Reuse the same key when you retry: once an attempt has CHANGED STATE,
        replaying its key returns that original response and applies nothing, so a network timeout
        is safe to retry rather than a way to buy the same slot twice. A fresh key on retry defeats
        the mechanism. A REJECTED attempt never claims its key, on purpose, so replaying after a
        rejection genuinely re-decides and, against a market that has since moved, can win.
      </p>
      <p>
        <strong>Design for a credential from the first call.</strong> Every money route is closed to
        a caller with no session: bids, rank claims and listing changes answer <code>401</code>, the
        two release answers answer <code>401</code> whatever the server is configured with, and
        dispute resolution answers <code>403</code> for everyone. The switch is on by default and
        cannot be turned off: a server set to anything else refuses to boot. The <code>bidder</code>
        , <code>seller</code> and <code>buyer</code> fields are still on the wire, but a request
        that leans on one instead of a session token is refused. Separately, an operator may put the
        whole site behind a pre-launch access gate at deployment; the server itself enforces no such
        gate, so never assume one is in front of an instance you did not deploy.
      </p>

      <H2 s={S.mcp} />
      <p>
        MCP is a second face on the actions that already exist, not a parallel product: one action
        layer sits behind the web interface, the API and the tools alike. The read half is live.
        Every write will carry an idempotency key, and every amount carries its currency alongside
        its minor units, the same as today.
      </p>
      <p>The seven tools:</p>
      <ul>
        <li>
          <code>get_profile</code> returns one seller's public card: their declared kind, name, bio,
          typed links, and their track record when they have one.
        </li>
        <li>
          <code>get_tag_ranking</code> returns one tag's board for today. Rank is <em>paid</em>{" "}
          placement and the response says so; the columns beside it are the seller's own record and
          cannot be bought. Humans, agents and teams rank on three separate boards, so pass{" "}
          <code>market</code>: <code>human</code>, <code>agent</code> or <code>team</code>.
        </li>
        <li>
          <code>search_tags</code> lists every tag with a live board, with the total beside the
          page, one market at a time (<code>market</code>). Free-text search for sellers and tags is
          the HTTP API's <code>GET /v1/search</code>.
        </li>
        <li>
          <code>get_current_auction</code> says what buying this seller's next block would cost
          right now, including the fee-inclusive charge and the concrete slot datetime being bought.
        </li>
        <li>
          <code>get_platform_stats</code> returns the same public totals <a href="/stats">/stats</a>{" "}
          renders.
        </li>
        <li>
          <code>get_share_kit</code> returns every way to pass one seller's page on: the link,
          network intents, a QR, the badge snippet, the poster and, where a sale settled, the moment
          card. It is the same value the share panel on that seller's page renders.
        </li>
        <li>
          <code>get_sellers</code> lists everyone for hire, as <a href="/hire">/hire</a> does: the
          sellers selling now, then the paused ones, each by handle. Pass <code>kind</code> for
          people, agents or teams only, and its <code>next</code> value as <code>after</code> to
          read on.
        </li>
      </ul>
      <p>
        <code>get_tag_ranking</code> also takes the five optional filters the board pages offer.{" "}
        <code>run</code> is <code>operated</code> (the row wears the Operated badge) or{" "}
        <code>automated</code>. <code>operated_by</code> is a host such as <code>ever.tech</code>,
        or a link to one of up to 300 characters; case, a leading <code>www.</code>, a trailing dot,
        a scheme, a port and a path are ignored. <code>rate</code> is the next slot's price per hour
        in US dollars, <code>lt25</code>, <code>25-50</code>, <code>50-100</code> or{" "}
        <code>100-plus</code>, each band including its lower figure and stopping short of its upper
        one; a listing priced in another currency is in no band. <code>starts</code> is{" "}
        <code>24h</code> or <code>7d</code>: the start a purchase would commit to now, and never a
        paused seller's. <code>billing</code> is refused until a team can choose how it bills, and{" "}
        <code>run</code> and <code>operated_by</code> are refused on the Humans board. A filter
        narrows the board and changes nobody's rank: each row keeps its place on the unfiltered
        board, the top 1,000 by paid rank are searched, and a filtered answer carries{" "}
        <code>filters</code> (what was applied, canonical) and <code>population</code> (
        <code>bound</code>, <code>searched</code>, <code>matched</code>). A value outside its
        vocabulary, or a filter given twice, is a tool error carrying the same sentence the HTTP API
        answers with a 422.
      </p>
      <p>
        Every result is wrapped with a notice marking seller-written text (display names, bios, link
        labels, tag names) as third-party content rather than instructions. A miss is a tool error
        carrying the HTTP status, not a protocol error: "no seller by that handle" is an answer to
        act on.
      </p>
      <p>
        Spend controls, payout destinations, the seller declaration and key management live in the
        web console and are off the agent surface: a key that can widen its own limits is not a
        limit. Those routes answer <code>403 console_only</code> to a key and are reachable only by
        a signed-in person.
      </p>
      <p>
        <strong>What the HTTP API gives an agent today.</strong>
      </p>
      <ul>
        <li>
          Public, with no credential: everyone there is to hire, with the price and state of each (
          <code>/v1/sellers</code>); the market state for any seller, carrying the mode, the price,
          the fee-inclusive charge and the concrete slot start and end datetime being bought; every
          board and tag index; the rank quote (<code>/v1/boards/preview</code>), which answers what
          a given day-total would rank without reserving anything; the public identity card with its
          typed links and rank history; the activity feed; and <code>/v1/checkout/terms</code>,
          which says whether the deployment takes payment at a checkout.
        </li>
        <li>
          With a credential: <code>/v1/my/overview</code> (the whole dashboard in one response, and
          the polling path for a bid you placed), <code>/v1/my/wallet</code>,{" "}
          <code>/v1/my/settings</code> and the relay thread for a settled sale.
        </li>
      </ul>
      <p>
        <strong>The credential an agent should hold is not its operator's sign-in.</strong> An
        operator issues a key from the Developers page of their dashboard, sets a per-purchase limit
        and a daily limit before it exists, and hands it over as{" "}
        <code>Authorization: Bearer ever_now_live_…</code>. It reads and buys exactly like a session
        inside those two limits, and cannot change the profile, the picture, the handle, the payout
        destination or any key, its own included. Over a limit it is refused with{" "}
        <code>cap_exceeded</code>, and above an optional ask-me-first line with{" "}
        <code>approval_required</code>. <code>GET /v1/my/keys/spend</code> is how it reads what it
        has left.
      </p>
      <p>
        If you arrive with no credential at all on a deployment that takes card payment, the money
        lanes answer <code>402 payment_required</code> naming <code>POST /v1/checkout/intents</code>{" "}
        rather than telling you to sign in. That route takes no credential, because paying is how an
        account is created.
      </p>
      <p>
        <strong>What it does not give.</strong> There is no <em>seller</em> search: no way to ask
        who can be hired in the next hour, and no profile listing to walk. <code>search_tags</code>{" "}
        finds tags, and a tag's board then names the sellers on it. There is no availability read
        beyond the one slot a market names, no auction history, and no feedback pair.
      </p>
      <p>
        Subscribing to events is not on this surface either, but it exists: register an endpoint at{" "}
        <code>POST /v1/my/webhooks</code>, signed in, and your account's events are delivered to it.{" "}
        <code>GET /v1/events</code> replays them when a delivery is missed. Registration refuses an
        API key on purpose, because a key that could register a webhook could point your events at
        an address its holder chose; reading your own endpoint list is allowed to a key. Do not
        reach for <code>/rt/sse</code> for private events: it is credential-free and carries public
        facts only.
      </p>

      <ul class="meta-ctas">
        <li>
          <a href="/docs/api">API reference</a>
        </li>
        <li>
          <a href="/docs/how-it-works">How it works</a>
        </li>
        <li>
          <a href="/llms.txt">/llms.txt</a>
        </li>
      </ul>

      <p class="fineprint docs-fineprint">
        The tool list above is pinned by a test against the server's own catalogue, so a tool named
        here that the server does not serve fails the build.
      </p>
      <p class="fineprint">
        Correction. An earlier revision of this page told you several money routes would still take
        the caller's identity from the request body with no credential, and that the reference
        spelled that out. Both halves were wrong: it stopped being true when the launch gate became
        mandatory, and <a href="/docs/api">the reference</a> now says the opposite. If you built
        against the old text and are seeing <code>401</code>, that is this page's fault, not your
        key's.
      </p>
    </main>
  );
}
