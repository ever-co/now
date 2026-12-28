// SPDX-License-Identifier: Apache-2.0
/**
 * **A published address has to survive the edge, not just the renderer.**
 *
 * Cloudflare's Email Address Obfuscation rewrites a contact address on now.ever.co in flight,
 * into a `/cdn-cgi/l/email-protection` link that **answers 404** and the literal words
 * "[email protected]". The address comes back only if `email-decode.min.js` runs.
 *
 * Without the opt-out, `/security`, `/aup` and `/refunds` carry `class="__cf_email__"` and **zero
 * plain addresses** on every hosted environment. This product ships pages that are
 * complete without JavaScript on purpose (018 FR-079) and is explicitly built for agent readers
 * (D62), so "it works once a script runs" is not the bar — and `/security` is the page whose whole
 * job is telling somebody how to report a security problem.
 *
 * ## What this file can and cannot hold
 *
 * It cannot reproduce the edge: nothing in this repository can, and the bytes the renderer emits
 * are correct either way. What it holds is the MECHANISM — Cloudflare's own documented
 * `<!--email_off-->` opt-out, present in the bytes that leave this process, which is the one thing
 * a future edit could silently remove. The outcome is held by probing the live sites after deploy
 * (`tools/audit-live.sh`), where each address has to be in the HTML as plain text.
 *
 * SSR project, because this renders a component to a string — which IS the question here: what is
 * in the bytes.
 */

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { renderToString } from "solid-js/web";
import { describe, expect, it } from "vitest";

import { ContactAddress } from "./contact-address";

/** The component's markup, as the server sends it. */
function html(address: string, label?: string): string {
  return renderToString(() =>
    label === undefined ? (
      <ContactAddress address={address} />
    ) : (
      <ContactAddress address={address} label={label} />
    ),
  );
}

describe("a published contact address", () => {
  it("carries the edge's opt-out markers around the link", () => {
    const out = html("security@ever.co");
    // The control first: the link really is there, so the markers below are wrapping something.
    expect(out).toContain('href="mailto:security@ever.co"');
    // The mechanism. Cloudflare rewrites what it finds BETWEEN these, and nothing between them.
    expect(out).toContain("<!--email_off-->");
    expect(out).toContain("<!--email_on-->");
    expect(out.indexOf("<!--email_off-->")).toBeLessThan(out.indexOf("mailto:"));
    expect(out.indexOf("<!--email_on-->")).toBeGreaterThan(out.indexOf("mailto:"));
  });

  it("puts the address in the bytes, which is the whole point", () => {
    // What a reader without JavaScript sees, what a crawler indexes, and what an agent reads. The
    // edge's version of this page said "[email protected]" instead.
    expect(html("security@ever.co")).toContain(">security@ever.co<");
  });

  it("escapes an address it did not write itself", () => {
    // Every published address is a constant — except the dashboard's contact exchange, which
    // renders a BUYER's address to their seller. That is the one place an injection would land in
    // a page somebody trusts, so the escape is not theoretical.
    const out = html(`a"><script>alert(1)</script>@example.test`);
    expect(out).not.toContain("<script>");
    expect(out).toContain("&lt;script&gt;");
  });

  it("shows a different label when the caller gives one, and the address when it does not", () => {
    expect(html("support@ever.co")).toContain(">support@ever.co<");
    expect(html("support@ever.co", "write to us")).toContain(">write to us<");
    // And the href is still the address, so a label never changes where the mail goes.
    expect(html("support@ever.co", "write to us")).toContain('href="mailto:support@ever.co"');
  });
});

/**
 * **And no route writes a bare `mailto:` to an address again.**
 *
 * The component only helps the pages that use it. This is the absence that keeps it from being
 * quietly bypassed by the next contact address somebody adds — the failure mode is silent by
 * construction, because the bytes this repository emits are correct either way and only the live
 * site is wrong.
 *
 * `mailto:` with NO address is deliberately allowed: `share-panel.tsx` opens the reader's own mail
 * client with a subject and body and names no recipient, so there is nothing for an edge to
 * rewrite.
 */
describe("the repository", () => {
  it("routes every published address through the component", () => {
    const here = dirname(fileURLToPath(import.meta.url));
    const offenders: string[] = [];
    const walk = (dir: string) => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) {
          walk(full);
          continue;
        }
        if (!/\.tsx?$/.test(entry.name) || entry.name.includes(".test.")) continue;
        if (full.endsWith("contact-address.tsx")) continue;
        const source = readFileSync(full, "utf8");
        // `mailto:` followed by anything other than `?` (a share intent) or `$`/`{` (a template
        // that this gate cannot read) is an address written straight into an href.
        for (const match of source.matchAll(/mailto:([^"`?}\s]*)/g)) {
          if (match[1]) offenders.push(`${full.slice(here.length + 1)}: mailto:${match[1]}`);
        }
      }
    };
    walk(here);
    // The control: the walk really did read the tree. Without it an empty `offenders` would mean
    // "found no files" just as happily as "found no offenders".
    expect(readdirSync(here).length).toBeGreaterThan(10);
    expect(offenders, "write these through <ContactAddress> so the edge leaves them alone").toEqual(
      [],
    );
  });
});
