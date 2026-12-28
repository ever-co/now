// SPDX-License-Identifier: Apache-2.0
/**
 * The three developer pages agree about who the money routes let in.
 *
 * ## The defect this is written after
 *
 * `/docs/api` was rewritten once already for exactly this, and its own correction note says why:
 * the old text "was wrong in the dangerous direction — it told operators the money routes were
 * open when they were closed". That pass fixed the reference and left the two pages that LEAD a
 * reader to the reference carrying the original claim. `/docs` said the reference documented
 * "the routes that still accept an anonymous, body-supplied identity"; `/docs/mcp` said "several
 * money routes still accept a body-supplied identity for callers with no credential" and that
 * both facts were "spelled out in the reference" — which by then said the opposite.
 *
 * An agent author reads the hub page first. Being told to expect an open lane and then meeting a
 * `401` is the most expensive way to learn this, because the natural diagnosis is that the token
 * is wrong rather than that the page is.
 *
 * ## What is actually true, and where it is enforced
 *
 * `crates/api/src/lib.rs::require_auth_from_config` returns the closed posture for an absent value
 * and for `1`, and returns an `Err` — refusing to boot — for every other value. There is no
 * bootable server with an open money API, so no page may describe one.
 *
 * ## The rule this asserts, and why it is not a banned-words list
 *
 * `bidder`, `seller` and `buyer` are still on the wire and a page may legitimately name them; a
 * gate that forbade the words would push these pages into silence about a real field. So the rule
 * is per SENTENCE: a sentence about a body-supplied identity must also carry the refusal. Mention
 * it with the `401` and you pass; mention it as a capability and you do not. Both shipped
 * sentences are asserted below to trip it, so a loosened pattern cannot quietly make this green.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import type { Component } from "solid-js";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it } from "vitest";
import ApiDocsPage from "./routes/docs/api";
import DocsIndexPage from "./routes/docs/index";
import McpDocsPage from "./routes/docs/mcp";

// Nothing here may reach the network; port 9 is discard.
process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";

const PAGES: Record<string, Component> = {
  "/docs": DocsIndexPage,
  "/docs/api": ApiDocsPage,
  "/docs/mcp": McpDocsPage,
};

/** The prose a reader actually meets: rendered, de-tagged, whitespace normalised. */
function textOf(path: string, Page: Component): string {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  const html = provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url={path}>
          <Route path={path} component={Page} />
        </Router>
      </MetaProvider>
    )),
  );
  return html
    .replace(/<[^>]*>/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .replace(/&#39;|&apos;/g, "'")
    .replace(/&quot;/g, '"')
    .replace(/\s+/g, " ")
    .trim();
}

const RENDERED = Object.entries(PAGES).map(([path, Page]) => ({ path, text: textOf(path, Page) }));

/**
 * A sentence that is about an identity the CALLER supplies rather than one a credential proves.
 *
 * `no credential` and `credential-free` are deliberately NOT triggers, though the first draft of
 * this file had them and went red on two true sentences for it. They are the honest vocabulary of
 * a page that documents public reads: `/docs/api` heads its public-read group "No credential" and
 * says of the events stream "answers ok even when no credential was presented" — both correct,
 * neither a money route. What is never correct is describing an identity that arrives in the
 * request body as something a route honours.
 */
const ABOUT_BODY_IDENTITY = /body-supplied|caller-supplied|supplied in the request body|anonymous/i;

/** The refusal that must travel with it. */
const CARRIES_THE_REFUSAL = /\b401\b|\b403\b|refus|reject|closed|shut|is not accepted|denied/i;

const sentences = (text: string) => text.split(/(?<=[.!?])\s+/).filter((s) => s.trim() !== "");

/** The predicate under test, so the pages and the known-bad controls run through one instrument. */
function openLaneClaims(text: string): string[] {
  return sentences(text).filter((s) => ABOUT_BODY_IDENTITY.test(s) && !CARRIES_THE_REFUSAL.test(s));
}

describe("the developer pages agree about the auth posture", () => {
  it("rendered all three — the control for every absence below", () => {
    // Without this, an import that resolved to nothing would make each assertion pass by having
    // no prose to disagree with. The marker is a phrase every one of these pages must contain.
    expect(RENDERED).toHaveLength(3);
    for (const { path, text } of RENDERED) {
      expect(text.length, path).toBeGreaterThan(500);
      expect(text.toLowerCase(), path).toContain("ever now");
    }
  });

  it.each(RENDERED)("$path never describes a money route as open", ({ path, text }) => {
    const claims = openLaneClaims(text);
    expect(claims, `${path}\n${claims.join("\n")}`).toEqual([]);
  });

  it.each(RENDERED)("$path states the refusal a credential-free caller gets", ({ path, text }) => {
    // The positive half. A page can satisfy the rule above by saying nothing at all, and silence
    // on this is what sent an agent author to write the token-free client in the first place.
    expect(text, path).toMatch(/\b401\b/);
  });

  /**
   * The known-bad controls: the two sentences that were live, plus the mention-with-refusal form
   * that must stay legal. Without the third, a pattern tightened into a banned-words list would
   * pass this file while forbidding the pages from naming a field that really is on the wire.
   */
  it("would catch both sentences it was written for, and permits the honest form", () => {
    const shipped = [
      "Every endpoint the server actually mounts, grouped by purpose, each with its authentication requirement stated in place — including the routes that still accept an anonymous, body-supplied identity.",
      "Note also that the whole API sits behind the pre-launch access gate, and that several money routes still accept a body-supplied identity for callers with no credential.",
    ];
    for (const sentence of shipped) {
      expect(openLaneClaims(sentence), sentence).toHaveLength(1);
    }
    const honest =
      "The bidder, seller and buyer fields are still on the wire, but a request that leans on one instead of a session token is refused with 401.";
    expect(openLaneClaims(honest), honest).toEqual([]);
  });
});
