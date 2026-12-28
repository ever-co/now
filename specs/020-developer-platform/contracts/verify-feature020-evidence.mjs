import fs from "node:fs";

const expectedLanes = [
  "contract",
  "real-postgres",
  "parity",
  "mcp-reference",
  "webhook-storm",
  "external-provider",
  "sandbox-isolation",
  "registry-publication",
  "browser-docs",
  "crash-restart-scale",
  "client-soak",
];
const expectedGates = [
  "credential-products-scopes",
  "rate-limits-slos",
  "api-version-policy",
  "webhook-retention",
  "registry-publisher",
  "sandbox-policy",
  "public-money-actions",
];
const expectedDependencies = ["007", "010", "011", "012", "018", "019"];

function exactNames(actual, expected, code) {
  const names = actual.map((entry) => entry.name ?? entry.feature).sort();
  if (
    names.length !== expected.length ||
    names.some((name, index) => name !== [...expected].sort()[index])
  ) {
    throw new Error(code);
  }
}

export function verifyEvidence(evidence) {
  if (evidence.repository !== "ever-co/now") throw new Error("repository_mismatch");
  exactNames(evidence.required_lanes, expectedLanes, "lane_inventory_mismatch");
  exactNames(evidence.approval_gates, expectedGates, "approval_gate_inventory_mismatch");
  exactNames(evidence.dependency_contracts, expectedDependencies, "dependency_inventory_mismatch");

  const jobIds = new Set();
  for (const lane of evidence.required_lanes) {
    if (lane.status !== "success") throw new Error(`lane_not_success:${lane.name}`);
    if (lane.repository !== evidence.repository)
      throw new Error(`lane_repository_mismatch:${lane.name}`);
    if (lane.run_id !== evidence.run_id) throw new Error(`lane_run_mismatch:${lane.name}`);
    if (lane.head_sha !== evidence.git_sha) throw new Error(`lane_sha_mismatch:${lane.name}`);
    if (jobIds.has(lane.job_id)) throw new Error(`duplicate_job_id:${lane.job_id}`);
    jobIds.add(lane.job_id);
  }

  for (const gate of evidence.approval_gates) {
    if (gate.status !== "decided") throw new Error(`approval_gate_not_decided:${gate.name}`);
    if (!gate.decision_ref || !gate.decision_digest || gate.acceptance_test_ids.length === 0) {
      throw new Error(`approval_gate_evidence_missing:${gate.name}`);
    }
  }

  const assertions = evidence.verification;
  if (
    !assertions.same_source_sha ||
    !assertions.same_repository ||
    !assertions.same_run ||
    !assertions.all_gates_decided ||
    !assertions.known_bad_controls_rejected
  ) {
    throw new Error("verification_assertion_false");
  }
  return true;
}

if (process.argv[2]) {
  const evidence = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
  verifyEvidence(evidence);
  process.stdout.write("EVIDENCE_SEMANTICS_OK\n");
}
