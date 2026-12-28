#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

/**
 * Validates Feature 024 lane artifacts against the canonical expected-lane manifest.
 *
 * Full verification is intentionally strict: until all eleven real lanes exist at one SHA, the
 * command is red. `--only <lane>` validates one independently shippable lane for CI without
 * turning the other ten missing artifacts into a false Feature 024 completion claim.
 */
const EXPECTED_LANES = [
  "contracts",
  "route-framing",
  "no-js-host",
  "realtime-100k",
  "assets-100k",
  "index-100k",
  "index-1m",
  "privacy",
  "d89-absence",
  "browser-host",
  "accessibility",
];
const D89_INVENTORIES = ["mcp", "openapi", "runtime", "schema", "sdk", "source"];
const DIGEST = /^sha256:[a-f0-9]{64}$/;
const SHA = /^[a-f0-9]{40}$/;

function digest(source) {
  return `sha256:${createHash("sha256").update(source).digest("hex")}`;
}

function json(value) {
  return `${JSON.stringify(value, null, 2)}\n`;
}

function readJson(file, code, errors) {
  if (!existsSync(file)) {
    errors.push({ code, message: `missing ${file}` });
    return null;
  }
  try {
    const source = readFileSync(file, "utf8");
    return { source, value: JSON.parse(source) };
  } catch (error) {
    errors.push({
      code: `${code}-invalid`,
      message: error instanceof Error ? error.message : String(error),
    });
    return null;
  }
}

function sameMembers(actual, expected) {
  return (
    actual.length === expected.length &&
    [...actual].sort().every((value, index) => value === [...expected].sort()[index])
  );
}

function validDigest(value) {
  return typeof value === "string" && DIGEST.test(value);
}

function validateCanonicalManifest(manifest, errors) {
  if (manifest.schemaVersion !== 1 || manifest.feature !== "024") {
    errors.push({
      code: "expected-manifest-contract",
      message: "expected manifest must be v1/024",
    });
  }
  if (!Array.isArray(manifest.lanes)) {
    errors.push({
      code: "expected-lanes-missing",
      message: "expected manifest lanes must be an array",
    });
    return new Map();
  }
  if (
    manifest.expectedLaneCount !== EXPECTED_LANES.length ||
    manifest.expectedLaneCount !== manifest.lanes.length
  ) {
    errors.push({
      code: "expected-lane-count-mismatch",
      message: `Feature 024 requires exactly ${EXPECTED_LANES.length} lanes`,
    });
  }

  const names = manifest.lanes.map((lane) => lane?.name).filter((name) => typeof name === "string");
  if (!sameMembers(names, EXPECTED_LANES)) {
    errors.push({
      code: "expected-lane-set-mismatch",
      message: "expected manifest does not contain the canonical Feature 024 lane set",
    });
  }
  if (new Set(names).size !== names.length) {
    errors.push({ code: "expected-lane-duplicate", message: "expected manifest repeats a lane" });
  }

  const definitions = new Map();
  for (const lane of manifest.lanes) {
    if (!lane || typeof lane.name !== "string") continue;
    if (
      lane.required !== true ||
      lane.allowSimulated !== false ||
      typeof lane.artifact !== "string"
    ) {
      errors.push({
        code: "expected-lane-contract",
        lane: lane.name,
        message: "each Feature 024 lane must be required, non-simulated and name an artifact",
      });
    }
    definitions.set(lane.name, lane);
  }
  return definitions;
}

function validateD89Artifact(artifact, errors) {
  const start = errors.length;
  if (artifact.payload?.passed !== true || artifact.payload?.violations?.length !== 0) {
    errors.push({
      code: "d89-absence-not-clean",
      lane: "d89-absence",
      message: "D89 payload must pass with zero violations",
    });
  }
  const inventories = Object.keys(artifact.payload?.inventories ?? {});
  if (!sameMembers(inventories, D89_INVENTORIES)) {
    errors.push({
      code: "d89-inventory-set-mismatch",
      lane: "d89-absence",
      message: "D89 must inventory source/schema/OpenAPI/MCP/SDK/runtime independently",
    });
  }
  for (const [name, inventory] of Object.entries(artifact.payload?.inventories ?? {})) {
    if (!validDigest(inventory?.digest)) {
      errors.push({
        code: "d89-inventory-digest",
        lane: "d89-absence",
        message: `${name} has no valid inventory digest`,
      });
    }
  }
  if (
    artifact.knownBad?.control !== "forbidden-metered-shapes" ||
    artifact.knownBad?.gateTurnedRed !== true ||
    !Number.isInteger(artifact.knownBad?.violationCount) ||
    artifact.knownBad.violationCount < 1 ||
    !sameMembers(artifact.knownBad?.inventories ?? [], D89_INVENTORIES) ||
    !validDigest(artifact.knownBad?.fixtureDigest)
  ) {
    errors.push({
      code: "d89-mutation-control",
      lane: "d89-absence",
      message: "D89 known-bad control did not turn all six inventories red",
    });
  }
  return errors.length === start;
}

export function verifyFeature024Evidence({
  manifestPath,
  runManifestPath,
  artifactDir,
  expectedSha,
  only,
}) {
  const errors = [];
  const verifiedLanes = [];
  const expected = readJson(manifestPath, "expected-manifest-missing", errors);
  const run = readJson(runManifestPath, "run-manifest-missing", errors);
  const mode = only ? `partial:${only}` : "full";
  if (!expected || !run) return { feature: "024", mode, passed: false, verifiedLanes, errors };

  const definitions = validateCanonicalManifest(expected.value, errors);
  const expectedManifestDigest = digest(expected.source);
  const runManifest = run.value;

  if (runManifest.schemaVersion !== 1 || runManifest.feature !== "024") {
    errors.push({ code: "run-manifest-contract", message: "run manifest must be v1/024" });
  }
  if (runManifest.expectedLaneCount !== EXPECTED_LANES.length) {
    errors.push({
      code: "run-expected-count-mismatch",
      message: `run manifest must preserve expectedLaneCount=${EXPECTED_LANES.length}`,
    });
  }
  if (!SHA.test(expectedSha ?? "")) {
    errors.push({ code: "expected-sha-invalid", message: "--expected-sha must be a 40-char SHA" });
  }
  if (runManifest.gitSha !== expectedSha) {
    errors.push({
      code: "run-stale-sha",
      message: `run manifest SHA ${runManifest.gitSha ?? "<missing>"} != ${expectedSha}`,
    });
  }
  if (!only && runManifest.scope !== "full") {
    errors.push({
      code: "run-scope-incomplete",
      message: "full Feature 024 verification requires scope=full",
    });
  }
  if (only && !definitions.has(only)) {
    errors.push({ code: "unknown-only-lane", message: `${only} is not a Feature 024 lane` });
  }
  if (!Array.isArray(runManifest.artifacts)) {
    errors.push({
      code: "run-artifacts-missing",
      message: "run manifest artifacts must be an array",
    });
    return { feature: "024", mode, passed: false, verifiedLanes, errors };
  }

  const entries = new Map();
  for (const entry of runManifest.artifacts) {
    if (!entry || typeof entry.name !== "string") continue;
    if (entries.has(entry.name)) {
      errors.push({ code: "run-lane-duplicate", lane: entry.name, message: "lane appears twice" });
    }
    entries.set(entry.name, entry);
    if (!definitions.has(entry.name)) {
      errors.push({ code: "run-lane-unknown", lane: entry.name, message: "unknown lane artifact" });
    }
  }

  const targets = only ? [only] : EXPECTED_LANES;
  for (const laneName of targets) {
    const laneStart = errors.length;
    const definition = definitions.get(laneName);
    const entry = entries.get(laneName);
    if (!definition || !entry) {
      errors.push({
        code: "required-lane-missing",
        lane: laneName,
        message: `${laneName} has no run-manifest artifact`,
      });
      continue;
    }
    if (entry.status === "skipped") {
      errors.push({ code: "lane-skipped", lane: laneName, message: `${laneName} was skipped` });
    } else if (entry.status !== "passed") {
      errors.push({ code: "lane-not-passed", lane: laneName, message: `${laneName} did not pass` });
    }
    if (entry.path !== definition.artifact) {
      errors.push({
        code: "artifact-path-mismatch",
        lane: laneName,
        message: `${entry.path ?? "<missing>"} != ${definition.artifact}`,
      });
    }

    const base = path.resolve(artifactDir);
    const artifactPath = path.resolve(base, entry.path ?? "missing");
    const relativeArtifact = path.relative(base, artifactPath);
    if (relativeArtifact.startsWith("..") || path.isAbsolute(relativeArtifact)) {
      errors.push({
        code: "artifact-path-escape",
        lane: laneName,
        message: "artifact escapes lane root",
      });
      continue;
    }
    const artifactRead = readJson(artifactPath, "artifact-missing", errors);
    if (!artifactRead) continue;
    const artifactDigest = digest(artifactRead.source);
    if (!validDigest(entry.artifactDigest) || entry.artifactDigest !== artifactDigest) {
      errors.push({
        code: "artifact-digest-mismatch",
        lane: laneName,
        message: `${entry.artifactDigest ?? "<missing>"} != ${artifactDigest}`,
      });
    }

    const artifact = artifactRead.value;
    if (artifact.schemaVersion !== 1 || artifact.feature !== "024" || artifact.lane !== laneName) {
      errors.push({
        code: "artifact-contract",
        lane: laneName,
        message: "lane artifact identity mismatch",
      });
    }
    if (artifact.gitSha !== expectedSha) {
      errors.push({
        code: "artifact-stale-sha",
        lane: laneName,
        message: `${artifact.gitSha ?? "<missing>"} != ${expectedSha}`,
      });
    }
    if (artifact.status === "skipped") {
      if (!errors.slice(laneStart).some((error) => error.code === "lane-skipped")) {
        errors.push({ code: "lane-skipped", lane: laneName, message: `${laneName} was skipped` });
      }
    } else if (artifact.status !== "passed") {
      errors.push({
        code: "artifact-not-passed",
        lane: laneName,
        message: "artifact did not pass",
      });
    }
    if (artifact.simulated !== false) {
      errors.push({
        code: "artifact-simulated",
        lane: laneName,
        message: "simulated evidence is forbidden",
      });
    }
    if (artifact.provenance?.repositoryDirty !== false) {
      errors.push({
        code: "artifact-dirty",
        lane: laneName,
        message: "artifact came from a dirty tree",
      });
    }
    if (artifact.provenance?.manifestDigest !== expectedManifestDigest) {
      errors.push({
        code: "artifact-manifest-mismatch",
        lane: laneName,
        message: "artifact was collected against a different expected-lane manifest",
      });
    }
    if (!validDigest(artifact.provenance?.toolDigest)) {
      errors.push({ code: "artifact-tool-digest", lane: laneName, message: "tool digest missing" });
    }
    const actualPayloadDigest = digest(json(artifact.payload));
    if (artifact.payloadDigest !== actualPayloadDigest) {
      errors.push({
        code: "artifact-payload-digest",
        lane: laneName,
        message: `${artifact.payloadDigest ?? "<missing>"} != ${actualPayloadDigest}`,
      });
    }
    if (laneName === "d89-absence") validateD89Artifact(artifact, errors);
    if (errors.length === laneStart) verifiedLanes.push(laneName);
  }

  return { feature: "024", mode, passed: errors.length === 0, verifiedLanes, errors };
}

function argument(name, fallback) {
  const index = process.argv.indexOf(name);
  return index === -1 ? fallback : process.argv[index + 1];
}

function checkoutHead() {
  try {
    return execFileSync("git", ["rev-parse", "HEAD"], { encoding: "utf8" }).trim();
  } catch {
    return undefined;
  }
}

function main() {
  const report = verifyFeature024Evidence({
    manifestPath: path.resolve(
      argument(
        "--manifest",
        "specs/024-embeds-market-data-portable-surfaces/contracts/feature024-lanes.manifest.json",
      ),
    ),
    runManifestPath: path.resolve(
      argument("--run-manifest", "test-results/feature024/run-manifest.json"),
    ),
    artifactDir: path.resolve(argument("--artifact-dir", "test-results/feature024")),
    expectedSha: argument("--expected-sha", checkoutHead()),
    only: argument("--only"),
  });

  if (process.argv.includes("--json")) {
    process.stdout.write(json(report));
  } else if (report.passed) {
    console.log(`Feature 024 evidence passed (${report.mode}): ${report.verifiedLanes.join(", ")}`);
  } else {
    console.error(`Feature 024 evidence failed (${report.mode}):`);
    for (const error of report.errors) {
      console.error(`  ${error.lane ? `${error.lane}: ` : ""}${error.code} — ${error.message}`);
    }
  }
  if (!report.passed) process.exitCode = 1;
}

if (process.argv[1] && pathToFileURL(path.resolve(process.argv[1])).href === import.meta.url)
  main();
