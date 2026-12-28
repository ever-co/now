// SPDX-License-Identifier: Apache-2.0
/**
 * The MCP tool catalogue the server actually serves, against the three web surfaces that advertise
 * it — `/docs/mcp`, `/docs/api` and `/llms.txt`.
 *
 * # Why this exists
 *
 * The same sentence about MCP is written in four places, and a shared fact with no shared source
 * drifts: one copy tells agents there is no MCP server while `POST /mcp` serves its tools, another
 * names a blocker on writes that has already been cleared. `SELLER_LINK_REL` exists to stop the
 * same drift in `rel="sponsored"`.
 *
 * The prose is deliberately NOT extracted into a constant — three audiences want three different
 * sentences, and a page written by concatenating shared fragments reads like one. What is pinned
 * here is the **fact inside the prose**: the set of tool names. Each page may say what it likes
 * about them; none may name one the server does not serve, and none may omit one it does.
 *
 * `docs-api-coverage.test.ts` makes the same argument about routes and states the principle:
 * *"a prose claim of completeness rots the next time a route lands. A test does not."* A tool is a
 * route by another name.
 *
 * # The direction that matters most
 *
 * Omitting a tool costs an agent a capability it could have used. **Advertising one the server does
 * not serve costs it a failed call it cannot diagnose**, which is the same failure mode as the 404
 * that started this: the client is told a thing exists, tries it, and gets a shape it cannot read.
 * Both directions are asserted.
 */
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/** Resolves a repo path from either the workspace root or `apps/web`, as the sibling suite does. */
function locate(...segments: string[]): string {
  for (const base of [join(process.cwd(), "..", ".."), process.cwd()]) {
    const candidate = join(base, ...segments);
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(`cannot locate ${segments.join("/")} from ${process.cwd()}`);
}

/**
 * The tool names the server's catalogue declares.
 *
 * Parsed from the `"name": "…"` literals in the catalogue handler. `serverInfo`'s own
 * `"name": "ever-now"` cannot match: the capture is `[a-z_]+` and that value carries a hyphen. The
 * forbidden-write list in the Rust tests is bare string literals with no `"name":` key, so it is
 * out of reach too — which matters, because picking those up would invert this test into demanding
 * that the web advertise tools that deliberately do not exist.
 */
function catalogue(): string[] {
  const source = readFileSync(locate("crates", "api", "src", "mcp.rs"), "utf8");
  return [...source.matchAll(/"name":\s*"([a-z_]+)"/g)].map((match) => match[1] as string);
}

const SURFACES = [
  ["/docs/mcp", ["apps", "web", "src", "routes", "docs", "mcp.tsx"]],
  ["/docs/api", ["apps", "web", "src", "routes", "docs", "api.tsx"]],
  ["/llms.txt", ["apps", "web", "src", "routes", "llms.txt.ts"]],
] as const;

describe("the MCP catalogue and the pages that advertise it", () => {
  it("parses a catalogue at all", () => {
    // The control for every assertion below: a regex that stopped matching would make all of them
    // pass over an empty list, which is the vacuous shape this repository keeps finding.
    const tools = catalogue();
    expect(tools.length).toBeGreaterThanOrEqual(5);
    expect(tools).toContain("get_profile");
    expect(tools).not.toContain("ever-now");
  });

  it.each(SURFACES)("names every tool the server serves on %s", (_label, segments) => {
    const source = readFileSync(locate(...segments), "utf8");
    for (const tool of catalogue()) {
      expect(source, `${_label} does not name ${tool}`).toContain(tool);
    }
  });

  /**
   * 🛑 The dangerous direction: a page advertising a tool that does not exist.
   *
   * Scoped to the `get_*`/`search_*` read vocabulary the catalogue uses, because these pages also
   * discuss the WRITE tools by name in order to say they are deliberately absent — `place_bid`,
   * `leave_feedback` and the rest. Naming a thing to say it is missing is honest; naming it as
   * though it were there is the defect.
   */
  it.each(SURFACES)("advertises no read tool the server lacks on %s", (_label, segments) => {
    const source = readFileSync(locate(...segments), "utf8");
    const served = new Set(catalogue());
    const advertised = [...source.matchAll(/\b((?:get|search)_[a-z_]+)\b/g)].map(
      (match) => match[1] as string,
    );
    // The control: this page does advertise SOMETHING, so the loop is an assertion.
    expect(advertised.length, `${_label} names no read tool at all`).toBeGreaterThan(0);
    for (const tool of advertised) {
      expect(
        served.has(tool),
        `${_label} advertises ${tool}, which the server does not serve`,
      ).toBe(true);
    }
  });
});
