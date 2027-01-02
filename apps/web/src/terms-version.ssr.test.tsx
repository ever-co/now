// SPDX-License-Identifier: Apache-2.0
/**
 * The Terms' words and their date move together (spec 038).
 *
 * A checkout records the Terms version a buyer accepted (`LEGAL_VERSIONS.tos`, stamped on the
 * checkout row and kept on the account), and `/tos` is dated with that value. So a change to the
 * Terms' text that leaves the date where it was is a buyer recorded as accepting words they were
 * never shown — even a one-word change with no change of meaning, which is what spec 038 made
 * ("Ever Now operates the marketplace" became "Ever Now runs the marketplace", and the date moved to
 * 2026-10-31 with it, as D115's edit moved it before).
 *
 * `e2e/legal.spec.ts` holds the page's date equal to what the API serves; it runs in CI against a
 * live stack. This file holds the two halves locally, from the source, and adds what neither of
 * them can: the TEXT. The rendered words of `/tos` are pinned, by digest, to the date they carry.
 * Change the words and this fails until the date moves in both places and the new digest is
 * pinned beside it — the digest is printed in the failure, so the fix is mechanical; the decision
 * to move the date is the point.
 */

import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { describe, expect, it } from "vitest";

import TosPage from "./routes/tos";

process.env.EVER_NOW_WEB_URL = "https://origin-under-test.example";

/**
 * Each dated text of the Terms that has shipped since this pin existed, by the date it carries:
 * the SHA-256 of `/tos`'s rendered words. Add a row when the words change; never edit one.
 */
const PINNED: Record<string, string> = {
  "2026-10-31": "464aa5ef8964613a3959412221ee4d354ac26a51c03d3f7a5e8cc09c0f2cc0f2",
  "2026-12-06": "99e0d8ccb94ec1d452bef19b11086f25a7e5b24c7e6b933b57773a61f1a0850f",
  "2026-12-13": "4403954135cc75120fe13554bf98c37feafeeca061df5070c8bc0a4571b5d2e9",
  "2027-01-01": "0f37ad45a1fdd2d10c92bbd02e0ef81b54567732a79931ec4651843f4507fe96",
  "2027-01-02": "111b0bdb3e22d50d8e0e073f33681a57cbc0f989869d6d90c49a8b2f5c4643ec",
  "2027-01-03": "5170ea6056b313b83b5af71ebf24a220c13b084a5373d92cdf3424e6010a9e6c",
};

/** `/tos` as the server renders it. */
function renderTos(): string {
  const event = {
    request: new Request("http://ever.test/tos"),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url="/tos">
          <Route path="/tos" component={TosPage} />
        </Router>
      </MetaProvider>
    )),
  );
}

/**
 * The Terms' words: tags out, entities decoded, whitespace collapsed — and the headings' "#"
 * permalinks dropped, which are the docs' shared chrome rather than words of the Terms.
 */
function wordsOf(html: string): string {
  return html
    .replace(/<a\b[^>]*\bclass="anchor"[^>]*>[\s\S]*?<\/a>/g, " ")
    .replace(/<[^>]*>/g, " ")
    .replace(/&nbsp;|&#0*160;/gi, " ")
    .replace(/&quot;/g, '"')
    .replace(/&#0*39;|&apos;/g, "'")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}

const digest = (text: string) => createHash("sha256").update(text, "utf8").digest("hex");

/** The version a checkout records, read from the constant the API serves. */
const RECORDED = /\btos: "(\d{4}-\d{2}-\d{2})"/.exec(
  readFileSync(path.resolve(__dirname, "../../../crates/checkout/src/lib.rs"), "utf8"),
)?.[1];

describe("the Terms' words and their date", () => {
  const html = renderTos();
  const words = wordsOf(html);
  const dated = /Version 1 \(draft\), (\d{4}-\d{2}-\d{2})/.exec(words)?.[1];

  it("dates the page with the version a checkout records", () => {
    expect(RECORDED).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(dated).toBe(RECORDED);
  });

  it("pins these words to that date", () => {
    expect(words.length).toBeGreaterThan(2_000);
    expect(
      PINNED[dated ?? ""],
      `the Terms' words changed (digest ${digest(words)}) with the date still ${dated}: move the ` +
        "date in tos.tsx and LEGAL_VERSIONS.tos together and pin the new digest under it",
    ).toBe(digest(words));
  });

  it("🔴 control: one word back, or the old date, fails the pin", () => {
    const reverted = words.replace(
      "Ever Now runs the marketplace",
      "Ever Now operates the marketplace",
    );
    expect(reverted).not.toBe(words);
    expect(digest(reverted)).not.toBe(PINNED[dated ?? ""]);
    expect(PINNED["2026-10-21"]).toBeUndefined();
  });
});
