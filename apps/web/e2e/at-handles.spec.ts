// SPDX-License-Identifier: Apache-2.0
/**
 * A seller's page at `now.ever.co/@<handle>`, and the switch that keeps the
 * bare `now.ever.co/<handle>` answering meanwhile.
 *
 * # What is held here
 *
 * 1. **The `@` address renders what the bare one does, in every state** — a market, a card with no
 *    market (a human's, an agent's, a team's), a held name, an available one. The two are compared
 *    on what decides a page's meaning (status, title, canonical, heading and the set of `data-*`
 *    hooks the tests and the scripts read), because whole bodies differ by a CSP nonce per request.
 *    The provider page and the retired page are held at `@` in `provider-page.spec.ts` and
 *    `retired-handle.spec.ts`; the markdown twin, the case fold and the `/t/` redirect in
 *    `root-handles.spec.ts`.
 * 2. **`EVER_NOW_BARE_HANDLE_PAGES=off`** — the position a later step turns on per environment.
 *    The stack under test runs with the switch unset (the bare pages answer), so this spec starts a
 *    second front server on the same build and the same API with it `off`, and holds that the bare
 *    address is then the site's ordinary 404 (the catch-all's page), with no redirect of any kind,
 *    while `@` still works.
 *    It also holds that a value the switch does not know refuses the boot, since a typo that
 *    silently meant "on" would leave the bare pages up after somebody believed them gone.
 */

import { type ChildProcess, spawn } from "node:child_process";
import { createServer } from "node:net";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";
import { E2E_API, E2E_HOME } from "./global-setup";
import { ORIGIN, putListing, putProfile, sellerSession, uniqueHandle } from "./helpers";

const WEB = ORIGIN;
const WEB_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/** Every canonical in the document's head: more than one is its own defect. */
function canonicalHrefs(html: string): string[] {
  const head = /<head[^>]*>([\s\S]*?)<\/head>/i.exec(html)?.[1] ?? html;
  return (head.match(/<link[^>]*>/gi) ?? [])
    .filter((tag) => /rel="canonical"/i.test(tag))
    .map((tag) => /href="([^"]+)"/i.exec(tag)?.[1] ?? "");
}

/** What a page means, without what changes between two requests for it. */
async function shapeOf(url: string) {
  const response = await fetch(url, { headers: { accept: "text/html" }, redirect: "manual" });
  const html = await response.text();
  const text = (fragment: string | undefined) =>
    fragment === undefined ? null : fragment.replace(/<[^>]+>/g, "").trim();
  return {
    status: response.status,
    title: text(/<title>([\s\S]*?)<\/title>/i.exec(html)?.[1]),
    canonical: canonicalHrefs(html),
    h1: text(/<h1[^>]*>([\s\S]*?)<\/h1>/i.exec(html)?.[1]),
    hooks: [...new Set([...html.matchAll(/\sdata-([a-z][a-z0-9-]*)/g)].map((m) => m[1]))].sort(),
  };
}

/** The `@` address and the bare one, side by side; returns the `@` one's shape. */
async function expectSamePage(handle: string, status: number) {
  const at = await shapeOf(`${WEB}/@${handle}`);
  const bare = await shapeOf(`${WEB}/${handle}`);
  expect(at.status, `/@${handle}`).toBe(status);
  expect(at).toEqual(bare);
  // Never the address `@` doubled, which is what a route that kept the param's `@` would print.
  expect(at.title ?? "").not.toContain(`@@${handle}`);
  expect(at.h1 ?? "").not.toContain(`@@${handle}`);
  return at;
}

test("a market renders the same at /@handle and at the bare address", async () => {
  const handle = uniqueHandle("e2e-at-mkt");
  await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });
  const at = await expectSamePage(handle, 200);
  expect(at.hooks).toContain("market");
  expect(at.canonical).toEqual([`${ORIGIN}/@${handle}`]);

  // `%40` is `@` on every surface: the page, its twin, and a sign-in that asked for it.
  expect(await shapeOf(`${WEB}/%40${handle}`)).toEqual(at);
  const twin = await fetch(`${WEB}/%40${handle}.md`);
  expect(twin.status).toBe(200);
  expect(twin.headers.get("content-type")).toContain("text/markdown");
});

for (const kind of ["human", "agent", "team"] as const) {
  test(`a ${kind}'s card with no market renders the same at /@handle`, async () => {
    const handle = uniqueHandle(`e2e-at-${kind}`);
    await putProfile(handle, { display_name: `At ${kind}`, bio: "Here.", kind });
    const at = await expectSamePage(handle, 200);
    expect(at.hooks).toContain("profile-name");
    expect(at.canonical).toEqual([`${ORIGIN}/@${handle}`]);
  });
}

test("a held name with nothing on it, and a name nobody holds, read the same at /@handle", async () => {
  const held = uniqueHandle("e2e-at-held");
  await sellerSession(held);
  await expectSamePage(held, 200);

  const free = uniqueHandle("e2e-at-free");
  const at = await expectSamePage(free, 404);
  expect(at.h1).toBe(`@${free} is available`);
  expect(at.canonical).toEqual([]);
});

test("a reserved word or a malformed name behind the @ is the honest 404, never a market", async () => {
  for (const address of ["/@dashboard", "/@today", "/@x", "/@@maya", "/@-bad", "/@a%20b"]) {
    const shape = await shapeOf(`${WEB}${address}`);
    expect(shape.status, address).toBe(404);
    expect(shape.hooks, address).not.toContain("market");
    expect(shape.canonical, address).toEqual([]);
  }
});

// ── The switch turned off ───────────────────────────────────────────────────────────────────────

/** A port nothing is listening on, asked of the OS rather than guessed. */
function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.unref();
    server.on("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address ? address.port : 0;
      server.close(() => resolve(port));
    });
  });
}

/**
 * A second front server on the same build and the same API, with the switch at `value`. Node by
 * its own absolute path and no shell, so `kill()` reaches the process itself (by its PID).
 */
function frontServer(port: number, value: string): { child: ChildProcess; said: () => string } {
  let said = "";
  const child = spawn(process.execPath, [path.join(WEB_DIR, "serve.mjs")], {
    cwd: WEB_DIR,
    env: {
      ...process.env,
      PORT: String(port),
      EVER_NOW_API_URL: E2E_API,
      EVER_NOW_WEB_URL: `http://127.0.0.1:${port}`,
      EVER_NOW_HOME_URL: E2E_HOME,
      EVER_NOW_BARE_HANDLE_PAGES: value,
    },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout?.on("data", (chunk) => {
    said += String(chunk);
  });
  child.stderr?.on("data", (chunk) => {
    said += String(chunk);
  });
  return { child, said: () => said };
}

test.describe("with EVER_NOW_BARE_HANDLE_PAGES=off", () => {
  test.describe.configure({ mode: "serial" });

  let server: { child: ChildProcess; said: () => string } | null = null;
  let OFF = "";
  const handle = uniqueHandle("e2e-at-off");

  test.beforeAll(async () => {
    await putListing(handle, { blockMinutes: 60, floorMinor: 7000, currency: "USD" });
    const port = await freePort();
    OFF = `http://127.0.0.1:${port}`;
    server = frontServer(port, "off");
    const deadline = Date.now() + 30_000;
    for (;;) {
      if (server.child.exitCode !== null) {
        throw new Error(`the front server exited with ${server.child.exitCode}:\n${server.said()}`);
      }
      try {
        if ((await fetch(`${OFF}/`)).status < 500) break;
      } catch {
        // Not listening yet.
      }
      if (Date.now() > deadline)
        throw new Error(`the front server never answered:\n${server.said()}`);
      await new Promise((resolve) => setTimeout(resolve, 250));
    }
  });

  test.afterAll(() => {
    if (server && server.child.exitCode === null) server.child.kill();
  });

  test("the @ address is the page, its twin and its negotiated markdown", async () => {
    const page = await fetch(`${OFF}/@${handle}`, { headers: { accept: "text/html" } });
    expect(page.status).toBe(200);
    const html = await page.text();
    expect(html).toContain("data-market");
    expect(canonicalHrefs(html)).toEqual([`${OFF}/@${handle}`]);

    const twin = await fetch(`${OFF}/@${handle}.md`);
    expect(twin.status).toBe(200);
    expect(twin.headers.get("content-type")).toContain("text/markdown");

    const negotiated = await fetch(`${OFF}/@${handle}`, { headers: { accept: "text/markdown" } });
    expect(negotiated.status).toBe(200);
    expect(negotiated.headers.get("content-type")).toContain("text/markdown");
  });

  test("the bare address is the site's ordinary 404, with no redirect of any kind", async () => {
    const bare = await fetch(`${OFF}/${handle}`, {
      headers: { accept: "text/html" },
      redirect: "manual",
    });
    expect(bare.status).toBe(404);
    expect(bare.headers.get("location")).toBeNull();
    const html = await bare.text();
    // The site's ordinary 404, not the handle route's: a valid name is not told the handle rules.
    expect(html).toContain("This page does not exist");
    expect(html).not.toContain("Seller handles are 3");
    expect(html).not.toContain("data-market");
    expect(canonicalHrefs(html)).toEqual([]);

    for (const [address, accept] of [
      [`/${handle}.md`, "*/*"],
      [`/${handle}`, "text/markdown"],
      [`/${handle.toUpperCase()}`, "text/html"],
      [`/${handle.toUpperCase()}.md`, "*/*"],
    ] as const) {
      const response = await fetch(`${OFF}${address}`, { headers: { accept }, redirect: "manual" });
      expect(response.status, `${address} (${accept})`).toBe(404);
      expect(response.headers.get("location"), address).toBeNull();
      expect(response.headers.get("content-type") ?? "", address).not.toContain("text/markdown");
    }
  });

  test("the doors that lead to the page lead to the @ address", async () => {
    // A mixed-case `@` folds and stays on the `@` form.
    const folded = await fetch(`${OFF}/@${handle.toUpperCase()}`, {
      headers: { accept: "text/html" },
      redirect: "manual",
    });
    expect(folded.status).toBe(301);
    expect(folded.headers.get("location")).toBe(`/@${handle}`);

    // The legacy `/t/` page and twin land on the `@` address in one hop, never on the bare 404.
    const legacy = await fetch(`${OFF}/t/${handle}`, { redirect: "manual" });
    expect(legacy.status).toBe(301);
    expect(legacy.headers.get("location")).toMatch(new RegExp(`/@${handle}$`));
    const legacyMd = await fetch(`${OFF}/t/${handle}.md`, { redirect: "manual" });
    expect(legacyMd.status).toBe(301);
    expect(legacyMd.headers.get("location")).toBe(`/@${handle}.md`);

    // The control: the rest of the site is untouched by the switch.
    expect((await fetch(`${OFF}/tags`)).status).toBe(200);
  });
});

test("a value the switch does not know refuses the boot", async () => {
  const port = await freePort();
  const { child, said } = frontServer(port, "maybe");
  const code = await new Promise<number | null>((resolve) => {
    const timer = setTimeout(() => {
      child.kill();
      resolve(null);
    }, 20_000);
    child.on("exit", (exit) => {
      clearTimeout(timer);
      resolve(exit);
    });
  });
  expect(code, `the front server kept running on a bad switch value:\n${said()}`).not.toBeNull();
  expect(code).not.toBe(0);
  expect(said()).toContain("EVER_NOW_BARE_HANDLE_PAGES");
});
