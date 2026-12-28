// SPDX-License-Identifier: Apache-2.0
/**
 * The seller's picture, end to end (spec 018 US4/US6).
 *
 * The property under test is the one a seller actually cares about: **upload a picture and the
 * public page shows it, on the next request.** Everything else here exists to make that claim
 * mean something —
 *
 *  - the bytes come back as the type they ARE, not as the type the upload claimed;
 *  - a file that is not an image is refused, with a sentence that names the numbers;
 *  - the public card's URL changes when the picture does, which is what lets it be cached for
 *    ever and still be current one request after a save (018 US6.1);
 *  - and the control: before the upload the same page shows the derived letter and the same URL
 *    404s, so "the avatar appeared" is a verdict about the upload rather than about a route that
 *    always serves something.
 */

import { expect, test } from "@playwright/test";
import { API, gotoDashboard, sellerSession, signInBrowser, sql, uniqueHandle } from "./helpers";

/**
 * A real 1×1 PNG. Small enough to inline, real enough to decode — the OG renderer would drop a
 * header-only file and the card would silently lose the picture.
 */
const PNG_BASE64 =
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/**
 * The return type is `Buffer<ArrayBuffer>` rather than a bare `Buffer` because a bare `Buffer` is
 * generic over `ArrayBufferLike`, which still admits a `SharedArrayBuffer` — a backing store that
 * `fetch` refuses as a body. `Buffer.from(base64)` always allocates a plain `ArrayBuffer`, so this
 * writes the narrower fact down instead of asserting it away at the call site: the upload below
 * type-checks against the very bytes it sends, and a future change that really did hand over a
 * shared buffer would be caught here rather than at runtime.
 */
function pngBytes(): Buffer<ArrayBuffer> {
  return Buffer.from(PNG_BASE64, "base64");
}

async function saveCard(handle: string, token: string): Promise<void> {
  const response = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: "Maya Chen",
      bio: "I fix Rust.",
      kind: "human",
      links: [{ kind: "github", url: `https://github.com/${handle}`, label: null }],
    }),
  });
  if (response.status !== 200) {
    throw new Error(`saveCard answered ${response.status}: ${await response.text()}`);
  }
}

async function putAvatar(
  token: string,
  // Narrowed for the same reason as `pngBytes`: this value goes straight into a `fetch` body,
  // which accepts an `ArrayBuffer`-backed view and nothing wider.
  body: Buffer<ArrayBuffer> | string,
  contentType: string,
): Promise<{ status: number; text: string }> {
  const response = await fetch(`${API}/v1/my/avatar`, {
    method: "PUT",
    headers: { "content-type": contentType, "x-ever-now-session": token },
    body,
  });
  return { status: response.status, text: await response.text() };
}

test("an uploaded avatar reaches the public card within one request, under a new URL", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("avatar");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await saveCard(handle, token);

  // THE CONTROL, first. Before any upload the card shows the derived letter, there is no image,
  // and the avatar route 404s. Without this half, "an image is on the page" could be true of a
  // route that serves a placeholder to everyone.
  await page.goto(`/@${handle}`);
  await expect(page.locator(".profile-card .avatar")).toBeVisible();
  await expect(page.locator(".profile-card img.avatar-image")).toHaveCount(0);
  const before = await fetch(`${API}/v1/avatars/${handle}`);
  expect(before.status).toBe(404);

  const uploaded = await putAvatar(token, pngBytes(), "image/png");
  expect(uploaded.status, uploaded.text).toBe(200);
  const answer = JSON.parse(uploaded.text) as { version: number; url: string };
  expect(answer.url).toContain(`v=${answer.version}`);

  // ONE request later, the public page carries it. No cache to wait out, no second save.
  await page.goto(`/@${handle}`);
  const image = page.locator(".profile-card img.avatar-image");
  await expect(image).toBeVisible();
  const src = await image.getAttribute("src");
  expect(src).toBe(`/v1/avatars/${handle}?v=${answer.version}`);
  // The letter is gone: a card showing both would be a placeholder that never learned it was
  // replaced.
  await expect(page.locator(".profile-card .avatar:not(.avatar-image)")).toHaveCount(0);

  // The bytes come back as what they ARE — the type is a constant derived from the magic bytes,
  // never the header the upload sent.
  const served = await fetch(`${API}/v1/avatars/${handle}`);
  expect(served.status).toBe(200);
  expect(served.headers.get("content-type")).toBe("image/png");
  // Cacheable for ever, because the URL names the version. The two halves only make sense
  // together: immutable WITHOUT a version in the URL would be a permanently stale face.
  expect(served.headers.get("cache-control")).toContain("immutable");
  expect(Buffer.from(await served.arrayBuffer()).equals(pngBytes())).toBe(true);

  // A second upload moves the version, so the URL moves with it — this is the whole cache-purge
  // mechanism, asserted rather than assumed.
  const again = await putAvatar(token, pngBytes(), "image/png");
  expect(again.status).toBe(200);
  const second = JSON.parse(again.text) as { version: number };
  expect(second.version).toBeGreaterThan(answer.version);
  await page.goto(`/@${handle}`);
  await expect(page.locator(".profile-card img.avatar-image")).toHaveAttribute(
    "src",
    `/v1/avatars/${handle}?v=${second.version}`,
  );
});

test("a file that is not an allowed image is refused however it is labelled", async ({
  context,
}) => {
  const handle = uniqueHandle("badpic");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await saveCard(handle, token);

  // The attack: an HTML document labelled `image/png`. Stored and served back under that header
  // it is a script running on now.ever.co.
  const html = await putAvatar(
    token,
    "<!doctype html><script>alert(document.cookie)</script>",
    "image/png",
  );
  expect(html.status).toBe(422);
  expect(html.text.toLowerCase()).toContain("avatar");

  // Nothing was stored: the public route still has nothing to serve.
  const served = await fetch(`${API}/v1/avatars/${handle}`);
  expect(served.status).toBe(404);

  // The control: the same lane with real PNG bytes succeeds, so the refusal is about the file
  // rather than about the route being shut.
  const good = await putAvatar(token, pngBytes(), "image/png");
  expect(good.status, good.text).toBe(200);
});

test("the dashboard shows the picture it just saved, and the OG card carries it", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("dashpic");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await saveCard(handle, token);

  // The control: the dashboard's own preview is the placeholder before an upload.
  await gotoDashboard(page, "profile");
  await expect(page.locator("[data-avatar-placeholder]")).toBeVisible();
  await expect(page.locator("[data-avatar-preview]")).toHaveCount(0);

  // Upload through the page itself — the file input, the real form, no fetch. That is the lane a
  // seller uses, and it is the one that would break if the action stopped forwarding bytes.
  await page.locator("#profile-avatar").setInputFiles({
    name: "me.png",
    mimeType: "image/png",
    buffer: pngBytes(),
  });
  await page.getByRole("button", { name: "Upload" }).click();

  // The preview is the SAME version-stamped URL the public card uses, so what the seller checks
  // here is what a visitor gets.
  const preview = page.locator("[data-avatar-preview]");
  await expect(preview).toBeVisible();
  const src = await preview.getAttribute("src");
  expect(src).toMatch(new RegExp(`^/v1/avatars/${handle}\\?v=\\d+$`));
  await expect(page.locator("[data-avatar-placeholder]")).toHaveCount(0);

  // The OG card renders the picture rather than fetching a URL the seller controls. It is a PNG
  // either way, so the assertion that means something is that it CHANGED — an `<image>` the
  // renderer dropped would leave the bytes identical.
  const withPicture = await fetch(`${API}/og/${handle}.png`);
  expect(withPicture.status).toBe(200);
  const withBytes = Buffer.from(await withPicture.arrayBuffer());
  expect(withBytes.subarray(0, 8).toString("hex")).toBe("89504e470d0a1a0a");

  const other = uniqueHandle("nopic");
  await signInBrowser(context, other);
  const otherToken = await sellerSession(other);
  await saveCard(other, otherToken);
  const withoutPicture = await fetch(`${API}/og/${other}.png`);
  expect(withoutPicture.status).toBe(200);
  const withoutBytes = Buffer.from(await withoutPicture.arrayBuffer());
  expect(withBytes.length).not.toBe(withoutBytes.length);
});

test("verification cannot be typed, and an unconfigured deployment says so", async ({
  page,
  context,
}) => {
  const handle = uniqueHandle("verify");
  await signInBrowser(context, handle);
  const token = await sellerSession(handle);
  await saveCard(handle, token);

  await gotoDashboard(page, "profile");
  const row = page.locator("[data-dash-verify] li").first();
  await expect(row).toBeVisible();
  // Unverified: no badge, and a control that begins a flow rather than one that sets a flag.
  await expect(row.locator("[data-verified-badge]")).toHaveCount(0);
  await expect(row.locator("button")).toBeVisible();

  // The editor has no field for the tick — there is no input anywhere on this page that could
  // set it. The control is that the panel itself IS present, so this absence is about the
  // checkmark rather than about the page failing to render.
  await expect(page.locator("[data-dash-profile]")).toBeVisible();
  await expect(page.locator('[data-dash-profile] input[name="verified"]')).toHaveCount(0);

  // 🔑 And the API refuses a DIRECT write of it. A body that adds `verified: true` to a link is
  // the shape a forged badge arrives in; without `deny_unknown_fields` serde would drop the
  // field and answer `200`, which is a refusal that looks exactly like a success.
  const forged = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: "Maya Chen",
      bio: "I fix Rust.",
      kind: "human",
      links: [{ kind: "github", url: `https://github.com/${handle}`, label: null, verified: true }],
    }),
  });
  expect(forged.status).toBe(422);
  // The control: the SAME body without the forged field is accepted, so the 422 is about the
  // field rather than about the route or the session.
  const honest = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: "Maya Chen",
      bio: "I fix Rust.",
      kind: "human",
      links: [{ kind: "github", url: `https://github.com/${handle}`, label: null }],
    }),
  });
  expect(honest.status).toBe(200);

  // D58 in one assertion: on a deployment with no OAuth app the flow refuses and says what is
  // missing — and NOTHING becomes verified. A stub that "succeeded" locally would be a badge
  // nobody earned on a public page.
  await page.getByRole("button", { name: "Verify with GitHub" }).click();
  await expect(page.locator("[data-dash-profile] .dash-error")).toContainText("not configured");

  const card = await (await fetch(`${API}/v1/profiles/${handle}`)).json();
  expect(card.links[0].verified).toBe(false);
  expect(card.links[0].verified_provider).toBeNull();

  // 🔑 THE ANCHOR FOR THE ABSENCES ABOVE. `[data-verified-badge]` having a count of 0 proves
  // nothing on its own: rename that attribute in `dashboard/index.tsx` and every assertion in
  // this test stays green, because the selector then matches nothing for a second reason.
  // Nothing else in the tree renders a VERIFIED link, so the badge branch had no positive
  // coverage at any layer.
  //
  // The mark is written STRAIGHT TO THE DATABASE, never through a product path, and that is the
  // point twice over: it anchors the selector, and going round the API is the ONLY way a mark can
  // appear at all — which is D58 restated. `crates/plugins/profiles/tests/profiles.rs` holds the
  // other half: that no API call can do this.
  await sql(
    `UPDATE p_profiles.link
        SET verified_at = now(),
            verified_provider = 'github',
            verified_subject = '4821',
            verified_login = 'maya'
      WHERE handle = $1`,
    [handle],
  );
  await page.reload();
  const verifiedRow = page.locator("[data-dash-verify] li").first();
  await expect(verifiedRow.locator("[data-verified-badge]")).toHaveCount(1);
  await expect(verifiedRow.locator("[data-verified-badge]")).toContainText("verified");
  // And the control that goes with it: a verified link offers no button to press again, so the
  // two halves of the row are a real either/or rather than two independent renders.
  await expect(verifiedRow.locator("button")).toHaveCount(0);

  // The public card carries it too — the mark exists to be seen by a buyer, not by the seller.
  const marked = await (await fetch(`${API}/v1/profiles/${handle}`)).json();
  expect(marked.links[0].verified).toBe(true);
  expect(marked.links[0].verified_provider).toBe("github");
  expect(marked.links[0].verified_login).toBe("maya");
});
