import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { pathToFileURL } from "node:url";

const REPO = path.resolve(import.meta.dirname, "../..");
const CHECKER = path.join(REPO, "tools/check-feature024-d89.mjs");
const FIXTURES = path.join(REPO, "tests/fixtures/feature024-d89");

function check(root, extraArguments = []) {
  const run = spawnSync(process.execPath, [CHECKER, "--root", root, "--json", ...extraArguments], {
    cwd: REPO,
    encoding: "utf8",
  });
  return { code: run.status, out: run.stdout, err: run.stderr };
}

function reportFor(root) {
  const run = check(root);
  assert.doesNotThrow(
    () => JSON.parse(run.out),
    `checker must emit a JSON report, got:\n${run.out}${run.err}`,
  );
  return { ...run, report: JSON.parse(run.out) };
}

test("rejects a known-bad mutation in every D89 inventory", () => {
  const { code, report, err } = reportFor(path.join(FIXTURES, "known-bad"));
  assert.equal(code, 1, `known-bad mutation unexpectedly passed:\n${err}`);

  const inventories = new Set(report.violations.flatMap((violation) => violation.inventories));
  assert.deepEqual([...inventories].sort(), [
    "mcp",
    "openapi",
    "runtime",
    "schema",
    "sdk",
    "source",
  ]);
  assert.deepEqual([...new Set(report.violations.map((violation) => violation.rule))].sort(), [
    "metered-settlement",
    "partial-use-refund",
    "pricing-mode",
    "redemption-status",
    "remaining-meter-state",
  ]);
});

test("allows only scoped North-Star/history references and valid refund vocabulary", () => {
  const { code, report, err } = reportFor(path.join(FIXTURES, "known-good"));
  assert.equal(code, 0, `known-good control was rejected:\n${err}`);
  assert.equal(report.violations.length, 0);
  assert.deepEqual(report.allowlistedReferences.map((entry) => entry.file).sort(), [
    "docs/history/d89.md",
    "product/research/north-star.md",
  ]);
  assert.ok(report.inventories.source.files >= 2);
});

test("the current product inventories contain no forbidden MVP metered-settlement shape", () => {
  const { code, report, err } = reportFor(REPO);
  assert.equal(code, 0, `current tree violates D89:\n${err}`);
  assert.equal(report.violations.length, 0);
  assert.ok(report.inventories.source.files > 0);
  assert.ok(report.inventories.schema.files > 0);
  assert.ok(report.inventories.openapi.files > 0);
  assert.ok(report.inventories.sdk.files > 0);
  assert.ok(report.inventories.runtime.files > 0);
  for (const inventory of Object.values(report.inventories)) {
    assert.match(inventory.digest, /^sha256:[a-f0-9]{64}$/);
    assert.equal(inventory.fileList.length, inventory.files);
  }
});

test("the minutes of a pool are counted where D123 has them, and forbidden everywhere else", () => {
  const surface = "crates/plugins/auction/src/pool/read.rs";
  const words = (times) => `"remaining_minutes": 60,\n`.repeat(times);
  const verdict = (file, source) => {
    const root = mkdtempSync(path.join(tmpdir(), "d89-"));
    try {
      mkdirSync(path.join(root, path.dirname(file)), { recursive: true });
      writeFileSync(path.join(root, file), source);
      return reportFor(root);
    } finally {
      rmSync(root, { recursive: true, force: true });
    }
  };

  const counted = verdict(surface, words(2));
  assert.equal(counted.code, 0, counted.err);
  assert.deepEqual(counted.report.exemptions, [
    { file: surface, rule: "remaining-meter-state", count: 2, ruling: "D123" },
  ]);
  for (const times of [0, 1, 3]) {
    assert.equal(verdict(surface, words(times)).code, 1, `${times} uses passed`);
  }
  assert.equal(verdict("crates/plugins/auction/src/service.rs", words(2)).code, 1);
  const otherRule = verdict(surface, `${words(2)}struct PricingMode;\n`);
  assert.deepEqual(
    otherRule.report.violations.map((violation) => violation.rule),
    ["pricing-mode"],
  );
});

test("whole-block evidence charges the captured winning bid once and refunds no unused time", async () => {
  const { validateBlockSaleEvidence } = await import(pathToFileURL(CHECKER));
  const evidence = JSON.parse(
    readFileSync(
      path.join(
        REPO,
        "specs/024-embeds-market-data-portable-surfaces/contracts/examples/feature024-evidence.valid.json",
      ),
      "utf8",
    ),
  );

  assert.deepEqual(validateBlockSaleEvidence(evidence.d89BlockSale), []);

  const recomputed = structuredClone(evidence.d89BlockSale);
  recomputed.chargedMinor -= 1;
  assert.deepEqual(
    validateBlockSaleEvidence(recomputed).map((failure) => failure.code),
    ["captured-bid-mismatch"],
  );

  const partialRefund = structuredClone(evidence.d89BlockSale);
  partialRefund.unusedTimeRefundMinor = 1;
  assert.deepEqual(
    validateBlockSaleEvidence(partialRefund).map((failure) => failure.code),
    ["unused-time-refund"],
  );
});

test("the CLI accepts exact block-sale evidence and rejects an incomplete release record", () => {
  const goodEvidence = path.join(
    REPO,
    "specs/024-embeds-market-data-portable-surfaces/contracts/examples/feature024-evidence.valid.json",
  );
  const badEvidence = path.join(
    REPO,
    "specs/024-embeds-market-data-portable-surfaces/contracts/examples/feature024-evidence.invalid.json",
  );
  const fixtureRoot = path.join(FIXTURES, "known-good");

  const good = check(fixtureRoot, ["--evidence", goodEvidence]);
  assert.equal(good.code, 0, good.err);

  const bad = check(fixtureRoot, ["--evidence", badEvidence]);
  assert.equal(bad.code, 1, "incomplete D89 release evidence unexpectedly passed");
  const report = JSON.parse(bad.out);
  assert.deepEqual(
    report.blockSaleEvidence.failures.map((failure) => failure.code),
    ["missing-block-sale-evidence"],
  );
});
