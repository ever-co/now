import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";

const REPO = path.resolve(import.meta.dirname, "../..");
const CHECKER = path.join(REPO, "tools/check-feature024-evidence.mjs");
const COLLECTOR = path.join(REPO, "tools/collect-feature024-d89.mjs");
const SHA = "1234567890abcdef1234567890abcdef12345678";
const LANES = [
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
const INVENTORIES = ["source", "schema", "openapi", "mcp", "sdk", "runtime"];

const digest = (source) => `sha256:${createHash("sha256").update(source).digest("hex")}`;
const json = (value) => `${JSON.stringify(value, null, 2)}\n`;

function baseManifest() {
  return {
    schemaVersion: 1,
    feature: "024",
    expectedLaneCount: 11,
    lanes: LANES.map((name) => ({
      name,
      artifact: `lanes/${name}.json`,
      required: true,
      allowSimulated: false,
    })),
  };
}

function baseArtifact(manifestDigest) {
  const inventory = { files: 1, matches: 0, digest: digest("inventory"), fileList: [] };
  const artifact = {
    schemaVersion: 1,
    feature: "024",
    lane: "d89-absence",
    gitSha: SHA,
    generatedAt: "2026-08-31T20:00:00.000Z",
    command: "node tools/collect-feature024-d89.mjs",
    status: "passed",
    simulated: false,
    provenance: {
      manifestDigest,
      toolDigest: digest("tool"),
      repositoryDirty: false,
    },
    payloadDigest: "",
    payload: {
      passed: true,
      violations: [],
      inventories: Object.fromEntries(INVENTORIES.map((name) => [name, inventory])),
    },
    knownBad: {
      control: "forbidden-metered-shapes",
      gateTurnedRed: true,
      violationCount: 7,
      inventories: ["mcp", "openapi", "runtime", "schema", "sdk", "source"],
      fixtureDigest: digest("fixture"),
    },
  };
  artifact.payloadDigest = digest(json(artifact.payload));
  return artifact;
}

function fixture(mutate = () => {}) {
  const root = mkdtempSync(path.join(tmpdir(), "ever-now-feature024-evidence-"));
  const artifactDir = path.join(root, "artifacts");
  mkdirSync(path.join(artifactDir, "lanes"), { recursive: true });

  const manifest = baseManifest();
  const state = {
    manifest,
    artifact: null,
    runManifest: null,
    omitArtifact: false,
  };
  state.artifact = baseArtifact(digest(json(manifest)));
  state.runManifest = {
    schemaVersion: 1,
    feature: "024",
    gitSha: SHA,
    expectedLaneCount: 11,
    scope: "partial",
    artifacts: [],
  };

  mutate(state);
  const manifestSource = json(state.manifest);
  state.artifact.provenance.manifestDigest = digest(manifestSource);
  const artifactSource = json(state.artifact);
  if (!state.omitArtifact) {
    writeFileSync(path.join(artifactDir, "lanes/d89-absence.json"), artifactSource);
  }
  if (state.runManifest.artifacts.length === 0) {
    state.runManifest.artifacts.push({
      name: "d89-absence",
      path: "lanes/d89-absence.json",
      artifactDigest: digest(artifactSource),
      status: state.artifact.status,
    });
  }

  const manifestPath = path.join(root, "expected.json");
  const runManifestPath = path.join(artifactDir, "run-manifest.json");
  writeFileSync(manifestPath, manifestSource);
  writeFileSync(runManifestPath, json(state.runManifest));
  return { manifestPath, runManifestPath, artifactDir, state };
}

function verify(paths, { full = false, expectedSha = SHA, omitExpectedSha = false } = {}) {
  const arguments_ = [
    CHECKER,
    "--manifest",
    paths.manifestPath,
    "--run-manifest",
    paths.runManifestPath,
    "--artifact-dir",
    paths.artifactDir,
    "--json",
  ];
  if (!omitExpectedSha) arguments_.push("--expected-sha", expectedSha);
  if (!full) arguments_.push("--only", "d89-absence");
  const run = spawnSync(process.execPath, arguments_, { cwd: REPO, encoding: "utf8" });
  assert.doesNotThrow(
    () => JSON.parse(run.stdout),
    `checker must emit JSON, got:\n${run.stdout}${run.stderr}`,
  );
  return { code: run.status, report: JSON.parse(run.stdout), err: run.stderr };
}

function errorCodes(report) {
  return report.errors.map((error) => error.code);
}

test("accepts one present same-SHA D89 lane without claiming the other ten lanes", () => {
  const result = verify(fixture());
  assert.equal(result.code, 0, result.err);
  assert.equal(result.report.mode, "partial:d89-absence");
  assert.deepEqual(result.report.verifiedLanes, ["d89-absence"]);
});

test("a skipped D89 lane turns the aggregate red", () => {
  const result = verify(
    fixture(({ artifact }) => {
      artifact.status = "skipped";
    }),
  );
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("lane-skipped"));
});

test("a stale D89 lane SHA turns the aggregate red", () => {
  const result = verify(
    fixture(({ artifact }) => {
      artifact.gitSha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    }),
  );
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("artifact-stale-sha"));
});

test("a missing D89 artifact turns the aggregate red", () => {
  const result = verify(
    fixture((state) => {
      state.omitArtifact = true;
    }),
  );
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("artifact-missing"));
});

test("a D89 artifact whose bytes do not match the run manifest turns red", () => {
  const paths = fixture();
  paths.state.runManifest.artifacts[0].artifactDigest = digest("different bytes");
  writeFileSync(paths.runManifestPath, json(paths.state.runManifest));
  const result = verify(paths);
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("artifact-digest-mismatch"));
});

test("a manifest cannot lower the expected lane count", () => {
  const result = verify(
    fixture(({ manifest }) => {
      manifest.expectedLaneCount = 10;
    }),
  );
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("expected-lane-count-mismatch"));
});

test("full verification rejects a truthful partial run instead of claiming Feature 024 complete", () => {
  const result = verify(fixture(), { full: true });
  assert.equal(result.code, 1);
  assert.ok(errorCodes(result.report).includes("run-scope-incomplete"));
  assert.ok(errorCodes(result.report).includes("required-lane-missing"));
});

test("the D89 collector refuses a requested SHA that is not the checkout HEAD", () => {
  const output = mkdtempSync(path.join(tmpdir(), "ever-now-feature024-collector-"));
  const run = spawnSync(
    process.execPath,
    [COLLECTOR, "--artifact-dir", output, "--git-sha", "0".repeat(40)],
    { cwd: REPO, encoding: "utf8" },
  );
  assert.equal(run.status, 1);
  assert.match(`${run.stdout}${run.stderr}`, /does not match checkout HEAD/);
});

test("local evidence verification defaults to the checkout HEAD SHA", () => {
  const checkoutSha = spawnSync("git", ["rev-parse", "HEAD"], {
    cwd: REPO,
    encoding: "utf8",
  }).stdout.trim();
  const paths = fixture(({ artifact, runManifest }) => {
    artifact.gitSha = checkoutSha;
    runManifest.gitSha = checkoutSha;
  });
  const result = verify(paths, { omitExpectedSha: true });
  assert.equal(result.code, 0, result.err);
});
