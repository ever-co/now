// SPDX-License-Identifier: Apache-2.0
/**
 * The agent-readable projection (rulings D62/D73): the same market state the
 * HTML renders, reachable as markdown by the two mechanisms with measured consumers — the `.md`
 * alias and `Accept: text/markdown` — and JSON-LD on the HTML page itself. Both lanes live at
 * the ROOT (`/{handle}.md`, `/{handle}`) since the market moved there; the legacy `/t/` lanes
 * answer 301 and are held by `root-handles.spec.ts`.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { ORIGIN, putListing, uniqueHandle } from "./helpers";

// The stack under test, from the one place that decides it. A copied literal here is what
// pointed this file at a stack that was not running the moment a second posture existed.
const WEB = E2E_WEB;

test("the .md alias serves a markdown projection of the market", async () => {
  const handle = uniqueHandle("e2e-md");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  const response = await fetch(`${WEB}/@${handle}.md`);
  expect(response.status).toBe(200);
  expect(response.headers.get("content-type")).toContain("text/markdown");
  const body = await response.text();
  expect(body).toContain(`# ${handle} · time for sale on Ever Now`);
  expect(body).toContain("Take-it-now price: $60.00");
  expect(body).toContain("charged $63.00");
  // D36 holds on this surface too: the projection names the exact slot as the commitment.
  expect(body).toMatch(/The exact slot on offer: \d{4}-\d{2}-\d{2}T/);
  // D35's disclosure follows the profile everywhere.
  expect(body).toContain("warrants no quality");

  // ── the closing block has to be EXECUTABLE, not merely present ──────────────────────────────
  //
  // An action line that names the endpoint and the fields but no credential is one a machine
  // cannot follow: following it exactly answers `401 sign in to bid` — a sentence written for a
  // person, on a surface only machines read. Post-D77 the gate is on by default and a server configured otherwise refuses
  // to boot, so the header is not optional anywhere.
  expect(body).toContain("Authorization: Bearer");
  expect(body).toContain("POST /v1/auth/verify");

  // And the pointer beside it has to POINT somewhere. `/quality-and-trust` is a route this app
  // does not have, and a test that asserted only the sentence would stay green while every seller
  // linked to a 404. Assert the absence AND resolve the URL the projection actually emits, so a
  // pointer cannot rot silently.
  expect(body).not.toContain("/quality-and-trust");
  // The origin the stack is served from — see `helpers.ts::ORIGIN`.
  const pointers = body
    .split(ORIGIN)
    .slice(1)
    .map((rest) => {
      // Each stage of the walk is named and checked rather than chained, because an indexed
      // field is honestly `string | undefined` and the two branches below are not the same thing
      // as a pointer that is merely wrong: `split` always hands back at least one field, so if
      // either ever holds, the PARSE broke. That case has to be loud, because a parse that
      // quietly produced an empty pointer would be fetched as the site root — which answers 200,
      // and every rotted link in the projection would read as healthy.
      const [upToFirstSpace] = rest.split(" ");
      if (upToFirstSpace === undefined) {
        throw new Error(`splitting the text after an origin on spaces yielded nothing: ${rest}`);
      }
      const [upToFirstNewline] = upToFirstSpace.split("\n");
      if (upToFirstNewline === undefined) {
        throw new Error(
          `splitting the first word after an origin on newlines yielded nothing: ${upToFirstSpace}`,
        );
      }
      return upToFirstNewline.replace(/[.,)]+$/, "");
    });
  expect(pointers).toContain("/docs/how-it-works");
  for (const path of new Set(pointers)) {
    const page = await fetch(`${WEB}${path}`);
    expect(page.status, `the projection points at ${path}`).toBe(200);
  }
});

test("content negotiation on the page URL reaches the same projection", async () => {
  const handle = uniqueHandle("e2e-neg");
  await putListing(handle, { blockMinutes: 60, floorMinor: 6000 });

  const markdown = await fetch(`${WEB}/@${handle}`, {
    headers: { accept: "text/markdown" },
  });
  expect(markdown.headers.get("content-type")).toContain("text/markdown");
  expect(await markdown.text()).toContain("time for sale on Ever Now");

  // The control: a browser accept header still gets HTML with the JSON-LD block (D73).
  const html = await fetch(`${WEB}/@${handle}`, {
    headers: { accept: "text/html,application/xhtml+xml" },
  });
  expect(html.headers.get("content-type")).toContain("text/html");
  const page = await html.text();
  expect(page).toContain("application/ld+json");
  expect(page).toContain('"@type":"Service"');
});
