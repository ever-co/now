// SPDX-License-Identifier: Apache-2.0
/**
 * The wallet panel must know that a refusal freezes money, and must say so.
 *
 * # The defect it guards against
 *
 * When a buyer refuses a settled sale, three surfaces describe the same money. The buyer's
 * Purchases panel: *"Refused — You told us the time was not given. The seller is not paid while
 * this is open"*. The seller's Sales row: *"Refused — … This sale is not paid out while that is
 * open"* — and that row sends the seller to the wallet for the payable date. A wallet that read
 * the ledger alone would say *"Earned (lifetime) $58.50 · Held $58.50 — becomes payable 72 hours
 * after it settles"*, and *"Earned less paid out leaves $58.50 still owed to you"*.
 *
 * Two parties, opposite facts, the same $58.50, at the same moment — and not by accident: every
 * ledger figure is derived from `ledger_posting`, and a refusal deliberately moves no money
 * (`crates/api/src/slots.rs`: "No money moves here, ever"). So the wallet also reads
 * `frozen_minor`, composed by the API from the auction plugin's disputed, settled sales, and this
 * file guards the half of that which lives in copy.
 *
 * # Why a source scan
 *
 * The panel is a SolidStart route fed by server queries; standing one up here would test the
 * harness rather than the sentence. The strings are static literals in the file, so the file is
 * the honest thing to read — the same reasoning `dashboard-copy.test.ts` gives, and the extractor
 * below carries its own control so a scan that found nothing cannot pass as a scan that found
 * everything.
 *
 * The NUMBERS are proved on the Rust side, against real Postgres and the real ledger:
 * `crates/plugins/wallet/tests/wallet.rs`.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

const SOURCE = readFileSync(join(import.meta.dirname, "routes", "dashboard", "index.tsx"), "utf8");

/**
 * The `WalletPanel` function's body, from its declaration to the next top-level `function`.
 *
 * Scoped rather than scanned whole because the words "frozen" and "refusal" appear legitimately
 * in the Sales and Purchases panels — a repo-wide match would pass on those and prove nothing
 * about the panel under test.
 */
function walletPanel(): string {
  const start = SOURCE.indexOf("function WalletPanel()");
  expect(start, "WalletPanel was renamed — this whole file is scanning nothing").toBeGreaterThan(
    -1,
  );
  const end = SOURCE.indexOf("\nfunction ", start + 1);
  return SOURCE.slice(start, end === -1 ? SOURCE.length : end);
}

describe("the extractor", () => {
  it("finds a panel, not the whole file", () => {
    const panel = walletPanel();
    // A control at both ends: it must contain the panel's own heading and must NOT contain a
    // neighbouring panel's. An extractor that returned the file would satisfy every assertion
    // below for the wrong reason.
    expect(panel).toContain("<h2>Wallet</h2>");
    expect(panel).not.toContain("<h2>Sell your time</h2>");
    expect(panel.length).toBeLessThan(SOURCE.length);
  });
});

describe("the wallet panel and an open refusal", () => {
  it("renders the frozen figure from the wire, never from a computation of its own", () => {
    const panel = walletPanel();
    expect(panel).toContain("data-wallet-frozen");
    expect(panel).toContain("wallet().frozen_minor");
    // The count too: the copy says "one sale" or "three sales", and inventing that number from
    // the amount would be a page doing arithmetic about somebody's disputes.
    expect(panel).toContain("wallet().frozen_slots");
  });

  it("keeps the freeze out of the Held line, because they resolve differently", () => {
    const panel = walletPanel();
    const held = panel.slice(panel.indexOf("<dt>Held</dt>"));
    const heldLine = held.slice(0, held.indexOf("</div>"));
    // `guardText` answers "payable in N hours". A refusal has no such answer — it is resolved by
    // a decision — so the two must not share a line or a sentence.
    expect(heldLine).toContain("guardText");
    expect(heldLine).not.toContain("frozen");
  });

  it("never says the balance splits in two while three figures are on screen", () => {
    const panel = walletPanel();
    const reconciliation = panel.slice(panel.indexOf("data-wallet-reconciliation"));
    const sentence = reconciliation.slice(0, reconciliation.indexOf("</p>"));

    // "That splits in two" is still correct — and only when nothing is frozen, which is what the
    // fallback branch means. If it ever escapes the fallback, a seller with a refusal open reads a
    // panel that does not add up in front of them.
    const fallbackAt = sentence.indexOf("fallback=");
    expect(fallbackAt, "the reconciliation lost its two-branch shape").toBeGreaterThan(-1);
    const splitsAt = sentence.indexOf("splits in two");
    expect(splitsAt, "the two-figure sentence went missing entirely").toBeGreaterThan(-1);
    expect(
      splitsAt,
      "'splits in two' must live in the fallback — the branch where frozen is zero",
    ).toBeGreaterThan(fallbackAt);

    // And the branch that IS shown when money is frozen must name it, in money, beside the
    // balance it is part of. Matched against a whitespace-collapsed copy: the formatter wraps
    // JSX text wherever the line runs long, so a sentence assertion keyed on the raw source
    // would break on a reflow that changed nothing a reader can see.
    const flat = sentence.replace(/\s+/g, " ");
    expect(sentence).toContain("wallet().frozen_minor > 0");
    expect(flat).toContain("is frozen while a buyer's refusal is open");
    expect(flat).toContain("it is not available");
  });

  it("promises no date for money nobody can put a date on", () => {
    const panel = walletPanel();
    const frozen = panel.slice(panel.indexOf("data-wallet-frozen"));
    const line = frozen.slice(0, frozen.indexOf("</div>"));
    // `guardText` prints "becomes payable N hours after it settles". Attaching it to a freeze
    // would be the panel inventing a resolution date for a dispute nobody has decided.
    expect(line).not.toContain("guardText");
    expect(line).toContain("frozenText");
  });
});
