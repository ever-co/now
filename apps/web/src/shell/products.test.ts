// SPDX-License-Identifier: Apache-2.0
import { EVER_APPS } from "@ever-co/ui/catalog";
import { describe, expect, it } from "vitest";

import { PRODUCTS } from "./products";

describe("the footer's product strip", () => {
  it("is the shared Ever catalog, in its order and its words, without Ever Now", () => {
    expect(PRODUCTS).toEqual(
      EVER_APPS.filter((app) => app.id !== "now").map((app) => ({
        id: app.id,
        name: app.name,
        site: app.site,
        line: app.line,
        tile: app.tile.bg,
        soon: app.status === "soon",
      })),
    );
  });
});
