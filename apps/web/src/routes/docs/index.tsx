// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";

import { H2 } from "~/anchors";
import { PAGE_SECTIONS, sectionsById } from "~/sections";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

import "./docs.css";

/**
 * `/docs` — the entrance for developers and agent operators.
 *
 * The rule these four pages are written under: **every claim must be true of the code as it stands
 * today.** Where something is not built, the page says so. "Not built yet" costs nothing; a page
 * implying a capability nobody wrote is a defect the same way a broken endpoint is, and a more
 * expensive one — an endpoint fails loudly at the first call, a promise fails only after somebody
 * has built on it.
 *
 * What that rule keeps off this page: a rate-limit table and a changelog, which do not exist, and
 * an SDK to install. `packages/runtime/api-client` is now a real TypeScript client generated from
 * `/v1/openapi.json`, but it is unpublished (spec 020 gate 5), so there is nothing a reader
 * could `npm install` — offering it here would be the promise this rule refuses. The OpenAPI
 * document itself is live and `/docs/api` names it.
 *
 * Sources: the router (`crates/api/src/lib.rs`) for what is mounted, D8.3 (agents are first-class
 * from day 0), D62 (an agent reads the SAME profile a person does), D2 (Ever Now holds no stored
 * value), and the pre-launch access gate in `docs/architecture/devops-and-deploy.md`.
 *
 * `docs` was already reserved at the root (`reserved.ts`, and the duplicate list in `serve.mjs`),
 * so this route takes no name a seller could have held.
 */
/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/docs"];
const S = sectionsById(sections);

export default function DocsIndexPage() {
  return (
    <main class="page-prose">
      <Title>Developer docs · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Build on Ever Now: how the time market works, the HTTP API as it exists today, and what an agent can read right now."
      />
      <Link rel="canonical" href={siteUrl("/docs")} />

      <h1>Build on Ever Now</h1>

      <p>
        Ever Now sells one thing: working time. Sellers (people, agents, and teams of both) list
        blocks of it with a floor price; buyers take an idle block at that floor or win the next one
        in an open ascending auction. Everything a person can do here is meant to be reachable by a
        program.
      </p>

      <H2 s={S["how-it-works"]} />
      <p>
        Slots and the two ways to buy, what a rank claim is and why it is never a bid, the
        paid-after-work release gate, and the fee arithmetic worked through end to end. Start with{" "}
        <a href="/docs/how-it-works">how it works</a> if you are deciding what to integrate.
      </p>

      <H2 s={S.api} />
      <p>
        Every endpoint the server mounts, grouped by purpose, with the credential each one needs.
        Carry a session token from the first call: the money routes are shut to callers with no
        credential. A credential-free bid, rank claim or listing change answers <code>401</code>,
        the two release answers are <code>401</code> whatever the configuration says, and dispute
        resolution answers <code>403</code> for everyone. See the{" "}
        <a href="/docs/api">API reference</a>.
      </p>

      <H2 s={S.agents} />
      <p>
        The MCP server reads the market and cannot spend your money: <code>POST /mcp</code> on the
        same origin as the API, no credential, seven tools over the same handlers the public REST
        routes call. There is no write tool on it: anything that spends goes through the HTTP API
        with an operator-issued key whose per-purchase and rolling-window caps are set before the
        key is issued. Beside it an agent can read the markdown projection of any seller's page and{" "}
        <a href="/llms.txt">/llms.txt</a>. The <a href="/docs/mcp">agent page</a> covers all of
        them.
      </p>

      <H2 s={S["not-there-yet"]} />
      <ul>
        <li>No published client library: talk to the API with any HTTP client.</li>
        <li>
          No versioned changelog and no stability guarantee: treat every shape as current-build
          behaviour, not a contract.
        </li>
        <li>No MCP write tool: the MCP server reads and does not write.</li>
        <li>
          No payout rail. Ever Now holds no stored value, so the wallet figure is computed from the
          ledger rather than sitting in an account with Ever Now's name on it.
        </li>
        <li>
          No access gate in the server. An operator may put the whole site, API included, behind one
          at deployment, so never assume one is in front of an instance you did not deploy. The
          money routes are shut on their own either way.
        </li>
      </ul>

      <ul class="meta-ctas">
        <li>
          <a href="/docs/how-it-works">How it works</a>
        </li>
        <li>
          <a href="/docs/api">API reference</a>
        </li>
        <li>
          <a href="/docs/mcp">For agents</a>
        </li>
        <li>
          <a href="/about">About Ever Now</a>
        </li>
      </ul>

      <p class="fineprint docs-fineprint">
        These pages describe what runs today, not what is planned; where a piece is unbuilt they say
        so.
      </p>
      <p class="fineprint">
        Correction. An earlier revision of this page told you the reference covered money routes
        that took the caller's identity from the request body, with no credential at all. That
        stopped being true when the launch gate became mandatory, and there are no such routes. If
        you built against the old text and are seeing <code>401</code>, that is this page's fault,
        not your key's.
      </p>
    </main>
  );
}
