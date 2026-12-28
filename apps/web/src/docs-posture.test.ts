// SPDX-License-Identifier: Apache-2.0
/**
 * The docs pages must not tell an operator the money routes are open.
 *
 * D77 closed every credential-free money lane and made the switch refuse to boot in any other
 * posture (`crates/api/src/lib.rs::require_auth_from_config`). `/docs/api` was rewritten for
 * exactly that reason and carries a "Correction" paragraph describing the old wording as wrong in
 * the dangerous direction. But the two pages that FUNNEL agents into that reference — `/docs` and
 * `/docs/mcp` — kept the pre-D77 sentences for weeks after, so the honest page was reachable only
 * through two dishonest ones.
 *
 * This is the guard against that recurring. It is a text scan rather than a render, because the
 * failure mode is a sentence somebody writes, not a component that misbehaves — and a scan catches
 * it in a page that has no test of its own yet.
 */

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * From the working directory rather than `new URL("./routes", import.meta.url)`.
 *
 * Vite rewrites that expression when the target resolves to an ASSET, which is why the pattern
 * works in `anchors.contrast.test.ts` (it names a stylesheet) and throws "The URL must be of
 * scheme file" here (it names a directory). Vitest runs with `apps/web` as its root; the second
 * candidate covers a run invoked from the repository root instead, and the first assertion below
 * is the control that fails loudly if neither is right rather than scanning an empty list.
 */
function routesDir(): string {
  for (const candidate of [
    join(process.cwd(), "src", "routes"),
    join(process.cwd(), "apps", "web", "src", "routes"),
  ]) {
    if (existsSync(candidate)) return candidate;
  }
  throw new Error(`cannot locate apps/web/src/routes from ${process.cwd()}`);
}

/**
 * Wordings that asserted the pre-D77 posture. Each is the literal text that shipped, not a
 * paraphrase: a guard written against a paraphrase passes while the real sentence is on the page.
 */
const RETIRED = ["body-supplied identity", "still accept an anonymous", "routes are open"];

/**
 * The one file allowed to contain them. `docs/api.tsx` NARRATES the superseded wording inside its
 * own "Correction" paragraph and its header comment, which is the opposite of asserting it — an
 * operator who built against the old text needs to be able to find out why they are seeing 401.
 */
const NARRATES_THE_OLD_WORDING = "api.tsx";

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = join(dir, entry.name);
    if (entry.isDirectory()) out.push(...walk(full));
    else if (/\.(tsx|ts)$/.test(entry.name)) out.push(full);
  }
  return out;
}

describe("the docs pages state the post-D77 posture", () => {
  const ROUTES = routesDir();
  const files = walk(ROUTES);

  it("finds route files at all", () => {
    // The control. A broken path would make every assertion below pass over an empty list, which
    // is the classic way a guard like this goes green while the page it guards is wrong.
    expect(files.length).toBeGreaterThan(20);
    expect(files.some((f) => f.endsWith(join("docs", "mcp.tsx")))).toBe(true);
    expect(files.some((f) => f.endsWith(join("docs", "index.tsx")))).toBe(true);
  });

  it("no route asserts the retired open-money-route wording", () => {
    const offenders: string[] = [];
    for (const file of files) {
      if (file.endsWith(NARRATES_THE_OLD_WORDING)) continue;
      const text = readFileSync(file, "utf8");
      for (const phrase of RETIRED) {
        if (text.includes(phrase)) offenders.push(`${file}: ${phrase}`);
      }
    }
    expect(offenders).toEqual([]);
  });

  it("the control: docs/api.tsx does still narrate it, so the scan is looking at real text", () => {
    const api = readFileSync(join(ROUTES, "docs", "api.tsx"), "utf8");
    expect(api).toContain("body-supplied identity");
    expect(api).toContain("Correction.");
  });

  it("both funnel pages state the closed posture and carry their own correction", () => {
    for (const page of ["index.tsx", "mcp.tsx"]) {
      const text = readFileSync(join(ROUTES, "docs", page), "utf8");
      expect(text).toContain("Correction.");
      expect(text).toMatch(/401/);
      expect(text).toMatch(/403/);
    }
  });
});
