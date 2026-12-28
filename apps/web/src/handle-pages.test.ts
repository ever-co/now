// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import {
  BARE_PAGES_VAR,
  barePagesOn,
  caseFold,
  markdownHandle,
  pageAddress,
  pageHandleIn,
  parseBarePages,
} from "./handle-pages";
import { isReservedHandle } from "./reserved";
import { profilePath, siteUrl } from "./site-origin";

/**
 * The `/@{handle}` address and the `EVER_NOW_BARE_HANDLE_PAGES` switch.
 *
 * `serve.mjs` calls `.listen()` at import, so the routing decisions it makes on a seller's address
 * are these functions, held here for BOTH positions of the switch: each "off" refusal has its "on"
 * control beside it, and each bare answer has its `@` twin that answers whatever the switch says.
 */

const isHandle = (name: string) => !isReservedHandle(name);
const MD = "text/markdown";

describe("profilePath", () => {
  it("is the @ form, one encoded segment", () => {
    expect(profilePath("wren")).toBe("/@wren");
    expect(siteUrl(profilePath("maya-chen-4821"))).toMatch(/^https?:\/\/[^/]+\/@maya-chen-4821$/);
    // Encoded as one segment: a name that was never claimable cannot add a segment or a query.
    expect(profilePath("a/b?c")).toBe("/@a%2Fb%3Fc");
  });
});

describe("the switch", () => {
  it("is on when unset, empty or on, and off only for off", () => {
    expect(BARE_PAGES_VAR).toBe("EVER_NOW_BARE_HANDLE_PAGES");
    expect(parseBarePages(undefined)).toEqual({ on: true });
    expect(parseBarePages("")).toEqual({ on: true });
    expect(parseBarePages("on")).toEqual({ on: true });
    expect(parseBarePages(" ON ")).toEqual({ on: true });
    expect(parseBarePages("off")).toEqual({ on: false });
    expect(parseBarePages("Off")).toEqual({ on: false });
  });

  it("refuses a value it would have to guess at, so the server refuses to boot on it", () => {
    for (const guess of ["false", "0", "no", "of"]) {
      expect(parseBarePages(guess), guess).toHaveProperty("error");
      expect(() => barePagesOn({ [BARE_PAGES_VAR]: guess }), guess).toThrow(BARE_PAGES_VAR);
    }
    // The controls: the two words it does take.
    expect(barePagesOn({ [BARE_PAGES_VAR]: "off" })).toBe(false);
    expect(barePagesOn({})).toBe(true);
  });
});

describe("pageAddress", () => {
  it("strips the @ whatever the switch says, and takes the bare form only while it is on", () => {
    for (const bareOn of [true, false]) {
      expect(pageAddress("@wren", bareOn)).toEqual({ handle: "wren", prefix: "@" });
    }
    expect(pageAddress("wren", true)).toEqual({ handle: "wren", prefix: "" });
    expect(pageAddress("wren", false)).toBeNull();
  });
});

describe("pageHandleIn", () => {
  it("decodes the raw segment once, so /%40wren is the page /@wren is, on every surface", () => {
    for (const bareOn of [true, false]) {
      expect(pageHandleIn("@wren", bareOn, isHandle)).toBe("wren");
      expect(pageHandleIn("%40wren", bareOn, isHandle)).toBe("wren");
      // The twin and the fold read the same segment the same way.
      expect(markdownHandle("/%40wren.md", undefined, bareOn, isHandle)).toBe("wren");
      expect(markdownHandle("/%40wren", MD, bareOn, isHandle)).toBe("wren");
      expect(caseFold("/%40Wren", bareOn, isHandle)).toEqual({
        handle: "wren",
        location: "/@wren",
      });
      // Once, not twice: an encoded `%` is a `%`, which no handle contains.
      expect(pageHandleIn("%2540wren", bareOn, isHandle)).toBeNull();
      // A malformed escape is no seller, never a throw.
      expect(pageHandleIn("%E0%A4%A", bareOn, isHandle)).toBeNull();
      // Reserved and malformed names, encoded or not.
      expect(pageHandleIn("%40dashboard", bareOn, isHandle)).toBeNull();
      expect(pageHandleIn("@%40wren", bareOn, isHandle)).toBeNull();
    }
    expect(pageHandleIn("wr%65n", true, isHandle)).toBe("wren");
    expect(pageHandleIn("wr%65n", false, isHandle)).toBeNull();
  });
});

describe("markdownHandle", () => {
  it("serves the twin at /@handle.md and on /@handle negotiated, in both positions", () => {
    for (const bareOn of [true, false]) {
      expect(markdownHandle("/@wren.md", undefined, bareOn, isHandle)).toBe("wren");
      expect(markdownHandle("/@wren", MD, bareOn, isHandle)).toBe("wren");
      // The control: the page itself, asked for as HTML, is not the twin.
      expect(markdownHandle("/@wren", "text/html", bareOn, isHandle)).toBeNull();
    }
  });

  it("serves the bare twin only while the bare pages answer", () => {
    expect(markdownHandle("/wren.md", undefined, true, isHandle)).toBe("wren");
    expect(markdownHandle("/wren", MD, true, isHandle)).toBe("wren");
    expect(markdownHandle("/wren.md", undefined, false, isHandle)).toBeNull();
    expect(markdownHandle("/wren", MD, false, isHandle)).toBeNull();
  });

  it("never answers for a reserved or malformed name behind either form", () => {
    for (const bareOn of [true, false]) {
      for (const path of ["/@docs.md", "/@today.md", "/@UPPER.md", "/@x.md", "/@@wren.md"]) {
        expect(markdownHandle(path, undefined, bareOn, isHandle), path).toBeNull();
      }
      expect(markdownHandle("/@dashboard", MD, bareOn, isHandle)).toBeNull();
      expect(markdownHandle("/%E0%A4%A.md", undefined, bareOn, isHandle)).toBeNull();
      expect(markdownHandle("/@wren/x", MD, bareOn, isHandle)).toBeNull();
    }
    expect(markdownHandle("/docs.md", undefined, true, isHandle)).toBeNull();
  });
});

describe("caseFold", () => {
  it("folds /@Wren to /@wren, staying on the @ form, in both positions", () => {
    for (const bareOn of [true, false]) {
      expect(caseFold("/@Wren", bareOn, isHandle)).toEqual({ handle: "wren", location: "/@wren" });
      expect(caseFold("/@Wren.md", bareOn, isHandle)).toEqual({
        handle: "wren",
        location: "/@wren.md",
      });
      // The controls: an already-canonical address, and a name that is no handle in any case.
      expect(caseFold("/@wren", bareOn, isHandle)).toBeNull();
      expect(caseFold("/@ADMIN", bareOn, isHandle)).toBeNull();
    }
  });

  it("folds the bare /Wren only while the bare pages answer, and never to the @ form", () => {
    expect(caseFold("/Wren", true, isHandle)).toEqual({ handle: "wren", location: "/wren" });
    expect(caseFold("/Wren.md", true, isHandle)).toEqual({ handle: "wren", location: "/wren.md" });
    // Off: no redirect of any kind from a bare address — the app answers its 404.
    expect(caseFold("/Wren", false, isHandle)).toBeNull();
    expect(caseFold("/Wren.md", false, isHandle)).toBeNull();
  });
});
