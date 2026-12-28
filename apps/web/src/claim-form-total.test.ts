// SPDX-License-Identifier: Apache-2.0
/**
 * The claim form must state the number the seller's card is charged, not the number they type.
 *
 * # The defect
 *
 * The dashboard's Claim rank form said, verbatim: *"You pay the full amount you enter, now; it
 * adds to what you have already paid onto that board today, and today's total is your rank."* It
 * then named the $5 entry price and the $5 climb minimum and stopped. The buyer fee was not
 * mentioned and no total was computed as the seller typed.
 *
 * Measured: entering `8.00` produced `POST /v1/tags/engineering/claims →
 * {"amount_minor":800,"charged_minor":840}`. The seller was told they pay the full amount they
 * enter, and was charged 5% more. `/pricing` had it right all along — *"The $5 is the rank, and it
 * is not the card total: a claim is a purchase like any other, so the buyer's 5% is added on top
 * and a $5 claim charges $5.25"* — so the one surface that disagreed with the product was the
 * point of payment, which is the one that matters.
 *
 * # Why a source scan
 *
 * Same reasoning as `dashboard-copy.test.ts` and `wallet-panel.test.ts`: the panel is a
 * SolidStart route fed by server queries, the strings under test are static literals in the file,
 * and standing up the route here would test the harness. The ARITHMETIC is not tested here at all
 * — it lives in `money-input.test.ts`, pinned to `AuctionPolicy::charged_for` by
 * `crates/plugins/auction/tests/engine.rs`.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

const SOURCE = readFileSync(join(import.meta.dirname, "routes", "dashboard", "index.tsx"), "utf8");

/** The `TagsPanel` function's body — the panel that owns both claim forms. */
function tagsPanel(): string {
  const start = SOURCE.indexOf("function TagsPanel(");
  expect(start, "TagsPanel was renamed — this file is scanning nothing").toBeGreaterThan(-1);
  const end = SOURCE.indexOf("\nfunction ", start + 1);
  return SOURCE.slice(start, end === -1 ? SOURCE.length : end);
}

describe("the extractor", () => {
  it("finds the tags panel and not the whole file", () => {
    const panel = tagsPanel();
    expect(panel).toContain("<h3>Claim rank</h3>");
    expect(panel).not.toContain("<h2>Wallet</h2>");
    expect(panel.length).toBeLessThan(SOURCE.length);
  });
});

// Comments may quote the forbidden sentence, and that is not a violation of the rule.
//
// A comment beside the paragraph can quote the wording the paragraph must not use, in order to
// explain it — `dashboard-copy.test.ts` makes the same distinction for the same reason. A scan
// that did not strip comments would convict that explanation of being the defect.
//
// Both comment shapes are stripped: the block form, which covers plain block comments in the
// function body and the JSX-brace-wrapped ones in the markup, and whole-line comments.
const BLOCK_COMMENT = /\/\*[\s\S]*?\*\//g;
const LINE_COMMENT = /^\s*\/\/.*$/gm;

function withoutComments(source: string): string {
  return source.replace(BLOCK_COMMENT, " ").replace(LINE_COMMENT, " ");
}

describe("the stripper", () => {
  it("removes comments and keeps rendered copy", () => {
    // Both controls matter: a stripper that ate everything would make every assertion below pass
    // by finding nothing, and one that ate nothing would fail the first of them.
    const sample =
      "/* quoting: You pay the full amount */ <p>The amount you enter is your rank</p>";
    expect(withoutComments(sample)).not.toContain("You pay the full amount");
    expect(withoutComments(sample)).toContain("The amount you enter is your rank");
  });
});

describe("the claim form's total", () => {
  it("no longer tells the seller the amount they enter is the whole charge", () => {
    const flat = withoutComments(tagsPanel()).replace(/\s+/g, " ");
    // A sentence that would be false against the API the form posts to.
    expect(flat).not.toContain("You pay the full amount you enter, now");
    // The control: the rank paragraph IS in what the stripper left behind, so this absence is
    // about the sentence and not about the scan having missed the paragraph.
    expect(flat).toContain("The amount you enter is your rank");
  });

  it("says rank carries no fee, in the panel that takes the money", () => {
    const flat = withoutComments(tagsPanel()).replace(/\s+/g, " ");
    // D115: a $5 rank costs $5, so the panel says the entered amount is the charge.
    expect(flat).toContain("Rank carries no fee");
    // And that the entered amount is the RANK — the rule the board is sorted by.
    expect(flat).toContain("The amount you enter is your rank");
  });

  it("computes the charge from the server's rate, never from a literal", () => {
    const panel = tagsPanel();
    // The rate comes off `RankPolicyView.buyer_fee_bps`, like the two minima beside it come off
    // their own fields: a percentage copied into a client is a percentage that will one day be
    // two numbers (D90 §2's reasoning, applied to the rate).
    expect(panel).toContain("props.policy.buyer_fee_bps");
    // The rounding is the shared helper's, which is pinned to the engine's `charged_for`.
    expect(panel).toContain("chargedMinor(");
    // Nothing may hard-code the rate as a string in the rendered copy.
    expect(panel).not.toMatch(/>\s*5% buyer fee/);
  });

  it("shows the total on BOTH lanes, because the decision is made in the same box", () => {
    const panel = tagsPanel();
    // Element mode hands the values to `/claim`; direct mode charges here. A total that appeared
    // on only one of them would be the same inconsistency the auction lane had with its own idle
    // lane — one product, two answers to when you learn the number.
    expect(panel).toContain("<Show when={target()?.element}>{chargePreview()}</Show>");
    expect(panel).toContain("<Show when={!target()?.element}>{chargePreview()}</Show>");
    // Both amount boxes feed the same signal, so neither can be the one that does not update.
    expect(panel.match(/onInput=\{\(event\) => setTypedAmount\(/g)?.length).toBe(2);
  });

  it("renders no total at all when the payload carries no rate", () => {
    const panel = tagsPanel();
    // A figure that is not the one the API will charge is worse on this form than no figure.
    // `previewMinor` returns null on a missing rate and the preview falls back to a sentence that
    // promises nothing. Zero IS a rate since D115: the total is then the amount alone.
    expect(panel).toContain('if (typeof bps !== "number" || bps < 0) return null;');
    expect(panel).toContain("data-claim-charge-idle");
  });
});
