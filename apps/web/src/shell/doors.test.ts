// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import { loadsAfresh } from "./doors";

describe("loadsAfresh", () => {
  it("loads a page that plain scripts work: the router would draw it dead", () => {
    // Signing out of the dashboard, the logo on a hydrated page, a link to a board or a seller.
    for (const [from, to] of [
      ["/dashboard", "/"],
      ["/login", "/"],
      ["/refunds", "/today"],
      ["/dashboard", "/tags"],
      ["/dashboard/settings", "/@maria"],
      ["/login", "/%40maria"],
      ["/login", "/sell"],
    ] as const) {
      expect(loadsAfresh(from, to), `${from} to ${to}`).toBe(true);
    }
  });

  it("loads the other frame, whichever way it is crossed", () => {
    for (const [from, to] of [
      ["/login/verify", "/dashboard"],
      ["/refunds", "/dashboard"],
      ["/dashboard", "/refunds"],
      ["/dashboard", "/login"],
    ] as const) {
      expect(loadsAfresh(from, to), `${from} to ${to}`).toBe(true);
    }
  });

  it("leaves the router its own: the dashboard, and the website's hydrated pages", () => {
    for (const [from, to] of [
      ["/dashboard", "/dashboard"],
      ["/dashboard", "/dashboard/settings"],
      ["/login", "/login/check"],
      ["/refunds", "/aup"],
    ] as const) {
      expect(loadsAfresh(from, to), `${from} to ${to}`).toBe(false);
    }
  });
});
