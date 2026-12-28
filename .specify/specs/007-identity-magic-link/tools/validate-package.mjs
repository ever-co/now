import { createHash } from "node:crypto";
import { access, readdir, readFile } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const featureId = "007-identity-magic-link";
const repoRoot = fileURLToPath(new URL("../../../", import.meta.url));
const canonicalRoot = path.join(repoRoot, "specs", featureId);
const legacyRoot = path.join(repoRoot, ".specify", "specs", featureId);

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const posix = (value) => value.split(path.sep).join("/");

async function walk(root, directory = root) {
  const output = [];
  for (const entry of await readdir(directory, { withFileTypes: true })) {
    const absolute = path.join(directory, entry.name);
    if (entry.isDirectory()) output.push(...(await walk(root, absolute)));
    else if (entry.isFile()) output.push(posix(path.relative(root, absolute)));
  }
  return output.sort();
}

function projectCanonicalToLegacy(relative, canonicalBytes) {
  if (relative !== "research.md") return canonicalBytes;
  return Buffer.from(
    canonicalBytes.toString("utf8").replaceAll("](../../docs/", "](../../../docs/"),
    "utf8",
  );
}

async function requireGeneratedLegacyPackage() {
  const canonical = await walk(canonicalRoot);
  const legacy = await walk(legacyRoot);
  if (JSON.stringify(canonical) !== JSON.stringify(legacy)) {
    throw new Error("canonical/legacy file-set drift");
  }
  const fingerprintLines = [];
  let projectedFiles = 0;
  for (const relative of canonical) {
    const canonicalBytes = await readFile(path.join(canonicalRoot, relative));
    const legacyBytes = await readFile(path.join(legacyRoot, relative));
    const expectedLegacyBytes = projectCanonicalToLegacy(relative, canonicalBytes);
    if (!expectedLegacyBytes.equals(legacyBytes)) {
      throw new Error(`canonical/generated-legacy drift: ${relative}`);
    }
    if (!canonicalBytes.equals(legacyBytes)) projectedFiles += 1;
    fingerprintLines.push(`${sha256(canonicalBytes)}  ${relative}\n`);
  }
  return {
    files: canonical.length,
    fingerprint: sha256(Buffer.from(fingerprintLines.join(""), "utf8")),
    projected_files: projectedFiles,
  };
}

function validateDiscovery(paths, requiredFeatureIds) {
  const found = paths.map((item) => item.match(/^specs\/([^/]+)\/spec\.md$/)?.[1]).filter(Boolean);
  for (const required of requiredFeatureIds) {
    if (found.filter((value) => value === required).length !== 1) {
      throw new Error(`canonical discovery missing or duplicate: ${required}`);
    }
  }
  return found;
}

async function requireCanonicalDiscoveryAndKnownBadControl() {
  const specsRoot = path.join(repoRoot, "specs");
  const paths = (await walk(specsRoot)).map((item) => `specs/${item}`);
  validateDiscovery(paths, [featureId]);
  let rejected = false;
  try {
    validateDiscovery(
      paths.filter((item) => item !== `specs/${featureId}/spec.md`),
      [featureId],
    );
  } catch (error) {
    rejected = error instanceof Error && error.message.includes(featureId);
  }
  if (!rejected) throw new Error("known-bad canonical-discovery omission was not rejected");
}

const exactArray = (actual, expected, label) => {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`${label} mismatch`);
};

function validatePort(value) {
  if (value.contract_id !== "F010-IDENTITY-CONTINUATION-PORT-v1")
    throw new Error("port id mismatch");
  if (value.caller !== "Feature007-private-capability-v1") throw new Error("port caller mismatch");
  exactArray(
    value.operations,
    ["getIdentityBoundActionStatus", "resumeIdentityBoundAction"],
    "port operations",
  );
  exactArray(
    value.request_fields,
    ["feature007_authority_resolution_id", "authority_binding_sha256", "authority_expires_at"],
    "port request",
  );
  exactArray(
    value.downstream_fields,
    [
      "identity_continuation_id",
      "action_intent_id",
      "action_id",
      "contract_version",
      "internally_derived_key",
    ],
    "port output",
  );
  exactArray(
    value.browser_statuses,
    ["unavailable", "pending", "completed", "action_required"],
    "port statuses",
  );
  if (value.current_t075_usable !== false) throw new Error("T075 substitution");
  if (value.failure_when_absent !== "feature_dependency_unavailable")
    throw new Error("port absence policy");
}

function validateRoutes(value) {
  if (value.inventory_id !== "identity-write-route-inventory-v2-slot-refuse-v1")
    throw new Error("route inventory id");
  if (
    value.v1_baseline?.inventory_id !==
    "identity-write-route-inventory-v1-preserve-200-incompatible"
  )
    throw new Error("v1 baseline missing");
  if (value.v1_baseline?.dispute_status !== 200 || value.v1_baseline?.resolve_status !== 200)
    throw new Error("v1 baseline drift");
  if (
    value.activation !== "atomic-fixed-route-generation" ||
    value.mixed_generation !== "startup-and-ci-failure"
  )
    throw new Error("mixed route generation");
  const routes = value.routes ?? {};
  const expected = {
    dispute: ["POST", "/v1/slots/{id}/dispute", "refusePurchasedTime", 202],
    appeal: ["POST", "/v1/slots/{id}/appeals", "contestAutoRefund", 202],
    decision: [
      "POST",
      "/v1/slots/{id}/appeals/{appeal_id}/decisions",
      "decideSellerRefundAppeal",
      200,
    ],
    legacy_resolve: ["POST", "/v1/slots/{id}/resolve", "resolveSlotLegacyDisabled", 410],
  };
  for (const [name, [method, routePath, operationId, status]] of Object.entries(expected)) {
    const route = routes[name];
    const actualStatus = name === "legacy_resolve" ? route?.only_status : route?.accepted_status;
    if (
      route?.method !== method ||
      route?.path !== routePath ||
      route?.operation_id !== operationId ||
      actualStatus !== status
    ) {
      throw new Error(`route mismatch: ${name}`);
    }
  }
  if (routes.legacy_resolve.executable !== false || routes.legacy_resolve.mutation !== "forbidden")
    throw new Error("legacy resolve executable");
  if (routes.decision.direct_money_effect !== false)
    throw new Error("appeal decision money effect");
  exactArray(
    routes.dispute.later_evidence_inputs,
    ["link", "free_text"],
    "refusal evidence inputs",
  );
  if (routes.dispute.creation_evidence !== "none" || routes.dispute.evidence_uploads !== false)
    throw new Error("refusal evidence upload");
  exactArray(routes.appeal.later_evidence_inputs, ["link", "free_text"], "appeal evidence inputs");
  if (routes.appeal.creation_evidence !== "none" || routes.appeal.evidence_uploads !== false)
    throw new Error("appeal evidence upload");
}

function validateAccountEvent(value) {
  const required = [
    "source_event_id",
    "account_id",
    "account_creation_proof_id",
    "identity_continuation_id",
    "action_intent_id",
    "payment_operation_id",
    "provider_observation_id",
    "consent_receipt_id",
    "legal_package_version_id",
  ];
  for (const field of required)
    if (typeof value[field] !== "string" || value[field].length < 8)
      throw new Error(`account event ${field}`);
  if (
    value.event_type !== "identity.account_created_from_qualifying_capture.v1" ||
    value.capture_kind !== "capture"
  )
    throw new Error("non-qualifying account event");
  if (
    value.provider_outcome !== "succeeded" ||
    value.application_state_before !== "pending" ||
    value.application_state_after !== "applied"
  )
    throw new Error("account event state transition");
  if (Object.hasOwn(value, "email") || Object.hasOwn(value, "canonical_email"))
    throw new Error("account event PII");
}

function validateHandleRetirement(value) {
  if (value.policy_id !== "feature007-handle-retirement-d88-v1")
    throw new Error("handle retirement policy id");
  if (value.retired_public_status !== 410 || value.retired_public_body !== "reason-free")
    throw new Error("retired handle public oracle");
  if (
    value.retired_release_dependency !== "Feature011-distinct-audited-staff-capability" ||
    value.retired_release_default !== "blocked"
  )
    throw new Error("invented retired release authority");
  if (value.reserved_release !== "unauthorized")
    throw new Error("invented reserved release authority");
  exactArray(value.reissue_inherits, [], "reissued handle inherited state");
}

function validateEvidence(value) {
  if (value.feature_evidence_schema !== "https://now.ever.co/schemas/feature-evidence.schema.json")
    throw new Error("Feature 008 schema drift");
  if (value.launch_manifest_path !== "apps/web/e2e/expected-ids.launch.json")
    throw new Error("launch manifest drift");
  if (
    value.bundle_path !==
    `evidence/007-identity-magic-link/${value.source_sha}/feature-evidence.json`
  )
    throw new Error("evidence bundle SHA mismatch");
  exactArray(
    value.bundle_members,
    [
      "feature-evidence.json",
      "requirement-trace.json",
      "test-manifest.json",
      "corpus-manifest.json",
      "state-evidence.json",
      "deployment-evidence.json",
      "reports/T104-quickstart.json",
      "reports/T105-preflight.json",
      "reports/T106-launch-evidence.json",
      "checksums.sha256",
    ],
    "Feature 008 bundle members",
  );
  if (value.checksum_coverage !== "all-bundle-files-except-checksums-file")
    throw new Error("evidence checksum coverage");
  exactArray(
    value.required_route_instances,
    [
      "signed-out-bid-post-capture",
      "signed-out-rank-claim-post-capture",
      "signed-out-listing-post-capture",
      "signed-out-floor-post-capture",
      "signed-out-pause-post-capture",
      "signed-out-slot-confirm-post-capture",
    ],
    "launch route instances",
  );
  const jobs = value.aggregate?.job_results ?? [];
  if (
    value.aggregate?.declared_jobs !== jobs.length ||
    jobs.length === 0 ||
    value.aggregate?.final_result !== "success"
  )
    throw new Error("evidence aggregate cardinality");
  exactArray(
    jobs.map((job) => job.job_id),
    ["feature007-quickstart", "feature007-preflight", "feature007-launch"],
    "evidence job ids",
  );
  if (
    jobs.some(
      (job) =>
        job.result !== "success" ||
        job.attempts !== 1 ||
        job.selected < 1 ||
        job.selected !== job.executed,
    )
  )
    throw new Error("evidence aggregate non-success");
  const mutations = [
    "wrong_sha",
    "wrong_schema",
    "failed",
    "skipped",
    "cancelled",
    "timed_out",
    "absent",
    "pending",
    "retried",
    "missing_report",
    "zero_selected",
    "zero_executed",
    "selected_executed_mismatch",
    "omitted_route",
  ];
  if (mutations.some((name) => value.mutation_results?.[name] !== "rejected"))
    throw new Error("evidence mutation accepted");
}

function applyJsonMutation(value, operations) {
  const output = structuredClone(value);
  for (const operation of operations) {
    const segments = operation.path
      .slice(1)
      .split("/")
      .map((part) => part.replaceAll("~1", "/").replaceAll("~0", "~"));
    const key = segments.pop();
    let parent = output;
    for (const segment of segments) parent = parent[segment];
    if (operation.op === "remove") {
      if (Array.isArray(parent)) parent.splice(Number(key), 1);
      else delete parent[key];
    } else if (operation.op === "replace") {
      parent[key] = operation.value;
    } else {
      throw new Error(`unsupported mutation operation: ${operation.op}`);
    }
  }
  return output;
}

async function requireEvidenceMutationMatrix() {
  const base = await readJson("contracts/examples/feature008-evidence-composition.valid.json");
  const matrix = await readJson(
    "contracts/examples/feature008-evidence-composition.mutations.json",
  );
  const expectedNames = [
    "wrong_sha",
    "wrong_schema",
    "failed",
    "skipped",
    "cancelled",
    "timed_out",
    "absent",
    "pending",
    "retried",
    "missing_report",
    "zero_selected",
    "zero_executed",
    "selected_executed_mismatch",
    "omitted_route",
  ];
  if (
    matrix.matrix_version !== "feature007-feature008-known-bad-v1" ||
    matrix.base_fixture !== "feature008-evidence-composition.valid.json"
  )
    throw new Error("evidence mutation matrix identity");
  exactArray(
    matrix.cases?.map((item) => item.name),
    expectedNames,
    "evidence mutation case names",
  );
  for (const item of matrix.cases) {
    if (item.expected !== "rejected")
      throw new Error(`evidence mutation expectation: ${item.name}`);
    let rejected = false;
    try {
      validateEvidence(applyJsonMutation(base, item.operations));
    } catch {
      rejected = true;
    }
    if (!rejected) throw new Error(`evidence known-bad mutation accepted: ${item.name}`);
  }
  return matrix.cases.length;
}

async function readJson(relative) {
  return JSON.parse(await readFile(path.join(canonicalRoot, relative), "utf8"));
}

async function requireFixturePolarity() {
  const groups = [
    [
      validatePort,
      "contracts/examples/identity-continuation-port.v1.valid.json",
      [
        "contracts/examples/identity-continuation-port.wrong-id.invalid.json",
        "contracts/examples/identity-continuation-port.t075.invalid.json",
        "contracts/examples/identity-continuation-port.signature.invalid.json",
      ],
    ],
    [
      validateRoutes,
      "contracts/examples/identity-write-route-inventory.v2.valid.json",
      [
        "contracts/examples/identity-write-route-inventory.mixed-generation.invalid.json",
        "contracts/examples/identity-write-route-inventory.evidence-upload.invalid.json",
      ],
    ],
    [
      validateAccountEvent,
      "contracts/examples/account-created-source-event.valid.json",
      [
        "contracts/examples/account-created-source-event.missing-id.invalid.json",
        "contracts/examples/account-created-source-event.noncapture.invalid.json",
      ],
    ],
    [
      validateHandleRetirement,
      "contracts/examples/handle-retirement-policy.valid.json",
      ["contracts/examples/handle-retirement-policy.invented-release.invalid.json"],
    ],
    [
      validateEvidence,
      "contracts/examples/feature008-evidence-composition.valid.json",
      [
        "contracts/examples/feature008-evidence-composition.pending.invalid.json",
        "contracts/examples/feature008-evidence-composition.missing-route.invalid.json",
      ],
    ],
  ];
  let negativeControls = 0;
  for (const [validator, validPath, invalidPaths] of groups) {
    validator(await readJson(validPath));
    for (const invalidPath of invalidPaths) {
      let rejected = false;
      try {
        validator(await readJson(invalidPath));
      } catch {
        rejected = true;
      }
      if (!rejected) throw new Error(`negative fixture accepted: ${invalidPath}`);
      negativeControls += 1;
    }
  }
  return negativeControls;
}

function requireGapless(prefix, values, expectedMaximum) {
  const sorted = [...values].sort((left, right) => left - right);
  const expected = Array.from({ length: expectedMaximum }, (_, index) => index + 1);
  if (JSON.stringify(sorted) !== JSON.stringify(expected)) {
    throw new Error(`${prefix} ids are not unique and gapless through ${expectedMaximum}`);
  }
  return sorted.length;
}

async function requireStructureAndTrace() {
  const spec = await readFile(path.join(canonicalRoot, "spec.md"), "utf8");
  const tasks = await readFile(path.join(canonicalRoot, "tasks.md"), "utf8");
  const checklist = await readFile(
    path.join(canonicalRoot, "checklists", "requirements.md"),
    "utf8",
  );
  const ids = (source, expression) =>
    [...source.matchAll(expression)].map((match) => Number(match[1]));
  const fr = requireGapless("FR", ids(spec, /^\s*- \*\*FR-(\d{3})\*\*:/gm), 59);
  const sc = requireGapless("SC", ids(spec, /^\s*- \*\*SC-(\d{3})\*\*:/gm), 19);
  const task = requireGapless("T", ids(tasks, /^\s*- \[ \] T(\d{3})(?:\s|$)/gm), 116);
  const check = requireGapless("CHK", ids(checklist, /^\s*- \[ \] CHK(\d{3})(?:\s|$)/gm), 97);
  const traceRows = [...checklist.matchAll(/^\|\s*((?:FR|SC)-\d{3})\s*\|/gm)].map(
    (match) => match[1],
  );
  const expectedTrace = [
    ...Array.from({ length: 59 }, (_, index) => `FR-${String(index + 1).padStart(3, "0")}`),
    ...Array.from({ length: 19 }, (_, index) => `SC-${String(index + 1).padStart(3, "0")}`),
  ];
  if (JSON.stringify(traceRows) !== JSON.stringify(expectedTrace))
    throw new Error("FR/SC trace rows are not exact, ordered and unique");
  const checked = [...`${spec}\n${tasks}\n${checklist}`.matchAll(/- \[[xX]\]/g)].length;
  if (checked !== 0) throw new Error(`checked markers present: ${checked}`);
  return { fr, sc, task, check, trace: traceRows.length, checked };
}

async function requireRelativeLinks() {
  const markdownFiles = (await walk(canonicalRoot)).filter((relative) => relative.endsWith(".md"));
  let links = 0;
  for (const relative of markdownFiles) {
    const source = await readFile(path.join(canonicalRoot, relative), "utf8");
    for (const match of source.matchAll(/\[[^\]]*\]\(([^)]+)\)/g)) {
      let target = match[1].trim();
      if (target.startsWith("<") && target.endsWith(">")) target = target.slice(1, -1);
      target = target.split("#", 1)[0];
      if (!target || /^(?:https?:|mailto:)/i.test(target)) continue;
      const decoded = decodeURIComponent(target);
      await access(path.resolve(path.dirname(path.join(canonicalRoot, relative)), decoded));
      links += 1;
    }
  }
  return links;
}

async function requireParallelPrimaryDisjointness() {
  const tasks = await readFile(path.join(canonicalRoot, "tasks.md"), "utf8");
  let phase = "before-phase";
  const seen = new Map();
  let parallel = 0;
  for (const line of tasks.split(/\r?\n/)) {
    const phaseMatch = line.match(/^## (Phase[^\r\n]+)/);
    if (phaseMatch) phase = phaseMatch[1];
    const taskMatch = line.match(/^- \[ \] (T\d{3}) .*\[P\]/);
    if (!taskMatch) continue;
    const primary =
      line.match(/Primary artifact:\s*`([^`]+)`/)?.[1] ?? line.match(/`([^`]+)`/)?.[1];
    if (!primary) throw new Error(`${taskMatch[1]} [P] has no exact primary path`);
    const key = `${phase}\u0000${primary}`;
    if (seen.has(key))
      throw new Error(
        `[P] primary collision ${phase}: ${seen.get(key)} and ${taskMatch[1]} -> ${primary}`,
      );
    seen.set(key, taskMatch[1]);
    parallel += 1;
  }
  return parallel;
}

async function requireOpenApiSplit() {
  const publicApi = await readFile(path.join(canonicalRoot, "contracts", "openapi.yaml"), "utf8");
  const internalApi = await readFile(
    path.join(canonicalRoot, "contracts", "openapi-internal.yaml"),
    "utf8",
  );
  const paths = (source) => {
    const block = source.match(/^paths:\r?\n([\s\S]*?)(?=^components:)/m)?.[1] ?? "";
    return [...block.matchAll(/^ {2}(\/[^:]+):/gm)].map((match) => match[1]);
  };
  const publicPaths = paths(publicApi);
  const internalPaths = paths(internalApi);
  const expectedPrivate = [
    "/v1/auth/binding-grant",
    "/v1/auth/inspect",
    "/v1/auth/continuation/status",
    "/v1/auth/continuation/resume",
  ];
  const expectedOperationIds = [
    "createLoginRequestBindingGrant",
    "inspectMagicLink",
    "getIdentityContinuationStatus",
    "resumeIdentityContinuation",
  ];
  const internalOperationIds = [...internalApi.matchAll(/^ {6}operationId:\s*(\S+)\s*$/gm)].map(
    (match) => match[1],
  );
  exactArray(internalPaths, expectedPrivate, "internal OpenAPI paths");
  exactArray(internalOperationIds, expectedOperationIds, "internal OpenAPI operation ids");
  if (publicPaths.some((item) => expectedPrivate.includes(item)))
    throw new Error("private path present in public OpenAPI");
  if (expectedOperationIds.some((item) => publicApi.includes(`operationId: ${item}`)))
    throw new Error("private operation present in public OpenAPI");
  for (const privateSchema of [
    "RequestBindingGrantResponse",
    "InspectLoginIntentRequest",
    "ContinuationAuthorityRequest",
    "ContinuationAuthorityView",
    "LoginIntentInspection",
    "PrivateCallerForbiddenError",
  ]) {
    if (publicApi.match(new RegExp(`^    ${privateSchema}:`, "m")))
      throw new Error(`private schema present in public OpenAPI: ${privateSchema}`);
  }
  if (!internalApi.includes("url: http://ever-now-api-internal"))
    throw new Error("internal OpenAPI server drift");
  return { public: publicPaths.length, internal: internalPaths.length, intersection: 0 };
}

await requireCanonicalDiscoveryAndKnownBadControl();
const negativeControls = await requireFixturePolarity();
const evidenceMutationControls = await requireEvidenceMutationMatrix();
const structure = await requireStructureAndTrace();
const relativeLinks = await requireRelativeLinks();
const parallelPrimaryPaths = await requireParallelPrimaryDisjointness();
const openapiPaths = await requireOpenApiSplit();
const parity = await requireGeneratedLegacyPackage();
console.log(
  JSON.stringify(
    {
      canonical_package: `specs/${featureId}`,
      legacy_mirror: `.specify/specs/${featureId}`,
      files: parity.files,
      fingerprint: parity.fingerprint,
      legacy_projected_files: parity.projected_files,
      canonical_discovery_known_bad: "rejected",
      semantic_negative_controls: negativeControls,
      evidence_mutation_controls: evidenceMutationControls,
      structure,
      relative_links: relativeLinks,
      parallel_primary_paths: parallelPrimaryPaths,
      openapi_paths: openapiPaths,
      parity: "generated-legacy-drift-guard",
    },
    null,
    2,
  ),
);
