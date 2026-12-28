// SPDX-License-Identifier: Apache-2.0
/**
 * The share panel, and the one property it exists to have: **no request leaves this origin**.
 *
 * # Why that is the assertion and not "the buttons are there"
 *
 * Every mainstream share widget is a script from somebody else's domain, and every one of them
 * identifies the reader to a third party for the crime of looking at a page. This panel is built
 * the other way — intent anchors the reader chooses to follow, an inline SVG QR drawn by our own
 * renderer, `navigator.clipboard`, and text — and none of that is visible from the markup. A test
 * that checked for four buttons would pass on a panel that loaded a tracker beside them.
 *
 * So the test records **every request the page makes** and fails on any whose host is not the one
 * under test. And because that assertion is trivially satisfied by a page that loaded nothing at
 * all, it carries a control in the same test: the panel's own markup must be present, and the
 * request log must contain the document and at least one same-origin asset.
 *
 * # The no-JavaScript posture is not a footnote here
 *
 * This is the page asking a reader to pass a link on. With scripts blocked the link must still be
 * takeable, the QR must still be drawn and the network anchors must still resolve — which is why
 * three of the four affordances are server-rendered and only the copy button is inserted by
 * script. A dead button on this page would be worse than no button.
 */

import { type APIRequestContext, expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { putListing, putProfile, sellerSession, uniqueHandle } from "./helpers";

const WEB = E2E_WEB;

/** A seller with a page worth sharing. */
async function seller(): Promise<string> {
  const handle = uniqueHandle("e2e-share");
  await sellerSession(handle);
  await putProfile(handle, { display_name: "Nora Hale", bio: null });
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000, currency: "USD" });
  return handle;
}

test("the panel makes no request off this origin, and the control proves the page loaded", async ({
  page,
}) => {
  const handle = await seller();
  const origin = new URL(WEB).host;
  const seen: string[] = [];
  page.on("request", (request) => seen.push(request.url()));

  await page.goto(`/@${handle}`, { waitUntil: "networkidle" });

  const foreign = seen.filter((url) => {
    try {
      return new URL(url).host !== origin;
    } catch {
      return false;
    }
  });
  expect(foreign, "the seller page requested something off-origin").toEqual([]);

  // THE CONTROLS. "No foreign request" is true of a page that made no request at all, and of a
  // page whose panel never rendered.
  expect(seen.length, "the page made no requests whatsoever — did it load?").toBeGreaterThan(1);
  await expect(page.locator("[data-share-panel]"), "no share panel rendered").toHaveCount(1);
});

test("with no JavaScript the link, the code and the networks are all still there", async ({
  browser,
}) => {
  const handle = await seller();
  const context = await browser.newContext({ javaScriptEnabled: false });
  const page = await context.newPage();
  await page.goto(`${WEB}/@${handle}`);

  // The link, in a field a reader can select — not a button they cannot press.
  const field = page.locator("[data-share-url]");
  await expect(field).toHaveCount(1);
  await expect(field).toHaveValue(new RegExp(`/@${handle}$`));

  // The QR, drawn server-side and inline. `<img>` would be a second request; a separate file
  // could not take `currentColor`, and a black code on a dark page scans as nothing.
  const qr = page.locator(".share-qr-art svg");
  await expect(qr, "the QR is not inline in the document").toHaveCount(1);
  await expect(page.locator(".share-qr-art svg path")).toHaveCount(1);

  // The networks are anchors, so they work without script and are a navigation the reader chose.
  const intents = page.locator("a.share-intent");
  await expect(intents).toHaveCount(4);
  for (const rel of await intents.evaluateAll((nodes) =>
    nodes.map((node) => node.getAttribute("rel") ?? ""),
  )) {
    // `noreferrer` is the load-bearing half: without it the network is told which seller's page
    // the reader came from, which is the leak this panel exists to avoid.
    expect(rel).toContain("noopener");
    expect(rel).toContain("noreferrer");
  }

  // And the copy button is ABSENT, deliberately — it is inserted by script or not at all.
  await expect(
    page.locator(".share-copy"),
    "a dead copy button was rendered for a reader who cannot use it",
  ).toHaveCount(0);

  await context.close();
});

test("with JavaScript the copy button appears and copies the page's own URL", async ({
  page,
  context,
}) => {
  await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  const handle = await seller();
  await page.goto(`/@${handle}`);

  const button = page.locator(".share-copy");
  await expect(button, "the copy button was never inserted").toHaveCount(1);
  await button.click();

  // The status line is server-rendered and empty, so it is a live region a screen reader has
  // already registered by the time it has something to say.
  await expect(page.locator("[data-share-status]")).toHaveText("Link copied");

  const copied = await page.evaluate(() => navigator.clipboard.readText());
  expect(copied, "the clipboard does not hold this page's URL").toContain(`/@${handle}`);
});

test("the QR encodes THIS page, and a different seller gets a different code", async ({
  request,
}) => {
  const one = await seller();
  const other = await seller();

  const codeOf = async (handle: string) => {
    const html = await (await request.get(`${WEB}/@${handle}`)).text();
    const start = html.indexOf('class="share-qr-art"');
    const path = html.slice(start, html.indexOf("</div>", start));
    const drawn = path.match(/<path d="([^"]+)"/)?.[1] ?? "";
    expect(drawn.length, `no QR path was drawn for ${handle}`).toBeGreaterThan(50);
    return drawn;
  };

  // Two sellers, two codes. A renderer that ignored its payload would draw one code for the whole
  // site, and every other assertion in this file would still pass.
  expect(await codeOf(one)).not.toBe(await codeOf(other));
});

test("CONTROL: a page nobody sells on does not offer a way to share it", async () => {
  // The panel hangs off the same predicate as the canonical — this is a page somebody may link to.
  // An available-handle 404 is not, and inviting a reader to pass on an empty room would be the
  // panel appearing where there is nothing behind it.
  const free = uniqueHandle("e2e-share-free");
  const html = await (await fetch(`${WEB}/@${free}`, { headers: { accept: "text/html" } })).text();
  expect(html).toContain("is available");
  expect(html, "a share panel was offered for a handle nobody holds").not.toContain(
    "data-share-panel",
  );
});

test("the badge is offered as text, in both spellings, and fetches nothing", async ({ page }) => {
  const handle = await seller();
  const requests: string[] = [];
  page.on("request", (request) => requests.push(request.url()));
  await page.goto(`${WEB}/@${handle}`);

  // The `<img>` snippet a seller pastes on their own site. Asserted to name THIS deployment's
  // origin rather than merely to contain the handle: a snippet built from the page in front of
  // the reader would point wherever they happened to be, and a badge on somebody's homepage that
  // 404s is worse than no badge.
  const snippet = page.locator("[data-share-badge]");
  await expect(snippet).toHaveCount(1);
  await expect(snippet).toHaveValue(new RegExp(`${WEB}/badge/${handle}.svg`));
  await expect(snippet).toHaveValue(/<img /);

  // And the shields.io endpoint, for a README that already has a row of them.
  await expect(page.locator("[data-share-badge-endpoint]")).toHaveText(
    `${WEB}/badge/${handle}.json`,
  );

  // THE PROPERTY THIS PANEL EXISTS FOR, applied to the thing most likely to break it: the badge
  // is TEXT. Rendering a preview would be a request to shields.io — or to our own badge route —
  // that identifies the reader of a seller's page, which is exactly the leak the whole file
  // refuses. Nothing in this page load may reach shields.io, and nothing may fetch the badge.
  const offOrigin = requests.filter((url) => !url.startsWith(WEB));
  expect(offOrigin, `the page fetched something off-origin: ${offOrigin.join(", ")}`).toEqual([]);
  expect(
    requests.filter((url) => url.includes("/badge/")),
    "the page fetched the badge it is supposed to be printing as text",
  ).toEqual([]);
  // THE CONTROL: the page really did load and really did make requests, so the two absences above
  // are about what was NOT fetched rather than about a page that fetched nothing at all.
  expect(requests.length).toBeGreaterThan(1);
});
/** `tools/call get_share_kit` through the same origin a reader uses. */
async function toolKit(request: APIRequestContext, handle: string) {
  const response = await request.post(`${WEB}/mcp`, {
    data: {
      jsonrpc: "2.0",
      id: 1,
      method: "tools/call",
      params: { name: "get_share_kit", arguments: { handle } },
    },
  });
  expect(response.status()).toBe(200);
  return (await response.json()).result;
}

test("the panel, the REST kit and the MCP tool offer one set of links", async ({
  page,
  request,
}) => {
  const handle = await seller();

  // The REST kit, through the web origin — the server proxies `/v1/` to the API.
  const rest = await request.get(`${WEB}/v1/profiles/${handle}/share-kit`);
  expect(rest.status(), await rest.text()).toBe(200);
  const kit = await rest.json();

  // The MCP tool calls the route's own handler, so the value is identical, not similar.
  const result = await toolKit(request, handle);
  expect(result?.isError, JSON.stringify(result)).toBe(false);
  expect(result.structuredContent.data).toEqual(kit);

  // And the panel renders that value: every link it offers is one the kit names.
  await page.goto(`${WEB}/@${handle}`);
  await expect(page.locator("[data-share-url]")).toHaveValue(kit.url);
  const hrefs = await page
    .locator("a.share-intent")
    .evaluateAll((nodes) => nodes.map((node) => node.getAttribute("href")));
  expect(hrefs).toEqual(kit.intents.map((intent: { href: string }) => intent.href));
  await expect(page.locator("[data-share-badge]")).toHaveValue(kit.badge.html);
  await expect(page.locator("[data-share-badge-endpoint]")).toHaveText(kit.badge.json);

  // THE CONTROL: another seller's kit differs, so the equalities above are about THIS seller's
  // links and not about one kit that every page shares.
  const other = await seller();
  const otherKit = await (await request.get(`${WEB}/v1/profiles/${other}/share-kit`)).json();
  expect(otherKit.url).not.toBe(kit.url);
  expect(otherKit.intents).not.toEqual(kit.intents);
});

test("CONTROL: a name nobody holds has no share kit through either door", async ({ request }) => {
  const free = uniqueHandle("e2e-kit-free");
  expect((await request.get(`${WEB}/v1/profiles/${free}/share-kit`)).status()).toBe(404);
  const result = await toolKit(request, free);
  expect(result?.isError, JSON.stringify(result)).toBe(true);
});
