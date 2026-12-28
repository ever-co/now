// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./html-encoding.mjs`.
 *
 * Plain JavaScript for the same reason `head-rules.mjs` is: `serve.mjs` runs under plain Node with
 * no build step, and the coding has to be chosen by the process that holds the request.
 */

/** The coding to send for this `Accept-Encoding` value, or `null` for identity. */
export function negotiateHtmlEncoding(header: string | string[] | undefined): "br" | "gzip" | null;

/** The document's bytes in the given coding (`null` returns the UTF-8 bytes unchanged). */
export function encodeHtml(html: string, encoding: "br" | "gzip" | null): Buffer;

/** A `Vary` value that also names `accept-encoding`, keeping whatever it already named. */
export function varyOnAcceptEncoding(existing: string | string[] | undefined): string;

/** The `Cache-Control` of an HTML answer; an error page the route said nothing about is `no-store`. */
export function htmlCacheControl(status: number, existing: string | undefined): string | undefined;
