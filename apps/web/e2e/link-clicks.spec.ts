// SPDX-License-Identifier: Apache-2.0
/**
 * Published-link click counts, end to end (ruling 7a): a visitor's repeat clicks on
 * `/out/{id}` count once, a second visitor counts again, the seller reads both numbers on the
 * dashboard, and the public card shows no count at all.
 *
 * Everything reaches the API the way a browser does — through the SSR server's proxy — because
 * that hop is where this feature was silently broken before: the proxy forwarded no user agent and
 * no forwarded-for chain, so every visitor on the site would have been one visitor to the counter.
 * The two "visitors" below differ only in their user agent, which is exactly the header the proxy
 * has to carry for the dedupe to tell them apart.
 *
 * The held-link half of the ruling ("not tracked and not exposed") cannot be driven here: this
 * stack boots with `EVER_NOW_MODERATION_ALLOW_ALL=1`, so nothing is ever held. It is proved against a
 * refusing screen in `crates/api/tests/link_clicks.rs`.
 */

import { expect, test } from "@playwright/test";
import { E2E_WEB } from "./global-setup";
import { API, apiSession, claimHandle, gotoDashboard, uniqueHandle } from "./helpers";

test("a visitor's burst counts once, a second visitor counts again, and the public card says nothing", async ({
  page,
  context,
  request,
}) => {
  const handle = uniqueHandle("clicks");
  const token = await apiSession(`${handle}@example.test`);
  await claimHandle(token, handle);
  const saved = await fetch(`${API}/v1/my/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json", "x-ever-now-session": token },
    body: JSON.stringify({
      display_name: "Click Counter",
      kind: "human",
      links: [{ kind: "website", url: "https://clicks.example" }],
    }),
  });
  // Read the body ONCE. `expect(saved.ok, await saved.text())` evaluates its message eagerly,
  // whether or not the assertion fails, so it consumed the stream every run and the parse below
  // could only ever throw "Body is unusable".
  const savedBody = await saved.text();
  expect(saved.ok, savedBody).toBe(true);
  const card = JSON.parse(savedBody) as {
    links: { id: string; clicks: number; clicks_7d: number }[];
  };
  const id = card.links[0]?.id;
  expect(id).toBeTruthy();
  expect(card.links[0]?.clicks).toBe(0);
  expect(card.links[0]?.clicks_7d).toBe(0);

  // Five clicks from one browser, through the site. All five redirect, with the headers the route
  // promises; only the first counts.
  for (let attempt = 0; attempt < 5; attempt += 1) {
    const out = await request.get(`${E2E_WEB}/out/${id}`, {
      maxRedirects: 0,
      headers: { "user-agent": "e2e-visitor-alice/1.0" },
    });
    expect(out.status(), `attempt ${attempt}`).toBe(302);
    expect(out.headers().location).toBe("https://clicks.example");
    expect(out.headers()["cache-control"]).toBe("no-store");
    expect(out.headers()["x-robots-tag"]).toBe("noindex, nofollow");
  }
  // A hover prefetch and a HEAD, each from yet another agent, go through the site's proxy and
  // reach the API with their declarations intact: both redirect, neither counts. This is the
  // one place the proxy's pass-through can be proved — if it dropped `Sec-Purpose`, the prefetch
  // would arrive as a plain click from a third visitor and the "2" below would read "3".
  const prefetch = await request.get(`${E2E_WEB}/out/${id}`, {
    maxRedirects: 0,
    headers: { "user-agent": "e2e-visitor-carol/1.0", "sec-purpose": "prefetch" },
  });
  expect(prefetch.status()).toBe(302);
  expect(prefetch.headers().location).toBe("https://clicks.example");
  const head = await request.head(`${E2E_WEB}/out/${id}`, {
    maxRedirects: 0,
    headers: { "user-agent": "e2e-visitor-dave/1.0" },
  });
  expect(head.status()).toBe(302);
  expect(head.headers().location).toBe("https://clicks.example");

  // A second browser — a different agent — is a second click. THE CONTROL: without it, "1" below
  // would be equally consistent with a counter that stopped.
  const other = await request.get(`${E2E_WEB}/out/${id}`, {
    maxRedirects: 0,
    headers: { "user-agent": "e2e-visitor-bob/1.0" },
  });
  expect(other.status()).toBe(302);

  const mine = await fetch(`${API}/v1/my/overview`, { headers: { "x-ever-now-session": token } });
  expect(mine.ok).toBe(true);
  const overview = (await mine.json()) as {
    profile: { links: { clicks: number; clicks_7d: number }[] };
  };
  expect(
    overview.profile.links[0]?.clicks,
    "eight requests, four agents, two clicks: five repeats, a prefetch and a HEAD did not count",
  ).toBe(2);
  expect(overview.profile.links[0]?.clicks_7d).toBe(2);

  // The seller reads it on the dashboard: the total and the seven-day figure.
  await context.addCookies([{ name: "ever_now_session", value: token, url: E2E_WEB }]);
  await gotoDashboard(page, "profile");
  await expect(page.locator("[data-link-clicks]").first()).toHaveText(
    /^2 clicks · 2 in the last 7 days/,
  );

  // The public card renders the link and no count — not on the page, not in the API.
  await page.goto(`/@${handle}`);
  const link = page.locator(".profile-links a").first();
  await expect(link).toHaveAttribute("href", `/out/${id}`);
  // A COUNT, not the word. This was `/click/i` over the pill list, and the same instrument was
  // already retired below for the API payload for the same reason, written out there: this
  // seller's destination is `https://clicks.example` and their display name is "Click Counter",
  // so the word is theirs to put on the page. It only passed while the card withheld the
  // destination host — the moment the pill started naming where it goes (018 US4's "display
  // handle/host"), the seller's own domain satisfied a gate about OUR telemetry.
  //
  // So both orders a count could be written in are refused, and the seller's text is left alone.
  await expect(page.locator(".profile-links")).not.toContainText(/\d+\s*clicks?\b/i);
  await expect(page.locator(".profile-links")).not.toContainText(/clicks?\s*[:=]\s*\d/i);
  // The control that the seller's word really is on the page, so the two absences above are about
  // a count and not about a pill list that failed to render.
  await expect(page.locator(".profile-links")).toContainText("clicks.example");
  expect(await page.locator("[data-link-clicks]").count()).toBe(0);
  const publicCard = (await (await fetch(`${API}/v1/profiles/${handle}`)).json()) as {
    links: Record<string, unknown>[];
  };
  expect(publicCard.links[0]).not.toHaveProperty("clicks");
  expect(publicCard.links[0]).not.toHaveProperty("clicks_7d");
  // No count under another name either: the public link object carries EXACTLY these keys, which
  // fails on any new field whatever it is called. Matching /click/i against the serialised payload
  // was the wrong instrument — the seller's own destination is `https://clicks.example` and their
  // display name is "Click Counter", so it could never pass, and a count added later as `visits`
  // would have slipped past it anyway. Field NAMES are ours; values are the seller's.
  expect(Object.keys(publicCard.links[0] ?? {}).sort()).toEqual([
    "id",
    "kind",
    "label",
    "url",
    "verified",
    "verified_login",
    "verified_provider",
  ]);
  const keyNames = (value: unknown): string[] =>
    Array.isArray(value)
      ? value.flatMap(keyNames)
      : value && typeof value === "object"
        ? Object.entries(value as Record<string, unknown>).flatMap(([key, child]) => [
            key,
            ...keyNames(child),
          ])
        : [];
  expect(keyNames(publicCard).filter((key) => /click/i.test(key))).toEqual([]);
});
