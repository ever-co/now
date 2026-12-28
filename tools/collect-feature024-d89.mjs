#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { scanD89 } from "./check-feature024-d89.mjs";

/** Collects the real D89 absence lane and records it in the Feature 024 run manifest. */
const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const DEFAULT_MANIFEST = path.join(
  REPO,
  "specs/024-embeds-market-data-portable-surfaces/contracts/feature024-lanes.manifest.json",
);
const DEFAULT_ARTIFACT_DIR = path.join(REPO, "test-results/feature024");
const INVENTORIES = ["mcp", "openapi", "runtime", "schema", "sdk", "source"];

function digest(source) {
  return `sha256:${createHash("sha256").update(source).digest("hex")}`;
}

function json(value) {
  return `${JSON.stringify(value, null, 2)}\n`;
}

function argument(name, fallback) {
  const index = process.argv.indexOf(name);
  return index === -1 ? fallback : process.argv[index + 1];
}

function git(...arguments_) {
  return execFileSync("git", arguments_, { cwd: REPO, encoding: "utf8" }).trim();
}

function sameMembers(actual, expected) {
  return (
    actual.length === expected.length &&
    [...actual].sort().every((value, index) => value === [...expected].sort()[index])
  );
}

function main() {
  const artifactDir = path.resolve(argument("--artifact-dir", DEFAULT_ARTIFACT_DIR));
  const manifestPath = path.resolve(argument("--manifest", DEFAULT_MANIFEST));
  const checkoutSha = git("rev-parse", "HEAD");
  const requestedSha = argument("--git-sha", checkoutSha);
  if (requestedSha !== checkoutSha) {
    console.error(`requested SHA ${requestedSha} does not match checkout HEAD ${checkoutSha}`);
    process.exitCode = 1;
    return;
  }

  const dirty = git("status", "--porcelain", "--untracked-files=no");
  if (dirty) {
    console.error("Feature 024 evidence requires a clean tracked tree at the recorded SHA");
    process.exitCode = 1;
    return;
  }

  const manifestSource = readFileSync(manifestPath, "utf8");
  const manifest = JSON.parse(manifestSource);
  if (manifest.feature !== "024" || manifest.expectedLaneCount !== 11) {
    console.error("canonical Feature 024 lane manifest is invalid");
    process.exitCode = 1;
    return;
  }

  const payload = scanD89(REPO);
  payload.root = ".";
  const knownBadReport = scanD89(path.join(REPO, "tests/fixtures/feature024-d89/known-bad"));
  const knownBadInventories = [
    ...new Set(knownBadReport.violations.flatMap((violation) => violation.inventories)),
  ].sort();
  const knownBadPassed =
    !knownBadReport.passed &&
    knownBadReport.violations.length > 0 &&
    sameMembers(knownBadInventories, INVENTORIES);
  const status = payload.passed && knownBadPassed ? "passed" : "failed";

  const toolSource = [
    readFileSync(path.join(REPO, "tools/check-feature024-d89.mjs"), "utf8"),
    readFileSync(path.join(REPO, "tools/collect-feature024-d89.mjs"), "utf8"),
    readFileSync(path.join(REPO, "tools/check-feature024-evidence.mjs"), "utf8"),
  ].join("\n-- feature024 tool boundary --\n");
  const laneArtifact = {
    schemaVersion: 1,
    feature: "024",
    lane: "d89-absence",
    gitSha: checkoutSha,
    generatedAt: new Date().toISOString(),
    command: "node tools/collect-feature024-d89.mjs",
    status,
    simulated: false,
    provenance: {
      manifestDigest: digest(manifestSource),
      toolDigest: digest(toolSource),
      repositoryDirty: false,
    },
    payloadDigest: digest(json(payload)),
    payload,
    knownBad: {
      control: "forbidden-metered-shapes",
      gateTurnedRed: knownBadPassed,
      violationCount: knownBadReport.violations.length,
      inventories: knownBadInventories,
      fixtureDigest: digest(json(knownBadReport.inventories)),
    },
  };

  const laneDirectory = path.join(artifactDir, "lanes");
  const lanePath = path.join(laneDirectory, "d89-absence.json");
  const runManifestPath = path.join(artifactDir, "run-manifest.json");
  mkdirSync(laneDirectory, { recursive: true });
  const laneSource = json(laneArtifact);
  writeFileSync(lanePath, laneSource);

  let runManifest = {
    schemaVersion: 1,
    feature: "024",
    gitSha: checkoutSha,
    expectedLaneCount: manifest.expectedLaneCount,
    scope: "partial",
    artifacts: [],
  };
  if (existsSync(runManifestPath)) {
    runManifest = JSON.parse(readFileSync(runManifestPath, "utf8"));
    if (
      runManifest.feature !== "024" ||
      runManifest.gitSha !== checkoutSha ||
      runManifest.expectedLaneCount !== manifest.expectedLaneCount
    ) {
      console.error("existing Feature 024 run manifest belongs to another SHA or contract");
      process.exitCode = 1;
      return;
    }
  }
  runManifest.artifacts = (runManifest.artifacts ?? []).filter(
    (entry) => entry.name !== "d89-absence",
  );
  runManifest.artifacts.push({
    name: "d89-absence",
    path: "lanes/d89-absence.json",
    artifactDigest: digest(laneSource),
    status,
  });
  runManifest.artifacts.sort((left, right) => left.name.localeCompare(right.name));
  writeFileSync(runManifestPath, json(runManifest));

  console.log(`Feature 024 D89 evidence ${status}: ${lanePath}`);
  if (status !== "passed") process.exitCode = 1;
}

main();
