import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const requiredLanes = new Set([
  "contracts",
  "dependencies",
  "postgres",
  "browser_no_js",
  "serializer_parity",
  "security_privacy",
  "oauth_providers",
  "out_redirect",
  "accessibility",
  "scale_100k",
  "fault_restart_soak",
  "rollout_rollback",
  "self_host",
]);

const requiredControls = new Set([
  "wrong_sha",
  "skipped_lane",
  "stale_dependency",
  "enabled_unresolved_gate",
  "undersized_corpus",
  "f024_divergent_projection",
  "forbidden_product_field",
  "out_existence_oracle",
]);

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

function loadJson(path) {
  return JSON.parse(readFileSync(path, "utf8"));
}

function assert(condition, message) {
  if (!condition) throw new Error(message);
}

function verify(evidence, expectedSha, dependencyLockBytes, dependencyLock) {
  assert(evidence.repository === "ever-co/now", "wrong repository");
  assert(evidence.implementation_sha === expectedSha, "top-level SHA mismatch");
  assert(
    evidence.dependency_lock_sha256 === sha256(dependencyLockBytes),
    "dependency-lock digest mismatch",
  );
  assert(dependencyLock.repository === evidence.repository, "dependency-lock repository mismatch");
  assert(dependencyLock.implementation_sha === expectedSha, "dependency-lock SHA mismatch");
  assert(evidence.corpus.profile_count >= 100000, "undersized profile corpus");
  assert(
    evidence.corpus.isolated === true && evidence.corpus.seed_publication_refused === true,
    "unsafe corpus posture",
  );

  const laneIds = new Set();
  for (const lane of evidence.lanes) {
    assert(!laneIds.has(lane.lane_id), `duplicate lane ${lane.lane_id}`);
    laneIds.add(lane.lane_id);
    assert(lane.repository === evidence.repository, `mixed repository in ${lane.lane_id}`);
    assert(lane.implementation_sha === expectedSha, `mixed SHA in ${lane.lane_id}`);
    assert(lane.run_id === evidence.run_id, `mixed run in ${lane.lane_id}`);
    assert(lane.status === "passed", `non-passing lane ${lane.lane_id}`);
    assert(lane.real_runtime === true, `simulated runtime in ${lane.lane_id}`);
  }
  for (const lane of requiredLanes) assert(laneIds.has(lane), `missing lane ${lane}`);

  const controlIds = new Set();
  for (const control of evidence.negative_controls) {
    assert(
      control.injected === true && control.rejected === true,
      `false control ${control.control_id}`,
    );
    assert(!controlIds.has(control.control_id), `duplicate control ${control.control_id}`);
    controlIds.add(control.control_id);
  }
  for (const control of requiredControls)
    assert(controlIds.has(control), `missing control ${control}`);

  for (const gate of evidence.approval_gates) {
    if (gate.state === "blocked_feature_disabled") {
      assert(gate.dependent_surface_enabled === false, `unresolved enabled gate ${gate.gate_id}`);
    } else {
      assert(
        gate.state === "decided" && typeof gate.decision_digest === "string",
        `invalid gate state ${gate.gate_id}`,
      );
    }
  }

  for (const capability of dependencyLock.capabilities) {
    if (capability.state !== "compatible") {
      assert(
        capability.surface_enabled === false,
        `blocked dependency enabled: ${capability.feature}/${capability.capability}`,
      );
    }
  }
}

function mutate(base, mutation) {
  const value = structuredClone(base);
  switch (mutation) {
    case "top_level_sha_mismatch":
      value.implementation_sha = "b".repeat(40);
      break;
    case "lane_status_skipped":
      value.lanes[0].status = "skipped";
      break;
    case "dependency_lock_digest_mismatch":
      value.dependency_lock_sha256 = "0".repeat(64);
      break;
    case "blocked_gate_surface_enabled":
      value.approval_gates[0].dependent_surface_enabled = true;
      break;
    case "remove_required_control":
      value.negative_controls = value.negative_controls.filter(
        (item) => item.control_id !== "wrong_sha",
      );
      break;
    case "profile_count_below_100000":
      value.corpus.profile_count = 99999;
      break;
    case "lane_run_id_mismatch":
      value.lanes[0].run_id = "another-release-run";
      break;
    case "real_runtime_false":
      value.lanes[0].real_runtime = false;
      break;
    default:
      throw new Error(`unknown mutation ${mutation}`);
  }
  return value;
}

const here = dirname(fileURLToPath(import.meta.url));
const args = process.argv.slice(2);
const evidencePath = resolve(args[0] ?? resolve(here, "examples/feature018-evidence.valid.json"));
const shaIndex = args.indexOf("--sha");
const lockIndex = args.indexOf("--dependency-lock");
const expectedSha = shaIndex >= 0 ? args[shaIndex + 1] : "a".repeat(40);
const lockPath = resolve(
  lockIndex >= 0 ? args[lockIndex + 1] : resolve(here, "examples/dependency-lock.valid.json"),
);
const evidence = loadJson(evidencePath);
const dependencyLockBytes = readFileSync(lockPath);
const dependencyLock = JSON.parse(dependencyLockBytes.toString("utf8"));

verify(evidence, expectedSha, dependencyLockBytes, dependencyLock);

if (args.includes("--self-test")) {
  const controls = loadJson(resolve(here, "examples/feature018-evidence.known-bad.json"));
  for (const control of controls.cases) {
    let rejected = false;
    try {
      verify(mutate(evidence, control.mutation), expectedSha, dependencyLockBytes, dependencyLock);
    } catch {
      rejected = true;
    }
    assert(rejected, `known-bad mutation passed: ${control.case_id}`);
  }
}

process.stdout.write("feature018 evidence verified\n");
