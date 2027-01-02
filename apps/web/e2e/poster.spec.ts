// SPDX-License-Identifier: Apache-2.0
/**
 * `/poster/{handle}` — the printable mini-poster, and the download surface that points at it.
 *
 * # What is worth asserting about a thing meant for paper
 *
 * Not how it looks. Three properties decide whether a printed poster works at all, and every one
 * of them is invisible on screen:
 *
 *  1. **The code is IN the document.** An `<img src>` would be a second request, and a printer
 *     asked to fetch an image mid-print is a poster with a hole in it. Inline SVG also means the
 *     code is vector, which is the one property a printed QR cannot do without.
 *  2. **It encodes the seller's own page**, not the poster's URL. A poster that pointed at itself
 *     would be a loop nobody notices until somebody scans it at a conference.
 *  3. **It 404s for a name nobody holds**, like every other surface in the root namespace —
 *     otherwise it is a handle-enumeration oracle with a QR code attached.
 *
 * The print stylesheet itself is asserted by its presence rather than its rendering: Playwright
 * can emulate print media, and what that proves is that the rules exist and apply, which is the
 * part a regression would remove.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { putListing, putProfile, sellerSession, signInBrowser, uniqueHandle } from "./helpers";

const WEB = E2E_WEB;

async function seller(): Promise<string> {
  const handle = uniqueHandle("e2e-post");
  await sellerSession(handle);
  await putProfile(handle, { display_name: "Nora Hale", bio: null });
  await putListing(handle, { blockMinutes: 60, floorMinor: 5_000, currency: "USD" });
  return handle;
}

test("the poster carries an inline vector code and the seller's own address", async ({ page }) => {
  const handle = await seller();
  const response = await fetch(`${WEB}/poster/${handle}`, { headers: { accept: "text/html" } });
  expect(response.status).toBe(200);
  const html = await response.text();

  // Inline, not fetched — a printer asked to go and get an image prints a hole.
  expect(html).toContain('class="poster-qr"');
  // Solid stamps a `data-hk` on the element during SSR, so a pattern anchored on
  // `<div class="poster-qr">` would be asserting the framework's markup rather than ours.
  // What matters is that an inline svg with a path is in the document at all; the locator below
  // then proves it is the one inside the frame.
  expect(html, "no inline svg in the document").toContain("<svg");
  expect(html, "the code is not vector").toContain("<path");

  // The handle is on it in words too, for anyone who would rather type than scan.
  expect(html).toContain(`@${handle}`);

  // noindex: the seller's page is the one that should be found, not the thing they printed.
  expect(html).toMatch(/<meta[^>]+name="robots"[^>]+content="noindex"/);

  await page.goto(`/poster/${handle}`);
  await expect(page.locator(".poster-qr svg")).toHaveCount(1);
  // The canonical points at the SELLER, so a poster shared as a link does not compete with them.
  await expect(page.locator('link[rel="canonical"]')).toHaveAttribute(
    "href",
    new RegExp(`/@${handle}$`),
  );
});

test("the code encodes the seller's page and not the poster's own URL", async () => {
  // The loop nobody notices until somebody scans it at a conference. Both pages draw their QR from
  // the same route, so comparing the two paths is what tells them apart: the poster's code must be
  // byte-identical to the one on the seller's own page.
  const handle = await seller();
  const pathOf = async (url: string) => {
    const html = await (await fetch(url, { headers: { accept: "text/html" } })).text();
    return html.match(/<path d="(M[^"]{50,})"/)?.[1] ?? "";
  };
  const onPoster = await pathOf(`${WEB}/poster/${handle}`);
  const onProfile = await pathOf(`${WEB}/@${handle}`);
  expect(onPoster.length, "the poster drew no code").toBeGreaterThan(50);
  expect(onProfile.length, "the profile drew no code").toBeGreaterThan(50);
  expect(onPoster, "the poster's code is not the seller's page").toBe(onProfile);
});

test("a name nobody holds has no poster", async () => {
  const free = uniqueHandle("e2e-post-free");
  const response = await fetch(`${WEB}/poster/${free}`, { headers: { accept: "text/html" } });
  expect(response.status, "a poster was minted for a name nobody holds").toBe(404);
  const html = await response.text();
  expect(html).toContain("Nobody sells under");
  // The form that claims a handle, and not the page that explains selling and claims a rank.
  expect(html).toMatch(/<a [^>]*href="\/dashboard\?view=claim"[^>]*>Claim the handle<\/a>/);
});

test("the print stylesheet hides the shell and forces black on white", async ({ page }) => {
  const handle = await seller();
  await page.goto(`/poster/${handle}`);
  await page.emulateMedia({ media: "print" });

  // The shell is chrome: on paper it is the difference between one sheet and three.
  await expect(page.locator("header.site-head")).toBeHidden();
  await expect(page.locator(".site-strip")).toBeHidden();
  await expect(page.locator("footer.site-foot")).toBeHidden();

  // THE CONTROL: the poster itself is still there. Without it, "the shell is hidden" passes on a
  // page that printed nothing at all.
  await expect(page.locator(".poster-qr svg")).toBeVisible();

  // A code printed in the dark palette is toner and an unscannable square.
  const background = await page
    .locator(".poster-qr")
    .evaluate((node) => getComputedStyle(node).backgroundColor);
  expect(background).toBe("rgb(255, 255, 255)");

  await page.emulateMedia({ media: "screen" });
});

test("signed in, nothing of the app's frame is printed beside the poster", async ({
  page,
  context,
}) => {
  // The test above is signed OUT, so it never has a sidebar or a panel to hide. Their print rule
  // lives in `app-shell.css`, not in `poster.css` beside the header's, because this route's sheet
  // reaches signed-out readers and they are given none of the app's weight (D105, D128).
  const handle = await seller();
  await signInBrowser(context, handle);
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto(`/poster/${handle}`);

  // THE CONTROL: on screen the frame is really there for this reader. Without it, "hidden in print"
  // passes on a page that never rendered one at all.
  const side = page.locator(".app-side");
  const panel = page.locator("#ever-si");
  const bar = page.locator(".app-bar");
  for (const part of [side, panel, bar]) await expect(part).toBeVisible();

  await page.emulateMedia({ media: "print" });
  for (const part of [side, bar]) await expect(part).toBeHidden();
  await expect(panel).toBeHidden();
  await expect(page.locator("footer.site-foot")).toBeHidden();
  // …and the poster itself is still on the paper.
  await expect(page.locator(".poster-qr svg")).toBeVisible();

  await page.emulateMedia({ media: "screen" });
});

test("the share panel offers the poster, and offers a card only when there is one", async ({
  page,
}) => {
  const handle = await seller();
  await page.goto(`/@${handle}`);

  // The panel renders the share kit, which names the poster by its ABSOLUTE URL — the same value an
  // agent reads from `get_share_kit` — so the link is matched by the path it ends in.
  const poster = page.locator(`a.share-asset[href$="/poster/${handle}"]`);
  await expect(poster, "the panel does not offer the poster").toHaveCount(1);

  // This seller has sold nothing, so there is no moment card — and a dead download on the page
  // that asks a reader to pass something on is worse than an absent one.
  await expect(
    page.locator("a.share-asset[download]"),
    "a download was offered for a card that does not exist",
  ).toHaveCount(0);
});
