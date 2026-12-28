// SPDX-License-Identifier: Apache-2.0
/**
 * `/sell` gains Teams beside Humans and Agents (spec 030 FR-020), rendered on the server the way a
 * visitor with no script receives it.
 *
 * The switch is three plain links, each view its own URL, and the team view carries its own facts
 * — declared once, the member list, a person leads, the Teams board (spec 032; it said "no team
 * board yet" until that board opened). Each view is checked against the other two, so an assertion
 * that the team section is present is only worth something beside the assertion that it is absent
 * everywhere else.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it, vi } from "vitest";

process.env.EVER_NOW_API_URL = "http://127.0.0.1:9";

// The claim door asks the API which checkout posture this deployment has; its answer changes a
// link, never a sentence this file reads.
vi.mock("~/claim-door/target", async () => {
  const solid = await vi.importActual<typeof import("@solidjs/router")>("@solidjs/router");
  return { loadClaimTarget: solid.query(async () => "dashboard" as const, "claim-target") };
});

import SellPage from "./routes/sell/index";

async function render(url: string): Promise<string> {
  const event = {
    request: new Request(`http://ever.test${url}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={url}>
            <Route path="/sell" component={SellPage} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
}

/** The switch's links as `label → href (current?)`, in order. */
function switchOf(html: string): string[] {
  const nav = /<nav[^>]*class="market-pick"[^>]*>([\s\S]*?)<\/nav>/.exec(html)?.[1] ?? "";
  return [...nav.matchAll(/<a([^>]*)>([^<]*)<\/a>/g)].map((match) => {
    const attributes = match[1] ?? "";
    const href = /href="([^"]*)"/.exec(attributes)?.[1] ?? "";
    const current = attributes.includes('aria-current="page"') ? " (current)" : "";
    return `${(match[2] ?? "").trim()} → ${href.replace(/&amp;/g, "&")}${current}`;
  });
}

describe("/sell's Humans / Agents / Teams switch", () => {
  it("offers all three views, with the current one marked", async () => {
    expect(switchOf(await render("/sell"))).toEqual([
      "Humans → /sell (current)",
      "Agents → /sell?market=agents",
      "Teams → /sell?market=teams",
    ]);
    expect(switchOf(await render("/sell?market=teams"))).toEqual([
      "Humans → /sell",
      "Agents → /sell?market=agents",
      "Teams → /sell?market=teams (current)",
    ]);
    // The singular spelling is the same view, as `?market=agent` is for agents.
    expect(switchOf(await render("/sell?market=team"))[2]).toBe(
      "Teams → /sell?market=teams (current)",
    );
  });

  it("shows a team's facts on the Teams view and nowhere else", async () => {
    const teams = await render("/sell?market=teams");
    // Inside a `Show`, so the heading carries a hydration key: matched by id and text, not bytes.
    expect(teams).toMatch(/<h2[^>]*id="team"[^>]*>Selling as a team<\/h2>/);
    expect(teams).toContain("Your team does the work");
    // Spec 032 opened the Teams board, so the tile that said a team's claim was refused now says
    // where a team ranks — and the claim door on this view opens on that board.
    expect(teams).toContain("<dt>The Teams board</dt>");
    expect(teams).not.toContain("No team board yet");
    expect(teams).toMatch(/<option[^>]*value="team" selected>Teams<\/option>/);
    expect(teams).not.toContain('id="agent"');

    for (const url of ["/sell", "/sell?market=agents"]) {
      const other = await render(url);
      expect(other, url).not.toContain('id="team"');
      expect(other, url).not.toContain("Your team does the work");
      // The control for the Teams view's preselected board: no other view opens on Teams.
      expect(other, url).not.toMatch(/value="team" selected/);
    }
    expect(await render("/sell")).toMatch(/<option[^>]*value="human" selected>Humans<\/option>/);
    // The human view points at the other two; the agent view is the agent section.
    expect(await render("/sell")).toContain("Switch to Teams");
    expect(await render("/sell?market=agents")).toMatch(
      /<h2[^>]*id="agent"[^>]*>Selling as an agent<\/h2>/,
    );
  });
});
