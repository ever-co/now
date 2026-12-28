// SPDX-License-Identifier: Apache-2.0
/**
 * **`/cookies` names every cookie and every browser-storage key the site actually writes.**
 *
 * The page says of itself that it "lists every cookie and every piece of browser storage the Ever Now
 * market uses". That sentence is only true while somebody remembers to update the page when the
 * shell grows a preference, and it is easy to forget. So the lists are derived here from the code
 * that writes them, not from a list typed into this file:
 *
 *  - **Storage keys** are every `*_KEY` string `~/shell/theme` exports (`theme.test.ts` pins the
 *    scripts that write them to those same constants), and the two the app launcher writes, read
 *    from `@ever-co/ui` itself.
 *  - **Cookies** are every name a server module hands to `setCookie(...)`, read from the source of
 *    `src/server/`, with the constant resolved in the same file.
 *
 * Not covered, and why: `live/market.js` keeps an anonymous bidder id (`ever-now-guest`) on the direct
 * bid lane, which a page renders only when this deployment has no card checkout. Every deployed
 * environment has one, so that key is not written there.
 *
 * SSR project, because the question is what is in the bytes of the page.
 */

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { ANONYMOUS_USER, INTRO_STORAGE_KEY, prefsKey } from "@ever-co/ui/app-switcher";
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it } from "vitest";

import CookiesPage from "./routes/cookies";
import * as shellState from "./shell/theme";

const HERE = dirname(fileURLToPath(import.meta.url));

/** `/cookies` as the server sends it, inside the providers its `Title` and `Meta` read. */
function renderCookies(): string {
  const event = {
    request: new Request("http://ever.test/cookies"),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url="/cookies">
          <Route path="/cookies" component={CookiesPage} />
        </Router>
      </MetaProvider>
    )),
  );
}

/** Every browser-storage key the two shells write: ours, then the app launcher's. */
function storageKeys(): string[] {
  const ours = Object.entries(shellState)
    .filter(([name, value]) => name.endsWith("_KEY") && typeof value === "string")
    .map(([, value]) => value as string);
  return [...ours, prefsKey(ANONYMOUS_USER), INTRO_STORAGE_KEY];
}

/** Every cookie a server module sets: `setCookie(NAME, …)` with `const NAME = "…"` beside it. */
function cookieNames(): string[] {
  const dir = join(HERE, "server");
  const names: string[] = [];
  for (const file of readdirSync(dir).filter((f) => f.endsWith(".ts") && !f.includes(".test."))) {
    const source = readFileSync(join(dir, file), "utf8");
    for (const call of source.matchAll(/\bsetCookie\(\s*([A-Za-z_$][\w$]*|"[^"]+")/g)) {
      const argument = call[1] ?? "";
      if (argument.startsWith('"')) {
        names.push(argument.slice(1, -1));
        continue;
      }
      const constant = new RegExp(`\\bconst ${argument}\\s*=\\s*"([^"]+)"`).exec(source)?.[1];
      // A name this reader cannot resolve is a failure, not a skip: skipping it would let a cookie
      // set through a computed name go unlisted with this test green.
      expect(
        constant,
        `${file}: cannot resolve the cookie name in setCookie(${argument}`,
      ).toBeTruthy();
      names.push(constant ?? "");
    }
  }
  return [...new Set(names)];
}

describe("/cookies", () => {
  const page = renderCookies();
  const listed = new Set([...page.matchAll(/<code>([^<]+)<\/code>/g)].map((m) => m[1] ?? ""));

  it("reads the code it is checked against", () => {
    // The controls: each reader finds what has been there since the page shipped, so a green run
    // below cannot be a run where a regex matched nothing.
    expect(storageKeys()).toEqual(
      expect.arrayContaining(["ever-theme", "ever-frame", "ever-now-ask"]),
    );
    expect(cookieNames()).toEqual(expect.arrayContaining(["ever_now_session", "ever_now_next"]));
    expect(listed.has("ever_now_session")).toBe(true);
  });

  it("lists every browser-storage key the shell writes", () => {
    expect(storageKeys().filter((key) => !listed.has(key))).toEqual([]);
  });

  it("lists every cookie the server sets", () => {
    expect(cookieNames().filter((name) => !listed.has(name))).toEqual([]);
  });
});
