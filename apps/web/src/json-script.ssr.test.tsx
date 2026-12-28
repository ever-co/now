// SPDX-License-Identifier: Apache-2.0
/**
 * Seller text cannot leave the profile page's JSON-LD block.
 *
 * The block is server-rendered from seller-controlled strings (bio, tagline, skills, track
 * record, link labels). These render the same JSX shape the page uses, through Solid's real
 * server renderer, and read the block back the way a browser's HTML parser would: up to the
 * first `</script`. The control renders plain `JSON.stringify` and shows the hazard is real —
 * if Solid ever starts escaping script children, the control fails and this file needs a look.
 */

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { renderToString } from "solid-js/web";
import { describe, expect, it } from "vitest";

import { jsonScriptText } from "./json-script";

const LS = String.fromCharCode(0x2028);
const PS = String.fromCharCode(0x2029);

const HOSTILE = {
  "@context": "https://schema.org",
  "@type": "Person",
  name: '</script><meta http-equiv=refresh content="0;url=//evil.example">',
  description: "<!--<script>",
  knowsAbout: ["</SCRIPT >", "a & b", `line${LS}separator${PS}`],
};

function page(body: string): string {
  return renderToString(() => (
    <main>
      <script type="application/ld+json">{body}</script>
      <p id="after">the rest of the page</p>
    </main>
  ));
}

/** What an HTML parser takes as the script's text: everything up to the first `</script`. */
function scriptText(html: string): string {
  const open = html.indexOf('type="application/ld+json">');
  expect(open).toBeGreaterThan(-1);
  const start = html.indexOf(">", open) + 1;
  const end = html.toLowerCase().indexOf("</script", start);
  return html.slice(start, end);
}

describe("jsonScriptText", () => {
  it("parses back to the same value and gives the parser nothing to end or open on", () => {
    const html = page(jsonScriptText(HOSTILE));
    const text = scriptText(html);
    expect(JSON.parse(text)).toEqual(HOSTILE);
    for (const raw of ["<", ">", "&", LS, PS]) expect(text).not.toContain(raw);
    expect(html).toContain('<p id="after">');
  });

  it("control: plain JSON.stringify ends the block early", () => {
    const text = scriptText(page(JSON.stringify(HOSTILE)));
    expect(() => JSON.parse(text)).toThrow();
  });

  it("every JSON-LD block in the app is written through it", () => {
    const src = join(dirname(fileURLToPath(import.meta.url)));
    const files: string[] = [];
    const walk = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const path = join(dir, entry.name);
        if (entry.isDirectory()) walk(path);
        else if (/\.(tsx|ts)$/.test(entry.name) && !/\.test\.tsx?$/.test(entry.name))
          files.push(path);
      }
    };
    walk(src);
    const blocks = files.flatMap((file) => {
      const text = readFileSync(file, "utf8");
      // biome-ignore lint/complexity/useRegexLiterals: a `<script` inside a regex literal parses as JSX in `.tsx`
      const block = new RegExp('<script type="application/ld\\+json"[^>]*>\\s*\\{([^}]*)\\}', "g");
      return [...text.matchAll(block)].map((match) => ({ file, body: match[1] ?? "" }));
    });
    expect(blocks.length).toBeGreaterThan(0);
    for (const block of blocks) expect(block.body, block.file).toMatch(/^jsonScriptText\(/);
  });
});
