#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { createHash } from "node:crypto";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

/**
 * Enforces D89 at the executable boundary: MVP sells and charges one whole block.
 *
 * D123 amends D89 for minute pools (Feature 039): the buyer still pays for all the hours at once, the
 * seller is paid part by part, and both can read how many minutes are left. A trial given in hours
 * (Feature 040, D124) is such a pool, whose fee never depends on them. The files that say so are
 * listed in `POOL_SURFACES`, each with how often it uses the words below. Everywhere else they stay
 * forbidden, and a listed file fails too when its count changes: whoever adds one reads this first.
 *
 * This is deliberately a shape check, not a broad vocabulary ban. Ledger debit/credit polarity,
 * total refunds, referral credit and API rate limits are valid concepts. Superseded proposals may
 * remain in explicitly historical/North-Star documents, but active source, persistence schemas,
 * OpenAPI, MCP, SDK and runtime surfaces may not expose metered settlement state.
 */
const INVENTORY_NAMES = ["source", "schema", "openapi", "mcp", "sdk", "runtime"];
const CODE_EXTENSIONS = new Set([".rs", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"]);
const TEXT_EXTENSIONS = new Set([
  ...CODE_EXTENSIONS,
  ".sql",
  ".json",
  ".yaml",
  ".yml",
  ".toml",
  ".proto",
  ".graphql",
  ".gql",
]);
const SKIP_DIRECTORIES = new Set([".git", ".cache", "node_modules", "target", "dist", "coverage"]);

const FORBIDDEN = [
  {
    rule: "pricing-mode",
    expression: /\b(?:pricing[_-]?mode|pricingMode|PricingMode)\b/i,
  },
  {
    rule: "redemption-status",
    expression:
      /\b(?:get[_-]?redemption[_-]?status|getRedemptionStatus|redemption[_-]?status|RedemptionStatus)\b|\/[^\s"']*redemption[-_/]status\b/i,
  },
  {
    rule: "metered-settlement",
    expression:
      /\b(?:meter(?:ed|ing)?[_-]+(?:settlement|redemption|drawdown)|(?:settlement|redemption)[_-]+meter|Metered(?:Settlement|Redemption|Drawdown))\b/i,
  },
  {
    rule: "remaining-meter-state",
    expression:
      /\b(?:remaining|consumed|used)[_-]?(?:minutes?|seconds?|nanos?|nanoseconds?|balance|cap|drawdown|amount)(?:_minor)?\b|\b(?:remaining|consumed|used)(?:Minutes?|Seconds?|Nanos?|Nanoseconds?|Balance|Cap|Drawdown|Amount)(?:Minor)?\b/i,
  },
  {
    rule: "partial-use-refund",
    expression:
      /\b(?:partial[_-]?(?:use|time)[_-]?refund|(?:consumed|used|unused)[_\s-]?(?:minutes?|time|duration)[^\r\n]{0,48}refund)\b/i,
  },
];

const POOL_SURFACES = {
  ruling: "D123",
  files: {
    "apps/web/src/pools/hours.ts": { "remaining-meter-state": 11 },
    "apps/web/src/trials/application.ts": { "remaining-meter-state": 4 },
    "crates/plugins/auction/src/pool/read.rs": { "remaining-meter-state": 2 },
  },
};

const ALLOWLISTED_REFERENCE_PATHS = [
  /^product\/(?:research|decisions)\//,
  /^docs\/history\//,
  /^specs\/024-embeds-market-data-portable-surfaces\/(?!contracts\/)/,
];

function slash(value) {
  return value.split(path.sep).join("/");
}

function sha256(value) {
  return createHash("sha256").update(value).digest("hex");
}

function walk(root, current = root, files = []) {
  for (const entry of readdirSync(current, { withFileTypes: true })) {
    if (entry.isDirectory() && SKIP_DIRECTORIES.has(entry.name)) continue;
    const absolute = path.join(current, entry.name);
    if (entry.isDirectory()) walk(root, absolute, files);
    else if (entry.isFile()) files.push(absolute);
  }
  return files;
}

function isAllowlistedReference(relative) {
  return ALLOWLISTED_REFERENCE_PATHS.some((expression) => expression.test(relative));
}

function inventoriesFor(relative) {
  const extension = path.extname(relative).toLowerCase();
  const basename = path.basename(relative).toLowerCase();
  const parts = relative.toLowerCase().split("/");
  const inventories = [];
  const isProductCode = ["crates", "apps", "packages"].includes(parts[0]);

  const isTestCode =
    parts.includes("tests") ||
    parts.includes("test") ||
    /(?:^|\.)test\.[^.]+$|(?:^|\.)spec\.[^.]+$/.test(basename);
  if (isProductCode && CODE_EXTENSIONS.has(extension) && !isTestCode) inventories.push("source");
  if (extension === ".sql" || parts.includes("migrations") || basename.endsWith(".schema.json")) {
    inventories.push("schema");
  }
  if (/^openapi(?:\.[^.]+)*\.(?:json|ya?ml)$/.test(basename)) inventories.push("openapi");
  if (parts.some((part) => part === "mcp" || part.startsWith("mcp-"))) inventories.push("mcp");
  if (parts.some((part) => part === "sdk" || part.endsWith("-sdk"))) inventories.push("sdk");
  if (
    !isTestCode &&
    (parts[0] === "apps" || parts.some((part) => part === "runtime" || part.endsWith("-runtime")))
  ) {
    inventories.push("runtime");
  }
  return [...new Set(inventories)];
}

function occurrences(source, expression) {
  return [...source.matchAll(new RegExp(expression.source, `${expression.flags}g`))].length;
}

function excerpt(source, index, length) {
  const start = Math.max(0, source.lastIndexOf("\n", index) + 1);
  const lineEnd = source.indexOf("\n", index + length);
  const end = lineEnd === -1 ? source.length : lineEnd;
  return source.slice(start, end).trim().slice(0, 220);
}

export function scanD89(root) {
  const absoluteRoot = path.resolve(root);
  if (!existsSync(absoluteRoot)) throw new Error(`scan root does not exist: ${absoluteRoot}`);

  const repositoryRoot = existsSync(path.join(absoluteRoot, "Cargo.toml"));
  const inventories = Object.fromEntries(
    INVENTORY_NAMES.map((name) => [name, { files: 0, matches: 0, digest: "", fileList: [] }]),
  );
  const violations = [];
  const allowlistedReferences = [];
  const exemptions = [];

  for (const file of walk(absoluteRoot)) {
    const relative = slash(path.relative(absoluteRoot, file));
    if (repositoryRoot && relative.startsWith("tests/fixtures/feature024-d89/")) continue;
    const extension = path.extname(relative).toLowerCase();
    if (!TEXT_EXTENSIONS.has(extension) && extension !== ".md") continue;

    const source = readFileSync(file, "utf8");
    if (source.includes("\0")) continue;
    const matchedRules = FORBIDDEN.filter(({ expression }) => expression.test(source));

    if (isAllowlistedReference(relative)) {
      if (matchedRules.length > 0) {
        allowlistedReferences.push({
          file: relative,
          scope: relative.startsWith("specs/024-")
            ? "accepted-decision-spec"
            : "history-or-north-star",
          rules: matchedRules.map(({ rule }) => rule),
        });
      }
      continue;
    }

    const fileInventories = inventoriesFor(relative);
    if (fileInventories.length === 0) continue;
    const allowed = POOL_SURFACES.files[relative] ?? {};
    for (const [rule, expected] of Object.entries(allowed)) {
      const { expression } = FORBIDDEN.find((entry) => entry.rule === rule);
      const found = occurrences(source, expression);
      if (found === expected) {
        exemptions.push({ file: relative, rule, count: found, ruling: POOL_SURFACES.ruling });
        continue;
      }
      violations.push({
        file: relative,
        inventories: fileInventories,
        rule,
        excerpt: `${found} uses, where ${POOL_SURFACES.ruling} has ${expected} counted`,
      });
    }
    const fileDigest = `sha256:${sha256(source)}`;
    for (const inventory of fileInventories) {
      inventories[inventory].files += 1;
      inventories[inventory].fileList.push({ path: relative, digest: fileDigest });
    }

    for (const { rule, expression } of matchedRules) {
      if (rule in allowed) continue;
      const match = expression.exec(source);
      for (const inventory of fileInventories) inventories[inventory].matches += 1;
      violations.push({
        file: relative,
        inventories: fileInventories,
        rule,
        excerpt: excerpt(source, match?.index ?? 0, match?.[0].length ?? 0),
      });
    }
  }

  for (const inventory of Object.values(inventories)) {
    inventory.fileList.sort((left, right) => left.path.localeCompare(right.path));
    inventory.digest = `sha256:${sha256(JSON.stringify(inventory.fileList))}`;
  }

  return {
    decision: "D89",
    root: slash(path.relative(process.cwd(), absoluteRoot)) || ".",
    passed: violations.length === 0,
    inventories,
    violations,
    exemptions,
    allowlistedReferences,
  };
}

export function validateBlockSaleEvidence(record) {
  const failures = [];
  if (!record || typeof record !== "object") {
    return [{ code: "missing-block-sale-evidence", message: "d89BlockSale is required" }];
  }
  if (record.saleUnit !== "whole_block") {
    failures.push({ code: "sale-unit", message: "saleUnit must be whole_block" });
  }
  if (!Number.isSafeInteger(record.capturedWinningBidMinor) || record.capturedWinningBidMinor < 0) {
    failures.push({
      code: "captured-bid",
      message: "capturedWinningBidMinor must be a non-negative safe integer",
    });
  }
  if (!Number.isSafeInteger(record.chargedMinor) || record.chargedMinor < 0) {
    failures.push({ code: "charged-amount", message: "chargedMinor must be non-negative" });
  } else if (record.chargedMinor !== record.capturedWinningBidMinor) {
    failures.push({
      code: "captured-bid-mismatch",
      message: "chargedMinor must exactly equal capturedWinningBidMinor",
    });
  }
  if (record.unusedTimeRefundMinor !== 0) {
    failures.push({
      code: "unused-time-refund",
      message: "unusedTimeRefundMinor must be exactly zero",
    });
  }
  if (record.calculationSource !== "captured_winning_bid_once") {
    failures.push({
      code: "calculation-source",
      message: "calculationSource must be captured_winning_bid_once",
    });
  }
  if (record.ordinaryTotalRefundControlsPassed !== true) {
    failures.push({
      code: "total-refund-controls",
      message: "losing-bid and post-slot-refusal total-refund controls must pass",
    });
  }
  if (!/^sha256:[a-f0-9]{64}$/.test(record.receiptArtifactDigest ?? "")) {
    failures.push({
      code: "receipt-artifact",
      message: "receiptArtifactDigest must bind the exact receipt evidence",
    });
  }
  return failures;
}

function argumentValue(name) {
  const index = process.argv.indexOf(name);
  return index === -1 ? undefined : process.argv[index + 1];
}

function main() {
  const root = argumentValue("--root") ?? process.cwd();
  const evidencePath = argumentValue("--evidence");
  const json = process.argv.includes("--json");
  let report;
  try {
    report = scanD89(root);
  } catch (error) {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 2;
    return;
  }

  if (evidencePath) {
    const absoluteEvidencePath = path.resolve(evidencePath);
    try {
      const source = readFileSync(absoluteEvidencePath, "utf8");
      const evidence = JSON.parse(source);
      const failures = validateBlockSaleEvidence(evidence.d89BlockSale);
      report.blockSaleEvidence = {
        path: slash(path.relative(process.cwd(), absoluteEvidencePath)),
        digest: `sha256:${sha256(source)}`,
        failures,
      };
      if (failures.length > 0) report.passed = false;
    } catch (error) {
      report.blockSaleEvidence = {
        path: slash(path.relative(process.cwd(), absoluteEvidencePath)),
        digest: null,
        failures: [
          {
            code: "unreadable-block-sale-evidence",
            message: error instanceof Error ? error.message : String(error),
          },
        ],
      };
      report.passed = false;
    }
  }

  if (json) {
    process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
  } else if (report.passed) {
    const counts = INVENTORY_NAMES.map((name) => `${name}=${report.inventories[name].files}`).join(
      ", ",
    );
    console.log(`D89 absence gate passed (${counts})`);
    console.log(`Scoped history/North-Star references: ${report.allowlistedReferences.length}`);
    for (const { file, rule, count, ruling } of report.exemptions) {
      console.log(`Counted under ${ruling}: ${count} of ${rule} in ${file}`);
    }
  } else {
    console.error("D89 gate failed.\n");
    for (const violation of report.violations) {
      console.error(
        `  ${violation.file} [${violation.inventories.join(", ")}] ${violation.rule}\n` +
          `    ${violation.excerpt}\n`,
      );
    }
    for (const failure of report.blockSaleEvidence?.failures ?? []) {
      console.error(`  evidence ${failure.code}\n    ${failure.message}\n`);
    }
  }

  if (!report.passed) process.exitCode = 1;
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url)
  main();
