// SPDX-License-Identifier: Apache-2.0
/**
 * The content-coding an HTML response leaves `serve.mjs` in.
 *
 * ## Why the server compresses at all
 *
 * Self-host is `docker compose up` with nothing in front (AGENTS.md), so whatever `serve.mjs`
 * sends is what a self-hosted visitor downloads, and it is also exactly what the performance gate
 * measures. Uncompressed, that is 76 to 148 KB per public page, of which 47 to 61 KB is the
 * inlined CSS. The hosted site's edge re-encodes the same pages as brotli (about 20 KB), so without
 * compression here the gate would price bytes no visitor of the hosted site receives, and
 * self-hosters would pay them for real.
 *
 * The bytes are what Lighthouse's mobile simulation prices. Lantern models TCP slow start, so a
 * document's first paint moves up one 150 ms round trip each time its transfer crosses a line
 * (…, 43,800, 74,460, 105,120, 135,780, 166,440 B). Unencoded, ten of the eleven
 * public pages sat between 74,460 and 105,120 B, at a mobile LCP of 1.8 s that leaves 99 before any
 * main-thread work, and `/tags` at 147,503 B sat two lines higher and scored 96 to 98 in every CI
 * run. Encoded, the same pages transfer 18 to 24 KB, LCP falls by exactly two round trips to 1.5 s,
 * and they score 100 (measured).
 *
 * ## Why HTML only
 *
 * The HTML branch of `serve.mjs` already buffers the whole document (it inlines the CSS), so
 * encoding it costs one synchronous call on a body that exists anyway. Everything else either
 * streams (SSE, where a compressor would buffer the stream: see `crates/api/src/sse.rs`) or is a
 * hashed static asset whose cost is paid once per cache, not once per page.
 *
 * ## The levels
 *
 * The document is rendered per request (it carries a per-response CSP nonce), so it is encoded
 * per request, and the level is chosen for that. Measured on two real documents:
 *
 * | document | raw | gzip 6 | brotli 4 | brotli 5 | brotli 11 |
 * |---|---|---|---|---|---|
 * | `/about` | 78,396 B | 18,366 B, 1.3 ms | 18,703 B, 1.2 ms | 17,387 B, 2.0 ms | |
 * | `/pricing` | 105,637 B | 26,526 B, 1.7 ms | 24,610 B, 1.4 ms | 22,960 B, 2.5 ms | 20,414 B, 117 ms |
 *
 * Brotli 4 lost to gzip on `/about`, so 5: smaller than gzip on both for about a millisecond more.
 * Brotli 11 spends a tenth of a second per request, which no request should.
 *
 * ## Compression and secrets
 *
 * Compressing a response that carries a secret beside attacker-chosen text is the BREACH
 * pattern. The hosted site already compresses these same documents at the edge, so encoding them
 * one hop earlier changes nothing there, and the only per-response value in a public page is the
 * CSP nonce, which is new on every response and so cannot be recovered across requests.
 */
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

/** The codings this server can produce, in its own order of preference for a tie. */
const SUPPORTED = ["br", "gzip"];

/**
 * The coding to send for this `Accept-Encoding` value, or `null` for identity.
 *
 * RFC 9110 §12.5.3: a coding with `q=0` is refused, `*` stands for every coding the header does
 * not name, and a missing header asks for nothing. The highest weight wins; on a tie the server's
 * preference (brotli, then gzip) decides. `x-gzip` is gzip's old alias.
 *
 * @param {string | string[] | undefined} header
 * @returns {"br" | "gzip" | null}
 */
export function negotiateHtmlEncoding(header) {
  const value = Array.isArray(header) ? header.join(",") : header;
  if (!value) return null;
  /** @type {Map<string, number>} */
  const weights = new Map();
  for (const part of value.split(",")) {
    const [rawName, ...params] = part.trim().split(";");
    let name = rawName.trim().toLowerCase();
    if (!name) continue;
    if (name === "x-gzip") name = "gzip";
    let q = 1;
    for (const param of params) {
      const [key, raw] = param.split("=").map((s) => s.trim().toLowerCase());
      if (key === "q") {
        const parsed = Number(raw);
        q = Number.isFinite(parsed) ? Math.min(Math.max(parsed, 0), 1) : 0;
      }
    }
    // A repeated coding keeps its highest weight rather than whichever came last.
    weights.set(name, Math.max(weights.get(name) ?? 0, q));
  }
  let best = null;
  let bestQ = 0;
  for (const coding of SUPPORTED) {
    const q = weights.get(coding) ?? weights.get("*") ?? 0;
    if (q > bestQ) {
      best = coding;
      bestQ = q;
    }
  }
  return best;
}

/**
 * The document's bytes in the given coding.
 *
 * @param {string} html
 * @param {"br" | "gzip" | null} encoding
 * @returns {Buffer}
 */
export function encodeHtml(html, encoding) {
  const raw = Buffer.from(html, "utf8");
  if (encoding === "br") {
    return brotliCompressSync(raw, {
      params: {
        [constants.BROTLI_PARAM_QUALITY]: 5,
        [constants.BROTLI_PARAM_MODE]: constants.BROTLI_MODE_TEXT,
        [constants.BROTLI_PARAM_SIZE_HINT]: raw.length,
      },
    });
  }
  if (encoding === "gzip") return gzipSync(raw, { level: 6 });
  return raw;
}

/**
 * A `Vary` value that also names `accept-encoding`, keeping whatever it already named.
 *
 * Every negotiated response says so, the identity one included: a cache that stored the identity
 * body for one client must not hand it to the next as if no choice had been made, and the reverse
 * is a broken page.
 *
 * @param {string | string[] | undefined} existing
 * @returns {string}
 */
export function varyOnAcceptEncoding(existing) {
  const current = (Array.isArray(existing) ? existing.join(",") : (existing ?? ""))
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (current.some((v) => v === "*" || v.toLowerCase() === "accept-encoding")) {
    return current.join(", ");
  }
  return [...current, "accept-encoding"].join(", ");
}

/**
 * The `Cache-Control` of an HTML answer: what the route said, and `no-store` for an error page
 * whose route said nothing.
 *
 * A missing file ends here too, as the site's 404 page. With no header on it Cloudflare keeps a
 * 404 for three minutes when the address ends in `.js` or `.css`. During a release old and new
 * pods answer side by side, so a new page's script can be asked of an old pod: one such miss, kept
 * at the edge, took that script from every visitor until it expired (seen on stage, 2026-12-25).
 */
export function htmlCacheControl(status, existing) {
  if (existing) return existing;
  return status >= 400 ? "no-store" : undefined;
}
