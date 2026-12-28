#!/usr/bin/env node

import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const featureDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const read = (name) => readFileSync(join(featureDir, name), "utf8");
const spec = read("spec.md");
const tasks = read("tasks.md");
const checklist = read("checklists/requirements.md");
const trace = read("traceability.md");
const dataModel = read("data-model.md");
const research = read("research.md");
const openapi = read("contracts/openapi.yaml");
const index = readFileSync(resolve(featureDir, "..", "README.md"), "utf8");
const failures = [];

function collect(content, regex) {
  return [...content.matchAll(regex)].map((match) => match[1]);
}

function expectedIds(prefix, count) {
  return Array.from(
    { length: count },
    (_, index) => `${prefix}${String(index + 1).padStart(3, "0")}`,
  );
}

function assertDefinitions(label, actual, prefix, count) {
  const expected = expectedIds(prefix, count);
  const duplicates = [...new Set(actual.filter((id, index) => actual.indexOf(id) !== index))];
  if (duplicates.length) failures.push(`${label}: duplicate definitions: ${duplicates.join(", ")}`);
  const missing = expected.filter((id) => !actual.includes(id));
  const extra = [...new Set(actual)].filter((id) => !expected.includes(id));
  if (missing.length) failures.push(`${label}: missing definitions: ${missing.join(", ")}`);
  if (extra.length) failures.push(`${label}: orphan definitions: ${extra.join(", ")}`);
  if (actual.length !== expected.length || actual.some((id, index) => id !== expected[index])) {
    failures.push(
      `${label}: definitions must occur once in exact ${expected[0]}..${expected.at(-1)} order`,
    );
  }
  return expected;
}

function assertTraceRows(label, rows, expected) {
  const duplicates = [...new Set(rows.filter((id, index) => rows.indexOf(id) !== index))];
  const missing = expected.filter((id) => !rows.includes(id));
  const orphan = [...new Set(rows)].filter((id) => !expected.includes(id));
  if (duplicates.length) failures.push(`${label}: duplicate trace rows: ${duplicates.join(", ")}`);
  if (missing.length) failures.push(`${label}: missing trace rows: ${missing.join(", ")}`);
  if (orphan.length) failures.push(`${label}: orphan trace rows: ${orphan.join(", ")}`);
  if (rows.length !== expected.length || rows.some((id, index) => id !== expected[index])) {
    failures.push(`${label}: trace rows must occur once in definition order`);
  }
}

const frExpected = assertDefinitions("FR", collect(spec, /^- \*\*(FR-\d{3})\*\*:/gm), "FR-", 78);
const scExpected = assertDefinitions("SC", collect(spec, /^- \*\*(SC-\d{3})\*\*:/gm), "SC-", 34);
const taskExpected = assertDefinitions(
  "Task",
  collect(tasks, /^- \[[ x]\] (T\d{3})\b/gm),
  "T",
  134,
);
const checklistExpected = assertDefinitions(
  "Checklist",
  collect(checklist, /^- \[[ x]\] (CHK\d{3})\b/gm),
  "CHK",
  92,
);

const oqExpected = Array.from(
  { length: 15 },
  (_, index) => `OQ-PR-${String(index + 1).padStart(2, "0")}`,
);
const oqDefinitions = collect(spec, /^\| \*\*(OQ-PR-\d{2})\*\* \|/gm);
if (new Set(oqDefinitions).size !== oqDefinitions.length) {
  failures.push("OQ: duplicate definitions");
}
for (const id of oqExpected) {
  if (!oqDefinitions.includes(id)) failures.push(`OQ: missing definition ${id}`);
  if (!trace.includes(`| ${id} |`) && !trace.includes(`| ${id} (resolved) |`)) {
    failures.push(`OQ: missing trace gate ${id}`);
  }
  if (!tasks.includes(id)) failures.push(`OQ: missing task reference ${id}`);
}
for (const id of oqDefinitions) {
  if (!oqExpected.includes(id)) failures.push(`OQ: orphan definition ${id}`);
}

const userStories = collect(spec, /^### User Story (\d+)\b/gm).map((value) => `US${value}`);
const expectedStories = Array.from({ length: 8 }, (_, index) => `US${index + 1}`);
if (userStories.join(",") !== expectedStories.join(",")) {
  failures.push(
    `US: expected ${expectedStories.join(", ")} once in order; got ${userStories.join(", ")}`,
  );
}
const independentTests = collect(spec, /^\*\*(Independent Test)\*\*:/gm);
if (independentTests.length !== expectedStories.length) {
  failures.push(
    `US: expected 8 explicit Independent Test sections; got ${independentTests.length}`,
  );
}
function expandTaskReferenceCell(cell) {
  const ids = new Set();
  for (const rawPart of cell.replace(/[–—]/g, "-").split(",")) {
    const part = rawPart.trim();
    const match = part.match(/^T(\d{3})(?:\s*-\s*T?(\d{3}))?$/);
    if (!match) {
      failures.push(`US closure: invalid task reference ${part}`);
      continue;
    }
    const start = Number(match[1]);
    const end = match[2] ? Number(match[2]) : start;
    if (end < start || start < 1 || end > 134) {
      failures.push(`US closure: invalid task range ${part}`);
      continue;
    }
    for (let value = start; value <= end; value += 1) {
      ids.add(`T${String(value).padStart(3, "0")}`);
    }
  }
  return [...ids].sort();
}

const expectedClosures = {
  US1: ["T028, T058, T062–T073", "T124, T127"],
  US2: ["T061, T074–T076", "T126, T131"],
  US3: ["T047, T050, T075, T077–T078, T080–T087", "T126–T129"],
  US4: ["T041, T053, T088–T094, T096–T101", "T125, T127, T130"],
  US5: ["T050, T102–T105", "T132–T134"],
  US6: ["T044, T047, T106–T109", "T126"],
  US7: ["T110–T117", "T124, T127"],
  US8: ["T048, T052, T118–T123", "T124, T132–T134"],
};
const closureRows = [...tasks.matchAll(/^\| (US\d) [^|]+\| ([^|]+)\| ([^|]+)\|$/gm)];
for (const id of expectedStories) {
  const matchingRows = closureRows.filter((match) => match[1] === id);
  if (matchingRows.length !== 1) {
    failures.push(`US: expected one independent closure row for ${id}; got ${matchingRows.length}`);
  } else {
    const actualFunctional = expandTaskReferenceCell(matchingRows[0][2]);
    const actualRelease = expandTaskReferenceCell(matchingRows[0][3]);
    const expectedFunctional = expandTaskReferenceCell(expectedClosures[id][0]);
    const expectedRelease = expandTaskReferenceCell(expectedClosures[id][1]);
    if (actualFunctional.join(",") !== expectedFunctional.join(",")) {
      failures.push(`US closure: ${id} functional task set drifted`);
    }
    if (actualRelease.join(",") !== expectedRelease.join(",")) {
      failures.push(`US closure: ${id} release-escalation task set drifted`);
    }
  }
  if (!trace.match(new RegExp(`^\\| ${id} \\|`, "m"))) {
    failures.push(`US: missing journey trace row ${id}`);
  }
}

assertTraceRows("FR", collect(trace, /^\|\s*(FR-\d{3})\s*\|/gm), frExpected);
assertTraceRows("SC", collect(trace, /^\|\s*(SC-\d{3})\s*\|/gm), scExpected);

const normalizedTrace = trace.replace(/[–—]/g, "-");
const tracedTasks = new Set(collect(normalizedTrace, /\b(T\d{3})\b/g));
for (const match of normalizedTrace.matchAll(/\bT(\d{3})\s*-\s*T?(\d{3})\b/g)) {
  const start = Number(match[1]);
  const end = Number(match[2]);
  if (end < start || end - start > 500) {
    failures.push(`Task trace: invalid range ${match[0]}`);
    continue;
  }
  for (let value = start; value <= end; value += 1) {
    tracedTasks.add(`T${String(value).padStart(3, "0")}`);
  }
}

const missingTaskTrace = taskExpected.filter((id) => !tracedTasks.has(id));
const orphanTaskTrace = [...tracedTasks].filter((id) => !taskExpected.includes(id)).sort();
if (missingTaskTrace.length)
  failures.push(`Task trace: unreferenced tasks: ${missingTaskTrace.join(", ")}`);
if (orphanTaskTrace.length)
  failures.push(`Task trace: nonexistent tasks: ${orphanTaskTrace.join(", ")}`);

const taskDocumentLines = tasks.split(/\r?\n/);
const taskLines = tasks.match(/^- \[[ x]\] T\d{3}\b.*$/gm) ?? [];
for (const line of taskLines) {
  if (!/`[^`]*(?:\/|\\|\.md|\.rs|\.ts|\.tsx|\.mjs|\.json|\.yaml|\.yml|\.sql)[^`]*`/.test(line)) {
    failures.push(`Task path: no literal source/test/document path in ${line.slice(0, 18)}`);
  }
}
for (let index = 0; index < taskDocumentLines.length; index += 1) {
  if (!/^- \[[ x]\] T\d{3}\b/.test(taskDocumentLines[index])) continue;
  let sawBlankLine = false;
  for (let cursor = index + 1; cursor < taskDocumentLines.length; cursor += 1) {
    const candidate = taskDocumentLines[cursor];
    if (candidate.trim() === "") {
      sawBlankLine = true;
      continue;
    }
    if (
      /^- \[[ x]\] T\d{3}\b/.test(candidate) ||
      /^#{2,3} /.test(candidate) ||
      (sawBlankLine && /^\*\*(?:Goal|Independent Test|Checkpoint)\*\*:/.test(candidate))
    ) {
      break;
    }
    failures.push(
      `Task identity: multiline or lazy checkbox continuation is forbidden after ${taskDocumentLines[index].match(/T\d{3}/)[0]}`,
    );
    break;
  }
}

const expectedPhases = [
  ["## Phase 1: Accounting, analysis and approval gates", 1, 18, null],
  ["## Phase 2: Immutable RED controls and shared foundation", 19, 61, null],
  [
    "## Phase 3: User Story 1 - A money-backed action survives every crash boundary (Priority: P1)",
    62,
    73,
    "US1",
  ],
  [
    "## Phase 4: User Story 2 - Customer action and browser return never forge payment success (Priority: P1)",
    74,
    76,
    "US2",
  ],
  [
    "## Phase 5: User Story 3 - Webhooks and polling converge on the same verified fact (Priority: P1)",
    77,
    87,
    "US3",
  ],
  [
    "## Phase 6: User Story 4 - Refunds, seller transfers and payouts remain truthful (Priority: P1)",
    88,
    101,
    "US4",
  ],
  [
    "## Phase 7: User Story 5 - Rail and merchant-entity changes never rewrite history (Priority: P1)",
    102,
    105,
    "US5",
  ],
  [
    "## Phase 8: User Story 6 - Finance can operate breaks without inventing money facts (Priority: P2)",
    106,
    109,
    "US6",
  ],
  [
    "## Phase 9: User Story 7 - An agent spends only inside its operator's mandate (Priority: P1)",
    110,
    117,
    "US7",
  ],
  [
    "## Phase 10: User Story 8 - A self-hoster can prove the rail without accidental live money (Priority: P1)",
    118,
    123,
    "US8",
  ],
  ["## Phase 11: Cross-story release and evidence gates", 124, 134, null],
];
const dependencyHeading = "## Dependencies and parallel ownership";
if (taskDocumentLines.filter((line) => line === dependencyHeading).length !== 1) {
  failures.push("Task phase: dependency heading must occur exactly once");
}
for (let index = 0; index < expectedPhases.length; index += 1) {
  const [heading, first, last, story] = expectedPhases[index];
  const headingIndexes = taskDocumentLines
    .map((line, lineIndex) => (line === heading ? lineIndex : -1))
    .filter((lineIndex) => lineIndex >= 0);
  const start = headingIndexes[0] ?? -1;
  const nextHeading =
    index + 1 < expectedPhases.length ? expectedPhases[index + 1][0] : dependencyHeading;
  const next = taskDocumentLines.findIndex((line) => line === nextHeading);
  if (headingIndexes.length !== 1) {
    failures.push(`Task phase: ${heading} must occur exactly once; got ${headingIndexes.length}`);
  }
  if (start < 0 || next < 0 || next <= start) {
    failures.push(`Task phase: missing or out-of-order ${heading}`);
    continue;
  }
  const sectionLines = taskDocumentLines.slice(start, next);
  const phaseLines = sectionLines.filter((line) => /^- \[[ x]\] T\d{3}\b/.test(line));
  const actual = phaseLines.map((line) => line.match(/^- \[[ x]\] (T\d{3})\b/)[1]);
  const expected = Array.from(
    { length: last - first + 1 },
    (_, offset) => `T${String(first + offset).padStart(3, "0")}`,
  );
  if (actual.join(",") !== expected.join(",")) {
    failures.push(`Task phase: ${heading} must contain exactly ${expected[0]}..${expected.at(-1)}`);
  }
  for (const line of phaseLines) {
    const actualStory = line.match(/\[(US\d+)\]/)?.[1] ?? null;
    if (actualStory !== story) {
      failures.push(
        `Task story: ${line.slice(6, 10)} expected ${story ?? "no story tag"}, got ${actualStory ?? "none"}`,
      );
    }
  }
  const checkpointIndexes = sectionLines
    .map((line, lineIndex) => (line.startsWith("**Checkpoint**:") ? lineIndex : -1))
    .filter((lineIndex) => lineIndex >= 0);
  if (checkpointIndexes.length !== 1) {
    failures.push(`Task phase: ${heading} must contain exactly one Checkpoint`);
  }
  if (story) {
    const storyNumber = Number(story.slice(2));
    const goalIndexes = sectionLines
      .map((line, lineIndex) => (line.startsWith("**Goal**:") ? lineIndex : -1))
      .filter((lineIndex) => lineIndex >= 0);
    const testIndexes = sectionLines
      .map((line, lineIndex) => (line.startsWith("**Independent Test**:") ? lineIndex : -1))
      .filter((lineIndex) => lineIndex >= 0);
    const testsHeading = `### Tests for User Story ${storyNumber}`;
    const implementationHeading = `### Implementation for User Story ${storyNumber}`;
    const testsHeadingIndexes = sectionLines
      .map((line, lineIndex) => (line === testsHeading ? lineIndex : -1))
      .filter((lineIndex) => lineIndex >= 0);
    const implementationHeadingIndexes = sectionLines
      .map((line, lineIndex) => (line === implementationHeading ? lineIndex : -1))
      .filter((lineIndex) => lineIndex >= 0);
    if (
      goalIndexes.length !== 1 ||
      testIndexes.length !== 1 ||
      testsHeadingIndexes.length !== 1 ||
      implementationHeadingIndexes.length !== 1
    ) {
      failures.push(
        `Task story: ${story} requires exactly one Goal, Independent Test, Tests and Implementation anchor`,
      );
    } else if (
      !(
        goalIndexes[0] < testIndexes[0] &&
        testIndexes[0] < testsHeadingIndexes[0] &&
        testsHeadingIndexes[0] < implementationHeadingIndexes[0] &&
        implementationHeadingIndexes[0] < checkpointIndexes[0]
      )
    ) {
      failures.push(`Task story: ${story} anchors are out of order`);
    }
    if (story === "US7") {
      const prerequisite = `### Prerequisite for User Story ${storyNumber}`;
      const prerequisiteIndexes = sectionLines
        .map((line, lineIndex) => (line === prerequisite ? lineIndex : -1))
        .filter((lineIndex) => lineIndex >= 0);
      if (
        prerequisiteIndexes.length !== 1 ||
        !(
          testIndexes[0] < prerequisiteIndexes[0] && prerequisiteIndexes[0] < testsHeadingIndexes[0]
        )
      ) {
        failures.push("Task story: US7 requires the Draft 009 prerequisite before its tests");
      }
    }
  } else if (
    sectionLines.some(
      (line) =>
        /^\*\*(?:Goal|Independent Test)\*\*:/.test(line) ||
        /^### (?:Prerequisite|Tests|Implementation) for User Story \d+$/.test(line),
    )
  ) {
    failures.push(`Task phase: non-story phase ${heading} contains a story-only anchor`);
  }
}

function renderTraceByTaskIdentity(identityById) {
  const placeholders = [];
  let rendered = trace.replace(/T(\d{3})\s*[–—-]\s*T?(\d{3})/g, (_match, rawStart, rawEnd) => {
    const identities = [];
    for (let value = Number(rawStart); value <= Number(rawEnd); value += 1) {
      const id = `T${String(value).padStart(3, "0")}`;
      if (!identityById.has(id)) throw new Error(`semantic trace references missing ${id}`);
      identities.push(`I:${identityById.get(id)}`);
    }
    const placeholder = `@@IDENTITY_RANGE_${placeholders.length}@@`;
    placeholders.push(identities.join(","));
    return placeholder;
  });
  rendered = rendered.replace(/\bT\d{3}\b/g, (id) => {
    if (!identityById.has(id)) throw new Error(`semantic trace references missing ${id}`);
    return `I:${identityById.get(id)}`;
  });
  rendered = rendered.replace(
    /@@IDENTITY_RANGE_(\d+)@@/g,
    (_match, index) => placeholders[Number(index)],
  );
  return rendered
    .split(/\r?\n/)
    .filter((line) => line.includes("I:"))
    .map((line) => line.replace(/\s+/g, " ").trim())
    .join("\n");
}

const taskIdentityById = new Map(
  taskLines.map((line) => {
    const id = line.match(/^- \[[ x]\] (T\d{3})\b/)[1];
    const semanticText = line
      .replace(/^- \[[ x]\] T\d{3}\s*/, "")
      .replace(/\s+/g, " ")
      .trim();
    return [id, createHash("sha256").update(semanticText).digest("hex").slice(0, 20)];
  }),
);
const semanticTraceDigest = createHash("sha256")
  .update(renderTraceByTaskIdentity(taskIdentityById))
  .digest("hex");
// Refreshed when task lines changed wording only; with the previous wording restored the previous
// digest (266dfa1d…) returns.
const expectedSemanticTraceDigest =
  "b63f9346958541dd0cf1439f014c762cbdf2d2d3261bb0daff7d4bc12e59d5a7";
if (semanticTraceDigest !== expectedSemanticTraceDigest) {
  failures.push(
    `Task trace: semantic identity digest drifted; remap requirement/gate/RED references, then deliberately refresh the reviewed digest (got ${semanticTraceDigest})`,
  );
}
const mutatedTaskIdentityById = new Map(taskIdentityById);
const task019Identity = mutatedTaskIdentityById.get("T019");
mutatedTaskIdentityById.set("T019", mutatedTaskIdentityById.get("T020"));
mutatedTaskIdentityById.set("T020", task019Identity);
const mutationDigest = createHash("sha256")
  .update(renderTraceByTaskIdentity(mutatedTaskIdentityById))
  .digest("hex");
if (mutationDigest === semanticTraceDigest) {
  failures.push("Task trace: semantic identity mutation control did not detect an ID swap");
}

const expectedOperations = [
  "getPaymentOperation",
  "resumePaymentOperationInspection",
  "receiveStripeNotification",
  "listPaymentBreaks",
  "retryPaymentBreakInspection",
  "createPaymentReconciliationRun",
  "getPaymentReconciliationRun",
];
const actualOperations = collect(openapi, /^\s+operationId:\s*(\S+)\s*$/gm);
if (actualOperations.join(",") !== expectedOperations.join(",")) {
  failures.push(`OpenAPI: operation ids drifted: ${actualOperations.join(", ")}`);
}
if (!openapi.includes("/p/payments-stripe/{platform_entity}/notifications:")) {
  failures.push("OpenAPI: canonical provider notification route is missing");
}
if (
  openapi.includes("/p/payments-stripe/{entity}/notifications:") ||
  tasks.includes("/p/payments-stripe/{entity}/notifications")
) {
  failures.push("OpenAPI: stale {entity} notification route remains");
}
if (
  !openapi.includes("NotificationAcknowledgement:") ||
  !openapi.includes("required: [disposition]")
) {
  failures.push("OpenAPI: NotificationAcknowledgement/disposition contract is missing");
}
if (/^\s+NotificationReceipt:/m.test(openapi)) {
  failures.push("OpenAPI: persisted NotificationReceipt name is reused for HTTP acknowledgement");
}
if (
  !dataModel.includes("`processing_status`") ||
  !dataModel.includes("NotificationAcknowledgement")
) {
  failures.push(
    "Data model: persisted processing lifecycle and HTTP acknowledgement are not distinct",
  );
}
if (openapi.includes("additionalProperties: true")) {
  failures.push("OpenAPI: arbitrary response/schema properties remain allowed");
}
if (!openapi.match(/Problem:\s*\n\s+type: object\s*\n\s+additionalProperties: false/)) {
  failures.push("OpenAPI: Problem must be a closed object");
}
if (!openapi.includes("const: 'private, no-store'")) {
  failures.push("OpenAPI: no-store header contract is missing");
}

if (!index.includes("[`010-durable-payment-rail`](010-durable-payment-rail/)")) {
  failures.push("Spec index: 010 row is missing");
}
for (const range of [
  "FR-001–FR-020",
  "FR-021–FR-025",
  "FR-026–FR-040",
  "FR-041–FR-046",
  "FR-047–FR-054",
  "FR-055–FR-063",
  "FR-064–FR-068",
  "FR-069–FR-073",
  "FR-074–FR-078",
]) {
  if (!trace.includes(`| ${range} |`)) failures.push(`Authority: missing mapping ${range}`);
}
if (!trace.includes("D15/D19") || !trace.includes("OQ-PR-15")) {
  failures.push("Authority: later year deferral/per-minute contradiction mapping is missing");
}
const d36Corpus = `${spec}\n${research}\n${dataModel}\n${tasks}\n${trace}`;
if (
  /D36[^\n]*(?:auction opening|open no earlier)/i.test(d36Corpus) ||
  /hold-lane open\/admission\s+cannot precede slot start by more than one slot duration/i.test(
    d36Corpus,
  ) ||
  /hold-lane auction would open more than one slot duration before its slot under D36/i.test(
    d36Corpus,
  )
) {
  failures.push(
    "Authority: D36 lead ceiling is conflated with the independent auction/hold horizon",
  );
}
if (
  !spec.includes("D36's configured `max_lead_time` MUST be no") ||
  !spec.includes(
    "every purchase\n  surface MUST freeze and disclose the resulting concrete slot start/end",
  ) ||
  !dataModel.includes("`working_availability_version`")
) {
  failures.push(
    "Authority: D36 configured-lead, working-availability and concrete-disclosure proof is incomplete",
  );
}
if (
  !spec.includes("D55's separate $5 rank-entry policy") ||
  !dataModel.includes("`rank_entry_policy_id/version`") ||
  !tasks.includes("D55's separate $5 USD rank-entry policy")
) {
  failures.push("Authority: D55 separate $5 USD rank-entry policy is not preserved end to end");
}
if (
  !dataModel.includes("`refund`, `alternative_refund`, `transfer`") ||
  !openapi.match(/OperationKind:[\s\S]*?- alternative_refund\n\s+OperationState:/) ||
  !spec.includes("provider-verified beneficiary/destination binding") ||
  !tasks.includes("selected bank-push provider/rail/corridor")
) {
  failures.push(
    "Alternative refund: operation kind, selected-provider gate, hosted beneficiary or contract parity is incomplete",
  );
}
if (
  !dataModel.includes("`reserved|provisional|settled|released|reversed`") ||
  !dataModel.includes("Provider principal debit/reversal and fee debit are separate") ||
  !dataModel.includes("`rail:platform` | non-posting reporting group") ||
  !spec.includes("not already posted at initiation")
) {
  failures.push(
    "Accounting: reversible reimbursement budget or once-only provider-position posting is incomplete",
  );
}
if (tasks.includes("`tests/stripe_outcomes.rs`") || tasks.includes("`payment_migration.rs`")) {
  failures.push("Task path: stale non-exact review path remains");
}
if (!tasks.includes("OQ-PR-01..15")) {
  failures.push("Approval gate: trace-validator task does not cover all fifteen OQs");
}

const evidenceSchema = resolve(
  featureDir,
  "..",
  "008-mvp-verification-gates",
  "contracts",
  "feature-evidence.schema.json",
);
if (!existsSync(evidenceSchema))
  failures.push("Dependency: Draft 008 feature-evidence.schema.json is missing");
if (tasks.includes("evidence-bundle.schema.json"))
  failures.push("Dependency: stale Draft 008 evidence schema path remains");
// The dependency is checked as it stands: spec 009 is present in this tree, and T110 consumes the
// D110 genesis design doc. Losing either fails.
const task110 = tasks.match(/^- \[[ x]\] T110\b.*$/m)?.[0] ?? "";
if (!existsSync(resolve(featureDir, "..", "009-seller-activation", "spec.md"))) {
  failures.push("Dependency: spec 009 is missing from this tree");
}
if (!task110.includes("`docs/architecture/agent-genesis.md`")) {
  failures.push("Dependency: T110 no longer consumes the D110 genesis design");
}

/**
 * D110 agent genesis. The amendment is numbered apart (GEN-FR, OQ-GEN, GEN-T) so the
 * reviewed T001–T134 identities above stay fixed, which means none of the checks above can see it.
 * These hold the lane's acceptance: every genesis requirement names a task, every task names a test
 * path, every requirement and gate reaches the design doc's traceability table, the filed rulings are
 * cited by id, and the D98 §2 ceiling stays recorded as open.
 */
const GENESIS_REQUIREMENTS = 25;
const GENESIS_GATES = 7;
const GENESIS_TASKS = 12;
const FILED_RULINGS = ["D110", "D96", "D98", "D93", "D83"];

function genesisIds(prefix, count) {
  return Array.from(
    { length: count },
    (_, index) => `${prefix}${String(index + 1).padStart(2, "0")}`,
  );
}

function checkGenesis(specText, tasksText, docText) {
  const problems = [];
  const sameOrder = (label, actual, expected) => {
    if (actual.join(",") !== expected.join(",")) {
      problems.push(
        `Genesis: ${label} must be ${expected[0]}..${expected.at(-1)} once, in order; got ${actual.join(", ") || "none"}`,
      );
    }
  };

  const requirementIds = genesisIds("GEN-FR-", GENESIS_REQUIREMENTS);
  const gateIds = genesisIds("OQ-GEN-", GENESIS_GATES);
  const taskIds = genesisIds("GEN-T", GENESIS_TASKS);
  sameOrder("requirements", collect(specText, /^- \*\*(GEN-FR-\d{2})\*\*:/gm), requirementIds);
  sameOrder("approval gates", collect(specText, /^\| \*\*(OQ-GEN-\d{2})\*\* \|/gm), gateIds);
  sameOrder("tasks", collect(tasksText, /^- \[[ x]\] (GEN-T\d{2})\b/gm), taskIds);

  const specLines = specText.split(/\r?\n/);
  for (const id of requirementIds) {
    const start = specLines.findIndex((line) => line.startsWith(`- **${id}**:`));
    if (start < 0) continue;
    let end = start + 1;
    while (end < specLines.length && specLines[end].startsWith("  ")) end += 1;
    const block = specLines.slice(start, end).join("\n");
    const named = [...new Set(collect(block, /\b(GEN-T\d{2})\b/g))];
    if (named.length === 0) problems.push(`Genesis: ${id} names no GEN-T task`);
    for (const task of named) {
      if (!taskIds.includes(task)) problems.push(`Genesis: ${id} names nonexistent ${task}`);
    }
    for (const gate of collect(block, /Blocked on (OQ-GEN-\d{2})/g)) {
      if (!gateIds.includes(gate))
        problems.push(`Genesis: ${id} is blocked on nonexistent ${gate}`);
    }
    if (!tasksText.match(new RegExp(`^- \\[[ x]\\] GEN-T\\d{2}\\b.*\\b${id}\\b`, "m"))) {
      problems.push(`Genesis: no GEN-T task line claims ${id}`);
    }
    // The row must START with the id: the id also appears inside other tables of the doc, and a
    // substring match passed with the traceability row deleted.
    const row = docText.match(new RegExp(`^\\| ${id} .*$`, "m"))?.[0];
    if (!row) {
      problems.push(`Genesis: ${id} has no row in the design doc's traceability table`);
    } else if (
      !/`[^`]*(?:\/tests\/[^`]*\.rs|\.test\.ts|\.spec\.ts)`/.test(row) &&
      !row.includes("Recorded live check")
    ) {
      problems.push(`Genesis: ${id}'s traceability row names no test file`);
    }
  }

  for (const line of tasksText.match(/^- \[[ x]\] GEN-T\d{2}\b.*$/gm) ?? []) {
    if (!/`[^`]*\/[^`]*`/.test(line)) {
      problems.push(`Genesis: ${line.match(/GEN-T\d{2}/)[0]} names no literal path`);
    }
  }
  for (const gate of gateIds) {
    if (!docText.includes(gate)) problems.push(`Genesis: ${gate} is absent from the design doc`);
  }

  const ceilingRow = specText.match(/^\| \*\*OQ-GEN-05\*\* \|.*$/m)?.[0] ?? "";
  if (!ceilingRow.includes("D98 §2") || !ceilingRow.includes("**Open.**")) {
    problems.push("Genesis: the D98 §2 ceiling is no longer recorded as open (OQ-GEN-05)");
  }
  for (const filed of FILED_RULINGS) {
    if (!new RegExp(`^\\| ${filed}\\b`, "m").test(specText))
      problems.push(`Genesis: the spec's authority table has no row for ${filed}`);
  }
  if (!new RegExp(`\\*\\*Rulings\\.\\*\\* ${FILED_RULINGS[0]}\\b`).test(docText)) {
    problems.push(`Genesis: the design doc does not cite ${FILED_RULINGS[0]} among its rulings`);
  }
  return problems;
}

/**
 * Postures pinned against drift. Each would quietly decide an open gate or describe code that does
 * not exist, and none of the checks above could see it, because every id would still resolve:
 *
 * - the hosted fallback route refuses a genesis checkout (it needs no session or binding and hands
 *   out a rail URL anyone can pay, so it would let the preparer choose limits someone else pays for)
 * - genesis is withheld from payers until OQ-GEN-01, -02, -03, -05 and -07 are ruled and GEN-T12 is
 *   built (the D98 §2 ceiling had been left out)
 * - no build of prepare that accepts limits is neutral about a half-filled pair, so GEN-T03 and
 *   GEN-T05 are held unmerged until OQ-GEN-02 is ruled
 * - no claim expires, paid or unpaid, until OQ-GEN-03 is ruled (a 24 h unpaid window had been an
 *   "engineering default")
 * - an existing or activated address is refused by prepare's existing `409`s before the rail, and the
 *   claim stays `bound` (the text had described a charge-then-refund that ordinary requests never reach)
 * - the redelivery test redeems between the replays and has a red control on the claim's own guard
 *   (as first named it could not fail: webhooks never mint keys)
 */
const GO_LIVE_GATES = ["OQ-GEN-01", "OQ-GEN-02", "OQ-GEN-03", "OQ-GEN-05", "OQ-GEN-07"];

function requirementBlock(specText, id) {
  const lines = specText.split(/\r?\n/);
  const start = lines.findIndex((line) => line.startsWith(`- **${id}**:`));
  if (start < 0) return "";
  let end = start + 1;
  while (end < lines.length && lines[end].startsWith("  ")) end += 1;
  return lines.slice(start, end).join(" ").replace(/\s+/g, " ");
}

function checkGenesisPostures(specText, tasksText, docText) {
  const problems = [];
  const flat = (text) => text.replace(/\s+/g, " ");
  const taskLine = (id) => tasksText.match(new RegExp(`^- \\[[ x]\\] ${id}\\b.*$`, "m"))?.[0] ?? "";
  const specRow = (id) =>
    specText.match(new RegExp(`^\\| \\*\\*${id}\\*\\* \\|.*$`, "m"))?.[0] ?? "";
  const docRow = (id) => docText.match(new RegExp(`^\\| ${id} .*$`, "m"))?.[0] ?? "";

  // Go-live: every sentence that withholds genesis from payers until several gates "are ruled" must
  // name all five and GEN-T12, and each of the three documents must carry one.
  for (const [label, text] of [
    ["spec", specText],
    ["tasks", tasksText],
    ["design doc", docText],
  ]) {
    const sentences = [...flat(text).matchAll(/offered to payers([^|.]*?)\bare ruled\b([^|.]*)/g)];
    let complete = 0;
    for (const [sentence] of sentences) {
      const named = new Set(sentence.match(/OQ-GEN-\d{2}/g) ?? []);
      if (named.size < 2) continue;
      const missing = GO_LIVE_GATES.filter((gate) => !named.has(gate));
      if (!sentence.includes("GEN-T12")) missing.push("GEN-T12 built");
      if (missing.length) {
        problems.push(
          `Genesis go-live: the ${label} offers genesis to payers without ${missing.join(", ")}`,
        );
      } else {
        complete += 1;
      }
    }
    if (complete === 0) {
      problems.push(
        `Genesis go-live: the ${label} names no complete go-live condition (${GO_LIVE_GATES.join(", ")}, GEN-T12)`,
      );
    }
  }

  // The hosted fallback refuses a genesis checkout while OQ-GEN-01 is open.
  const fr04 = requirementBlock(specText, "GEN-FR-04");
  if (
    !fr04.includes("`POST /v1/checkout/sessions`") ||
    !fr04.includes("`409`") ||
    !fr04.includes("OQ-GEN-01")
  ) {
    problems.push(
      "Genesis hosted fallback: GEN-FR-04 no longer requires the fallback route to refuse a genesis checkout",
    );
  }
  const t03 = taskLine("GEN-T03");
  const fr04Row = docRow("GEN-FR-04");
  for (const test of [
    "hosted_fallback_refuses_a_genesis_checkout_before_the_rail",
    "hosted_fallback_still_serves_a_plain_activation",
  ]) {
    if (!t03.includes(`\`${test}\``) || !fr04Row.includes(`\`${test}\``)) {
      problems.push(
        `Genesis hosted fallback: ${test} is not named by both GEN-T03 and the GEN-FR-04 row`,
      );
    }
  }
  if (!t03.includes("`crates/checkout/src/sessions.rs`")) {
    problems.push(
      "Genesis hosted fallback: GEN-T03 no longer changes `crates/checkout/src/sessions.rs`",
    );
  }
  if (!/^\| T20 \|.*POST \/v1\/checkout\/sessions/m.test(docText)) {
    problems.push(
      "Genesis hosted fallback: the design doc's threat model has no T20 row for the fallback route",
    );
  }

  // OQ-GEN-02 has no neutral build: the lanes that accept limits are held unmerged.
  for (const id of ["GEN-T03", "GEN-T05"]) {
    if (!taskLine(id).includes("held unmerged until OQ-GEN-02 is ruled")) {
      problems.push(`Genesis OQ-GEN-02: ${id} is no longer held unmerged until OQ-GEN-02 is ruled`);
    }
  }
  if (
    !specRow("OQ-GEN-02").includes("held unmerged") ||
    /neither payment handling is merged/i.test(specText) ||
    /Neither handling of the payment is merged/i.test(docText)
  ) {
    problems.push(
      "Genesis OQ-GEN-02: the posture claims a neutral build instead of holding GEN-T03 and GEN-T05",
    );
  }

  // OQ-GEN-03: no claim expires, paid or unpaid.
  const fr21 = requirementBlock(specText, "GEN-FR-21");
  if (!fr21.includes("Blocked on OQ-GEN-03") || /Engineering default|24 h/.test(fr21)) {
    problems.push("Genesis OQ-GEN-03: GEN-FR-21 builds a claim expiry before OQ-GEN-03 is ruled");
  }
  // The QUESTION cell, not the whole row: the row also cites spec 009's unpaid activation intent.
  const question = (row) => row.split(" | ")[1] ?? "";
  const docGateRow = docText.match(/^\| \*\*OQ-GEN-03\*\* \|.*$/m)?.[0] ?? "";
  if (
    !question(specRow("OQ-GEN-03")).includes("unpaid") ||
    !question(docGateRow).includes("unpaid")
  ) {
    problems.push(
      "Genesis OQ-GEN-03: the gate no longer asks about unpaid claims as well as paid ones",
    );
  }
  const t01 = taskLine("GEN-T01");
  if (
    !t01.includes("with no `expired` state") ||
    /unpaid_claim_expires_after_the_window/.test(t01)
  ) {
    problems.push(
      "Genesis OQ-GEN-03: GEN-T01 builds an `expired` state or an expiry test before the ruling",
    );
  }
  const defaults = docText.split("**Engineering defaults.**")[1]?.split("**Open.")[0] ?? "";
  if (defaults.split(/\r?\n/).some((line) => line.startsWith("|") && /expir/i.test(line))) {
    problems.push(
      "Genesis OQ-GEN-03: the design doc lists a claim expiry among its engineering defaults",
    );
  }

  // OQ-GEN-06: prepare's existing 409s before the rail; the claim stays bound; only a race refunds.
  const fr14 = requirementBlock(specText, "GEN-FR-14");
  if (
    !fr14.includes("`409` sign in") ||
    !fr14.includes("stays `bound`") ||
    !fr14.includes("race") ||
    /`declined`/.test(fr14)
  ) {
    problems.push(
      "Genesis OQ-GEN-06: GEN-FR-14 no longer matches prepare's existing refusals before the rail",
    );
  }
  if (
    /full refund where not/.test(specRow("OQ-GEN-06")) ||
    !docText.includes("`PrepareRefusal::SignIn`")
  ) {
    problems.push(
      "Genesis OQ-GEN-06: the posture describes a charge-then-refund instead of prepare's `409` sign in",
    );
  }
  const fr14Row = docRow("GEN-FR-14");
  for (const test of [
    "existing_address_signed_out_is_409_before_the_rail_and_the_claim_stays_bound",
    "activation_race_refunds_in_full_and_leaves_the_claim_bound",
  ]) {
    if (!fr14Row.includes(`\`${test}\``) || !t03.includes(`\`${test}\``)) {
      problems.push(
        `Genesis OQ-GEN-06: ${test} is not named by both GEN-T03 and the GEN-FR-14 row`,
      );
    }
  }

  // GEN-FR-12: a redeem between the replays, and a red control on the claim's own guard.
  const fr12 = requirementBlock(specText, "GEN-FR-12");
  if (
    !fr12.includes("`410`") ||
    !fr12.includes("exactly one `api_key`") ||
    !fr12.includes("red control")
  ) {
    problems.push(
      "Genesis GEN-FR-12: the redelivery requirement no longer redeems between replays with a red control",
    );
  }
  const fr12Row = docRow("GEN-FR-12");
  if (
    !fr12Row.includes("`replays_after_redeem_leave_one_key_and_the_claim_redeemed`") ||
    !fr12Row.includes("`mark_paid_after_redeem_changes_nothing`") ||
    !fr12Row.includes("**red control**") ||
    fr12Row.includes("redelivered_event_marks_paid_once_and_mints_no_second_key") ||
    !t01.includes("`mark_paid_after_redeem_changes_nothing`")
  ) {
    problems.push(
      "Genesis GEN-FR-12: the redelivery test can pass without the claim's guard (no redeem between replays, or no red control)",
    );
  }
  return problems;
}

const genesisDocPath = resolve(featureDir, "..", "..", "docs", "architecture", "agent-genesis.md");
if (existsSync(genesisDocPath)) {
  const genesisDoc = readFileSync(genesisDocPath, "utf8");
  failures.push(...checkGenesis(spec, tasks, genesisDoc));
  // Controls: a requirement that loses its task, and a ceiling row that stops saying open, must
  // each be caught, or the checks above are passing because they read nothing.
  const orphaned = spec.replace(/(- \*\*GEN-FR-11\*\*:[^\n]*(?:\n {2}[^\n]*)*)/, (block) =>
    block.replace(/GEN-T\d{2}/g, "a task"),
  );
  if (
    !checkGenesis(orphaned, tasks, genesisDoc).some((p) => p.includes("GEN-FR-11 names no GEN-T"))
  ) {
    failures.push("Genesis: control did not detect a requirement with no task");
  }
  const reopened = spec.replace(
    /^(\| \*\*OQ-GEN-05\*\* \|.*)\*\*Open\.\*\*/m,
    (_match, row) => `${row}Settled.`,
  );
  if (!checkGenesis(reopened, tasks, genesisDoc).some((p) => p.includes("ceiling"))) {
    failures.push("Genesis: control did not detect the ceiling recorded as settled");
  }
  const untraced = genesisDoc.replace(/^\| GEN-FR-05 .*\n/m, () => "");
  if (!checkGenesis(spec, tasks, untraced).some((p) => p.includes("GEN-FR-05 has no row"))) {
    failures.push("Genesis: control did not detect a requirement missing from the design doc");
  }

  failures.push(...checkGenesisPostures(spec, tasks, genesisDoc));
  // Controls: each correction, reverted to the text it replaced, must be caught. A control whose
  // mutation matches nothing is itself a failure, so a rewording cannot turn one into a no-op.
  const postureControls = [
    {
      name: "the hosted fallback refusal dropped from GEN-FR-04",
      topic: "hosted fallback",
      doc: "spec",
      from: /`POST \/v1\/checkout\/sessions`/,
      to: "the fallback route",
    },
    {
      name: "the go-live condition without OQ-GEN-03, OQ-GEN-05 and GEN-T12",
      topic: "go-live",
      doc: "tasks",
      from: /OQ-GEN-02, OQ-GEN-03, OQ-GEN-05 and OQ-GEN-07 are ruled, GEN-T12 is built,/,
      to: "OQ-GEN-02 and OQ-GEN-07 are ruled,",
    },
    {
      name: "GEN-T05 merged before OQ-GEN-02",
      topic: "OQ-GEN-02",
      doc: "tasks",
      from: /(GEN-T05 \[genesis-checkout-page-and-browser-binding), held unmerged until OQ-GEN-02 is ruled\]/,
      to: (_match, head) => `${head}]`,
    },
    {
      name: "the 24 h unpaid-claim expiry as an engineering default",
      topic: "OQ-GEN-03",
      doc: "spec",
      from: /(- \*\*GEN-FR-21\*\*:)[^\n]*(?:\n {2}[^\n]*)*/,
      to: (_match, head) =>
        `${head} Engineering default: an unpaid claim MUST expire 24 h after mint (\`EXPIRE_AFTER\`).\n  Proof: GEN-T01.`,
    },
    {
      name: "the already-activated claim declined after a charge-then-refund",
      topic: "OQ-GEN-06",
      doc: "spec",
      from: /(- \*\*GEN-FR-14\*\*:[^\n]*)/,
      to: (_match, head) => `${head} The claim becomes \`declined\` with that reason.`,
    },
    {
      name: "the redelivery test that cannot fail",
      topic: "GEN-FR-12",
      doc: "doc",
      from: /`replays_after_redeem_leave_one_key_and_the_claim_redeemed`/,
      to: "`redelivered_event_marks_paid_once_and_mints_no_second_key`",
    },
  ];
  for (const control of postureControls) {
    const texts = { spec, tasks, doc: genesisDoc };
    if (!control.from.test(texts[control.doc])) {
      failures.push(
        `Genesis posture control "${control.name}" matched nothing; update the control`,
      );
      continue;
    }
    texts[control.doc] = texts[control.doc].replace(control.from, control.to);
    const caught = checkGenesisPostures(texts.spec, texts.tasks, texts.doc).some((problem) =>
      problem.startsWith(`Genesis ${control.topic}`),
    );
    if (!caught) failures.push(`Genesis posture control did not detect ${control.name}`);
  }
} else {
  failures.push("Genesis: docs/architecture/agent-genesis.md is missing");
}

if (failures.length) {
  for (const failure of failures) console.error(`TRACE_ERROR ${failure}`);
  process.exit(1);
}

console.log(
  `TRACE_OK FR=${frExpected.length} SC=${scExpected.length} tasks=${taskExpected.length} checklist=${checklistExpected.length} traced_tasks=${tracedTasks.size} OQ=${oqExpected.length} US=${expectedStories.length} GEN-FR=${GENESIS_REQUIREMENTS} OQ-GEN=${GENESIS_GATES} GEN-T=${GENESIS_TASKS}`,
);
