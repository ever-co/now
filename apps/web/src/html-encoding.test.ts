// SPDX-License-Identifier: Apache-2.0
/**
 * The coding `serve.mjs` sends an HTML document in.
 *
 * Tested as pure functions because that is what they are: the header in, a coding out, and bytes
 * that must decode back to the exact document. `ssr-check.mjs` keeps the other side, on the real
 * server: every page the performance gate measures must come back encoded, or the gate refuses to
 * score it.
 */

import { brotliDecompressSync, gunzipSync } from "node:zlib";
import { describe, expect, it } from "vitest";

import {
  encodeHtml,
  htmlCacheControl,
  negotiateHtmlEncoding,
  varyOnAcceptEncoding,
} from "../html-encoding.mjs";

describe("negotiateHtmlEncoding", () => {
  it("sends identity when the client names no coding", () => {
    // The control: a client that asked for nothing must get bytes it can read.
    expect(negotiateHtmlEncoding(undefined)).toBeNull();
    expect(negotiateHtmlEncoding("")).toBeNull();
    expect(negotiateHtmlEncoding("identity")).toBeNull();
    expect(negotiateHtmlEncoding("deflate")).toBeNull();
  });

  it("picks brotli over gzip on a tie, as Chrome over HTTPS asks", () => {
    expect(negotiateHtmlEncoding("gzip, deflate, br, zstd")).toBe("br");
  });

  it("picks gzip when brotli is not offered, as Chrome over plain HTTP asks", () => {
    // Lighthouse in CI talks to http://127.0.0.1, and Chrome advertises brotli only on secure
    // origins, so this is the line the performance gate exercises.
    expect(negotiateHtmlEncoding("gzip, deflate")).toBe("gzip");
    expect(negotiateHtmlEncoding("x-gzip")).toBe("gzip");
  });

  it("follows the weights", () => {
    expect(negotiateHtmlEncoding("br;q=0.5, gzip;q=0.8")).toBe("gzip");
    expect(negotiateHtmlEncoding("br;q=0.9, gzip;q=0.8")).toBe("br");
  });

  it("never sends a coding the client refused with q=0", () => {
    expect(negotiateHtmlEncoding("br;q=0, gzip")).toBe("gzip");
    expect(negotiateHtmlEncoding("br;q=0, gzip;q=0")).toBeNull();
    expect(negotiateHtmlEncoding("gzip;q=0, *")).toBe("br");
    expect(negotiateHtmlEncoding("*;q=0")).toBeNull();
  });

  it("reads * as every coding the header does not name", () => {
    expect(negotiateHtmlEncoding("*")).toBe("br");
    expect(negotiateHtmlEncoding("br;q=0, *")).toBe("gzip");
  });

  it("is not fooled by case, spacing, a repeated coding or a malformed weight", () => {
    expect(negotiateHtmlEncoding(" GZIP ; Q=1 ")).toBe("gzip");
    expect(negotiateHtmlEncoding("br;q=0, br;q=1")).toBe("br");
    expect(negotiateHtmlEncoding("br;q=banana, gzip")).toBe("gzip");
    expect(negotiateHtmlEncoding(["gzip", "br"])).toBe("br");
  });
});

describe("encodeHtml", () => {
  // Non-ASCII on purpose: the document is UTF-8, and a version that encoded string length rather
  // than bytes would corrupt exactly these characters.
  const html = `<!DOCTYPE html><html><head><style>${".a{color:red}".repeat(500)}</style></head><body><p>Ever Now — €5 · ✓</p></body></html>`;

  it("round-trips brotli and gzip to the exact document", () => {
    expect(brotliDecompressSync(encodeHtml(html, "br")).toString("utf8")).toBe(html);
    expect(gunzipSync(encodeHtml(html, "gzip")).toString("utf8")).toBe(html);
  });

  it("returns the UTF-8 bytes unchanged for identity", () => {
    expect(encodeHtml(html, null).equals(Buffer.from(html, "utf8"))).toBe(true);
  });

  it("actually shrinks a document that repeats its CSS", () => {
    // The reason the function exists: an encoder that returned its input would pass both tests
    // above.
    const raw = Buffer.byteLength(html, "utf8");
    expect(encodeHtml(html, "br").length).toBeLessThan(raw / 4);
    expect(encodeHtml(html, "gzip").length).toBeLessThan(raw / 4);
  });
});

describe("varyOnAcceptEncoding", () => {
  it("adds accept-encoding to an empty or existing Vary", () => {
    expect(varyOnAcceptEncoding(undefined)).toBe("accept-encoding");
    expect(varyOnAcceptEncoding("accept")).toBe("accept, accept-encoding");
    expect(varyOnAcceptEncoding(["accept", "cookie"])).toBe("accept, cookie, accept-encoding");
  });

  it("does not repeat it, and leaves Vary: * alone", () => {
    expect(varyOnAcceptEncoding("Accept-Encoding")).toBe("Accept-Encoding");
    expect(varyOnAcceptEncoding("*")).toBe("*");
  });
});

describe("htmlCacheControl", () => {
  it("keeps an error page out of every cache", () => {
    expect(htmlCacheControl(404, undefined)).toBe("no-store");
    expect(htmlCacheControl(410, undefined)).toBe("no-store");
    expect(htmlCacheControl(500, undefined)).toBe("no-store");
  });

  it("adds nothing to a page, a redirect, or an answer whose route chose", () => {
    // The controls: a rule that said `no-store` to everything would pass the test above.
    expect(htmlCacheControl(200, undefined)).toBeUndefined();
    expect(htmlCacheControl(301, undefined)).toBeUndefined();
    expect(htmlCacheControl(404, "public, max-age=60")).toBe("public, max-age=60");
  });
});
