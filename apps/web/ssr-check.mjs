// SPDX-License-Identifier: Apache-2.0
/**
 * Asserts the properties that make the board page indexable.
 *
 * These broke silently once already: streaming SSR put the rows in an inert <template> after
 * </html> and flushed </head> before the title existed. A browser looked fine; a crawler saw an
 * empty, untitled page. Nothing in a normal test suite would have noticed.
 *
 * Usage: node ssr-check.mjs http://127.0.0.1:3000/tag/tag-000000
 *        node ssr-check.mjs http://127.0.0.1:3000/about --css-only
 *
 * `--css-only` keeps just the server's outcomes (the two CSS assertions and the encoding one),
 * for a page that is not board-shaped. The indexability checks below are about a page with rows,
 * a description and a canonical; the server ones are about EVERY page, because the failure they
 * catch is a property of the server rather than of any route — when the inliner stops matching,
 * it stops matching site-wide, and the same holds for the encoder.
 */
import { get as httpGet } from "node:http";
import { get as httpsGet } from "node:https";
import { renderBlockingStylesheets } from "./css-inline.mjs";

const url = process.argv[2];
if (!url) {
  console.error("usage: node ssr-check.mjs <url> [--css-only]");
  process.exit(2);
}
const CSS_ONLY = process.argv.includes("--css-only");

const html = await (await fetch(url)).text();

/**
 * The document as the gate's Chrome receives it: the header Chrome sends on a plain-HTTP origin,
 * and the bytes counted before anything decodes them. `fetch` above cannot say either, because it
 * decodes the body for you.
 */
const wire = await new Promise((resolve, reject) => {
  const get = url.startsWith("https:") ? httpsGet : httpGet;
  get(url, { headers: { "accept-encoding": "gzip, deflate" } }, (res) => {
    let bytes = 0;
    res.on("data", (chunk) => {
      bytes += chunk.length;
    });
    res.on("end", () => resolve({ encoding: res.headers["content-encoding"] ?? null, bytes }));
    res.on("error", reject);
  }).on("error", reject);
});

// Everything before </head>, and the body with <template> content removed — because template
// content is exactly what does NOT count as server-rendered.
const head = html.slice(0, html.indexOf("</head>"));
const body = html.slice(html.indexOf("<body")).replace(/<template[\s\S]*?<\/template>/g, "");

const indexability = [
  ["title in head", /<title[^>]*>[^<]+<\/title>/.test(head)],
  ["meta description in head", /name="description"[^>]*content="[^"]+"/.test(head)],
  ["canonical in head", /rel="canonical"/.test(head)],
];
const rows = [
  ["rows in the real body, not a template", (body.match(/class="board-row"/g) ?? []).length >= 10],
  ["an h1 in the real body", /<h1[^>]*>[^<]+<\/h1>/.test(body)],
];
const checks = [
  ...(CSS_ONLY ? [] : indexability),
  // The CSS pair, and they are deliberately TWO checks on the OUTCOME rather than one on either
  // shape.
  //
  // This line does not read `rel="stylesheet" OR <style>`, which passes identically whether the
  // server inlined the sheet or served a render-blocking `<link>` — that would leave the only
  // assertion about inlining as `check-css-inline.mjs`, and that one reads the size of a file on disk.
  // Size is the PRECONDITION. Between a small file and a fast first paint sits a rewrite in
  // `serve.mjs`, and when that rewrite silently stopped matching (a bundler is free to emit
  // `rel` before `href`) every page on the site went back to blocking on a CSS request with both
  // gates still green. That is the identical failure the dev-toolbar CSS caused, by another road.
  //
  // So: the critical CSS must be HERE, in the head, as bytes; and nothing may remain that the
  // browser has to fetch before it can paint.
  ["critical CSS inlined in head", /<style[^>]*>[^<]/.test(head)],
  ["no render-blocking stylesheet in head", renderBlockingStylesheets(head).length === 0],
  // The third outcome of the same server, on every page for the same reason: the inlined CSS is
  // about half of each document, and Lighthouse's mobile simulation prices the bytes that cross
  // the wire in slow-start steps. A server that stops encoding puts every page back on the raw
  // document with both CSS checks above still green — which is what develop looked like before
  // `html-encoding.mjs`: every page one step from failing and `/tags` past it.
  ["HTML encoded for a client that accepts gzip", wire.encoding === "gzip"],
  ...(CSS_ONLY ? [] : rows),
];

let failed = 0;
for (const [name, ok] of checks) {
  console.log(`${ok ? "  ok " : "FAIL "} ${name}`);
  if (!ok) failed++;
}

// A failure has to name the sheets, or the reader is left to diff two HTML documents by eye to
// find out which link survived.
const blocking = renderBlockingStylesheets(head);
if (blocking.length > 0) {
  console.log(`\nstill fetched before first paint: ${blocking.join(", ")}`);
}
const inlineBytes = [...head.matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].reduce(
  (n, m) => n + Buffer.byteLength(m[1], "utf8"),
  0,
);
console.log(
  `\nhtml: ${html.length} bytes, ${wire.bytes} on the wire (${wire.encoding ?? "identity"}); ` +
    `inline CSS in head: ${inlineBytes} bytes`,
);
process.exit(failed === 0 ? 0 : 1);
