// SPDX-License-Identifier: Apache-2.0
/**
 * The `?next=` allowlist (`safe-next.ts`): which visitor-supplied destinations this site will
 * redirect a browser to after a sign-in.
 *
 * The load-bearing property is asymmetric, so the suite is too. A refusal that is wrong is an
 * open redirect — a phishing primitive on a genuine `now.ever.co` link — so the hostile inputs are
 * enumerated by SPELLING rather than by category: `//evil.com`, `/\evil.com` and `/%2f%2fevil.com`
 * are one idea wearing three costumes, and a check written against any one of them lets the other
 * two through. That is exactly how this bug ships.
 *
 * The accepting cases are not decoration. A function that refused everything would satisfy every
 * rejection below and silently strand every visitor on `/dashboard`, so each rejection group is
 * paired with the nearest thing that must still work.
 *
 * Like the other unit suites here, this is necessary and not sufficient: that the login flow
 * actually CONSULTS the allowlist is held by `e2e/login-next.spec.ts` against a real browser.
 */
import { describe, expect, it } from "vitest";

import { HANDLE } from "./reserved";
import { DEFAULT_NEXT, safeNext } from "./safe-next";

describe("safeNext", () => {
  it("returns real app paths unchanged", () => {
    for (const path of [
      "/dashboard",
      "/tag/rust",
      "/maya-chen",
      "/dashboard?tab=sales#gate",
      "/daily/2026-08-30",
      "/tags?filter=design",
      "/", // the board — the shortest destination there is
    ]) {
      expect(safeNext(path), `${path} must survive the allowlist`).toBe(path);
    }
  });

  it("defaults when there is nothing to honour", () => {
    expect(safeNext(null)).toBe(DEFAULT_NEXT);
    expect(safeNext(undefined)).toBe(DEFAULT_NEXT);
    expect(safeNext("")).toBe(DEFAULT_NEXT);
    // The default is a path this allowlist would itself accept — a default that failed its own
    // rules would be a redirect loop waiting for the first refusal.
    expect(safeNext(DEFAULT_NEXT)).toBe(DEFAULT_NEXT);
  });

  it("refuses anything that is not rooted at exactly one slash", () => {
    for (const hostile of [
      "//evil.com", // protocol-relative: the browser reads it as https://evil.com
      "//", // the same idea with nothing after it
      "///evil.com",
      "//evil.com/dashboard", // dressed up to look like one of ours
      "https://evil.com",
      "http://evil.com",
      "dashboard", // relative: resolves against whatever page emitted it
      "../dashboard",
      " /dashboard", // a leading space is not a slash, and trimming is how this rule gets lost
    ]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The control: one slash, and the same host name is an ordinary path segment.
    expect(safeNext("/evil.com")).toBe("/evil.com");
  });

  it("refuses a backslash anywhere, because parsers normalise it to a slash", () => {
    for (const hostile of ["/\\evil.com", "\\\\evil.com", "\\/evil.com", "/dashboard\\..\\evil"]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The control: forward slashes at the same depth are a normal nested path.
    expect(safeNext("/dashboard/sales")).toBe("/dashboard/sales");
  });

  it("refuses a scheme or userinfo in the path part", () => {
    for (const hostile of [
      "javascript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "/javascript:alert(1)", // rooted, and still carrying a scheme
      "/https://evil.com",
      "/user@evil.com",
      "/redirect:https://evil.com",
    ]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The controls: after `?` or `#` the browser has already committed to this origin, so the
    // same punctuation is inert and must NOT cost the visitor their destination.
    expect(safeNext("/tags?sort=price:asc")).toBe("/tags?sort=price:asc");
    expect(safeNext("/dashboard#slot:next")).toBe("/dashboard#slot:next");
  });

  it("accepts a seller's page, /@handle, and no other @ in the path", () => {
    // A seller's page is `/@{handle}`, and signing in on the way to buy from a seller
    // must land back on that seller's page.
    expect(safeNext("/@wren")).toBe("/@wren");
    expect(safeNext("/@maya-chen-4821?bid=12")).toBe("/@maya-chen-4821?bid=12");
    // The encoded spelling is the same page (`pageHandleIn` decodes the segment once on every
    // surface), so following it lands on the seller rather than a 404.
    expect(safeNext("/%40wren")).toBe("/%40wren");
    for (const hostile of [
      "/@evil.com", // a host after the @ is the userinfo trick, not a handle
      "/@user@evil",
      "/@wren/x", // the page is one segment; nothing nests under it
      "/@wren.md",
      "/x/@wren",
      "//@wren",
      "/@",
      "/@@wren",
    ]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The restated shape stays level with `HANDLE`, at every boundary the regime has.
    for (const name of [
      "abc",
      "a".repeat(30),
      "a".repeat(31),
      "ab",
      "Wren",
      "1abc",
      "a-b",
      "a_b",
    ]) {
      expect(safeNext(`/@${name}`) === `/@${name}`, name).toBe(HANDLE.test(name));
    }
  });

  it("refuses control characters, including the ones a parser silently strips", () => {
    for (const hostile of [
      "/path\u0000", // NUL truncates the string for anything downstream written in C
      "/java\nscript:alert(1)", // the newline is removed while parsing; the scheme survives
      "/dashboard\r\nLocation: https://evil.com", // header injection
      "/java\tscript:alert(1)",
      "/dashboard\u007f",
    ]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The control: a printable path with the same shape is fine.
    expect(safeNext("/javascriptalert1")).toBe("/javascriptalert1");
  });

  it("refuses what percent-decodes into one of the above", () => {
    for (const hostile of [
      "/%2f%2fevil.com", // → //evil.com
      "/%2F%2Fevil.com", // the same, upper case: a case-sensitive check misses this one
      "/%5cevil.com", // → /\evil.com
      "/%40evil.com", // → /@evil.com, the userinfo trick with its punctuation hidden
      "/%00", // → NUL
    ]) {
      expect(safeNext(hostile), `${JSON.stringify(hostile)} must be refused`).toBe(DEFAULT_NEXT);
    }
    // The control: percent-encoding is not itself suspicious — an encoded space in a real path
    // decodes to a real path and must come back verbatim, still encoded.
    expect(safeNext("/tag/machine%20learning")).toBe("/tag/machine%20learning");
  });

  it("treats a malformed escape as unsafe rather than throwing", () => {
    for (const malformed of ["/%", "/%zz", "/dashboard?tab=%E0%A4%A", "/%C0%80"]) {
      expect(safeNext(malformed), `${JSON.stringify(malformed)} must be refused`).toBe(
        DEFAULT_NEXT,
      );
    }
  });

  it("caps the length so an absurd value cannot ride through", () => {
    // Refused for its size alone: every other rule would pass this one.
    const absurd = `/tag/${"a".repeat(600)}`;
    expect(safeNext(absurd)).toBe(DEFAULT_NEXT);
    // The control: a path exactly AT the cap is still honoured, so the boundary is a cap and not
    // an off-by-one ban on the longest legitimate destination.
    const long = `/tag/${"a".repeat(507)}`;
    expect(long.length).toBe(512);
    expect(safeNext(long)).toBe(long);
  });

  it("refuses this origin’s own redirector — same-origin is not the same as safe", () => {
    // The hole this closes: /out/{id} is a real redirect to a SELLER-SUPPLIED url, and anybody can
    // mint one (sign up, claim a handle, save a profile link, read the id back). Without this rule
    // ?next=/out/<id> is a phishing primitive wearing a genuine now.ever.co address.
    for (const redirector of [
      "/out/01JA6R3ZK9WX5M2Q8TDVH4CNPB",
      "/out/",
      "/v1/sellers/x/market",
      "/rt/sse",
      "/og/maya.png",
    ]) {
      expect(safeNext(redirector), `${JSON.stringify(redirector)} must be refused`).toBe(
        DEFAULT_NEXT,
      );
    }
    // Percent-encoding does not smuggle it past either.
    expect(safeNext("/%6fut/01JA6R3ZK9WX5M2Q8TDVH4CNPB")).toBe(DEFAULT_NEXT);
    // The controls: a handle that merely STARTS like one of those prefixes is a real page, and so
    // is an ordinary destination — the rule bans lanes, not names.
    expect(safeNext("/outdoors")).toBe("/outdoors");
    expect(safeNext("/v1-consulting")).toBe("/v1-consulting");
    expect(safeNext("/tags")).toBe("/tags");
  });
});
