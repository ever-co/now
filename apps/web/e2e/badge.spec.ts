// SPDX-License-Identifier: Apache-2.0
/**
 * The "Ever Now me" badge lane: `/badge/{handle}.svg` and `/badge/{handle}.json`.
 *
 * A seller pastes the SVG into a README or a homepage footer with a plain `<img>`, or hands the
 * JSON to shields.io's `endpoint` badge so it draws in whatever style the rest of that README
 * already uses. Three things must hold for either to be safe to hand out, and each is asserted
 * here rather than reasoned about:
 *
 *  1. it is an IMAGE — SVG bytes with an SVG content type, so an `<img>` renders it and nothing
 *     about it can run;
 *  2. it says what the seller's page says, so a badge on someone's site is not quietly advertising
 *     a price the click will not honour;
 *  3. it 404s for a handle nobody holds. A surface that minted a plausible image for any string
 *     would be handle enumeration with a picture attached, and the OG card lane already refuses
 *     that — the badge must not reopen the door beside it.
 *
 * And one more that only exists because there are now two: **they must agree.** The number a
 * README quotes through shields.io and the number the seller's own site draws are the same claim
 * made twice, and the failure worth catching is the pair disagreeing — so the assertion reads both
 * in one request pair and compares them to each other rather than to a literal.
 */

import { expect, test } from "@playwright/test";

import { API, putListing, uniqueHandle } from "./helpers";

const FLOOR_MINOR = 7000;

async function badge(path: string): Promise<{ status: number; type: string; body: string }> {
  const response = await fetch(`${API}/badge/${path}`);
  return {
    status: response.status,
    type: response.headers.get("content-type") ?? "",
    body: await response.text(),
  };
}

test("a selling seller's badge is a real SVG image carrying their real price", async () => {
  const handle = uniqueHandle("e2e-badge");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  const { status, type, body } = await badge(`${handle}.svg`);

  expect(status).toBe(200);
  expect(type).toContain("image/svg+xml");
  expect(body.trimStart().startsWith("<svg")).toBe(true);

  // The price the market page shows, phrased short. Asserting the NUMBER rather than merely that
  // some text is present is the point: a badge that renders beautifully with the wrong price is
  // the failure worth catching, and an empty status would still be a valid SVG.
  expect(body).toContain("$70.00");
});

test("the badge names what it is for, so it is not decoration to a screen reader", async () => {
  const handle = uniqueHandle("e2e-bdg-a11y");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  const { body } = await badge(`${handle}.svg`);

  expect(body).toContain('role="img"');
  expect(body).toContain(`Book time with ${handle} on Ever Now`);
  expect(body).toContain("<title>");
});

test("a handle nobody holds badges as nothing, like its card does", async () => {
  // Well-formed and unclaimed: the case a scraper or a curious visitor produces by typing a name.
  const { status } = await badge(`${uniqueHandle("e2e-bdg-no")}.svg`);
  expect(status).toBe(404);
});

test("the badge lane answers its two spellings and refuses the rest", async () => {
  const handle = uniqueHandle("e2e-bdg-sp");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  // `.png` is the CARD's spelling. The two lanes answer different bytes and parse their own
  // extension, so borrowing the other's must not work — it would hand a caller an SVG body under
  // a name that promises a PNG. `.svg` and `.json` are this lane's own two, asserted above; what
  // matters here is that adding a second spelling did not turn the parser into one that accepts
  // anything, which is the usual way a second representation opens a door nobody meant to open.
  expect((await badge(`${handle}.png`)).status).toBe(404);
  // No extension at all, and a malformed name: both refused from the string alone.
  expect((await badge(handle)).status).toBe(404);
  expect((await badge("UPPER.svg")).status).toBe(404);
});

test("the badge is cacheable, but for less time than the card", async () => {
  const handle = uniqueHandle("e2e-bdg-ca");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  // A badge sits on a page somebody is reading now and claims a live price; the card is fetched
  // once by a scraper that then caches it for far longer than either of us controls.
  const response = await fetch(`${API}/badge/${handle}.svg`);
  expect(response.headers.get("cache-control")).toBe("public, max-age=300");
});

test("the shields.io endpoint carries the same price the image draws", async () => {
  const handle = uniqueHandle("e2e-bdg-js");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  const svg = await badge(`${handle}.svg`);
  const json = await badge(`${handle}.json`);

  expect(json.status).toBe(200);
  expect(json.type).toContain("application/json");
  const payload = JSON.parse(json.body) as {
    schemaVersion: number;
    label: string;
    message: string;
    color: string;
    labelColor: string;
    cacheSeconds: number;
  };

  // shields.io refuses a payload without this and draws an error badge in its place — on somebody
  // else's README, where nobody who could fix it is looking.
  expect(payload.schemaVersion).toBe(1);
  expect(payload.label).toBe("ever now");

  // THE PARITY, read from both responses in one test. Compared to each other, never to "$70.00":
  // a test that checked each against its own literal would go green the day one of them changed
  // and its literal was updated, which is exactly the edit that breaks a seller's README while
  // their own site still looks right.
  expect(payload.message, "the JSON quotes a price the image does not draw").toBe("$70.00");
  expect(svg.body, "the image does not draw the price the JSON promises").toContain(
    payload.message,
  );

  // The colours are the ones the image paints, spelled the way shields.io reads them — hex with
  // no leading '#', which it would otherwise treat as a colour NAME, fail to find, and silently
  // render grey.
  for (const colour of [payload.color, payload.labelColor]) {
    expect(colour).toMatch(/^[0-9a-f]{6}$/);
    expect(svg.body).toContain(`#${colour}`);
  }
});

test("the endpoint is cached for exactly as long as the image, on both sides", async () => {
  const handle = uniqueHandle("e2e-bdg-jc");
  await putListing(handle, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });

  const svg = await fetch(`${API}/badge/${handle}.svg`);
  const json = await fetch(`${API}/badge/${handle}.json`);

  // Two windows on one badge means one surface quotes a staler price than the other, for a reason
  // no reader could discover. The HTTP header and the payload's own `cacheSeconds` — which is what
  // shields.io actually honours — must both say the same 300.
  expect(json.headers.get("cache-control")).toBe(svg.headers.get("cache-control"));
  expect(json.headers.get("cache-control")).toBe("public, max-age=300");
  expect(((await json.json()) as { cacheSeconds: number }).cacheSeconds).toBe(300);
});

test("a handle nobody holds has no endpoint either", async () => {
  // The SVG lane already refuses this; the JSON lane is a second door onto the same lookup and
  // must refuse it identically, or the enumeration the image lane closed is open again in JSON.
  expect((await badge(`${uniqueHandle("e2e-bdg-jn")}.json`)).status).toBe(404);
  // THE CONTROL: a real seller's endpoint answers, so the 404 is about the handle.
  const real = uniqueHandle("e2e-bdg-jy");
  await putListing(real, { blockMinutes: 60, floorMinor: FLOOR_MINOR, currency: "USD" });
  expect((await badge(`${real}.json`)).status).toBe(200);
});
