"use strict";

/**
 * Feature 021's package gate: schemas, fixtures, id closure, the D105 greps, filed-ruling
 * citations and OpenAPI references — each with a self-test that proves it can fail.
 *
 * ## Why one file checks this much
 *
 * The package was reconciled against the rulings filed as D104–D109, and every part of
 * that reconciliation is a thing a later edit can quietly undo: a carrier D105 withdrew coming back, a
 * shell requirement widening back to every reader, a withdrawn gate read as merely shut, a
 * negative fixture that fails for a reason other than the rule it pins, an FR with no task, or a
 * ruling cited under a file name that was never filed. Spec 016's validator taught the other
 * lesson: a gate nobody runs is not a gate, so this one is wired into `tools/preflight.sh`.
 *
 * Run: `node specs/021-assistant-conversation-voice/contracts/validate-contracts.cjs`
 * Self-test: the same with `--self-test`, which plants one break per check in an in-memory copy
 * and fails unless every check reports its break, then re-runs the untouched copy as a control.
 */

const fs = require("node:fs");
const path = require("node:path");
const Ajv2020 = require("ajv/dist/2020").default;
const addFormats = require("ajv-formats");

const contractDir = __dirname;
const packageDir = path.dirname(contractDir);
const SELF = path.relative(packageDir, __filename).split(path.sep).join("/");

const SCHEMAS = [
  "conversation",
  "assistant-protocol",
  "action-preview",
  "retrieval-snapshot",
  "conversation-export",
  "gateway-accounting",
  "feature021-evidence",
];

/** A stand-in for the Feature 012 retention policy lock, which Feature 012 has not published. */
const FEATURE012_RETENTION_LOCK = {
  feature: "012",
  git_sha: "1".repeat(40),
  contract_path:
    "specs/012-legal-publication-consent/contracts/conversation-retention-policy.schema.json",
  contract_sha256: "2".repeat(64),
  applicability: "required",
  state: "matched",
  proof_url: "https://ci.ever.co/f021/dependencies/012-retention",
};

/**
 * Every fixture and what it must do. A negative names where it must be rejected; a negative that
 * pins one rule also names a repair that must make it pass, which is the only proof that it fails
 * for that rule and not for some other break introduced alongside it.
 */
const FIXTURES = {
  "conversation.valid.json": { schema: "conversation", expect: "valid" },
  // D107 "History still cannot ship": the fail-closed current-session state must be expressible.
  "conversation.valid-current-session.json": { schema: "conversation", expect: "valid" },
  "conversation.invalid.json": {
    schema: "conversation",
    expect: "invalid",
    reports: [{ at: "/scope_kind", keyword: "enum" }],
    repair: [{ op: "replace", path: "/scope_kind", value: "account" }],
  },
  "conversation.invalid-history-without-policy.json": {
    schema: "conversation",
    expect: "invalid",
    reports: [{ at: "/retention_policy_ref", keyword: "type" }],
    repair: [{ op: "replace", path: "/history_available", value: false }],
  },
  "conversation.invalid-current-session-with-policy.json": {
    schema: "conversation",
    expect: "invalid",
    reports: [{ at: "/retention_policy_ref", keyword: "type" }],
    repair: [{ op: "replace", path: "/retention_policy_ref", value: null }],
  },
  "assistant-protocol.valid.json": { schema: "assistant-protocol", expect: "valid" },
  "assistant-protocol.valid-attachment-ids.json": {
    schema: "assistant-protocol",
    expect: "valid",
  },
  "assistant-protocol-server.valid.json": { schema: "assistant-protocol", expect: "valid" },
  "assistant-protocol.invalid.json": {
    schema: "assistant-protocol",
    expect: "invalid",
    reports: [{ at: "/type", keyword: "const" }],
  },
  "assistant-protocol.invalid-inline-attachment.json": {
    schema: "assistant-protocol",
    expect: "invalid",
    reports: [{ at: "/payload", keyword: "additionalProperties" }],
    repair: [{ op: "remove", path: "/payload/attachments" }],
  },
  "assistant-protocol-server.invalid.json": {
    schema: "assistant-protocol",
    expect: "invalid",
    reports: [{ at: "/payload", keyword: "additionalProperties" }],
    repair: [{ op: "remove", path: "/payload/provider_secret" }],
  },
  "action-preview.valid.json": { schema: "action-preview", expect: "valid" },
  "action-preview.invalid.json": {
    schema: "action-preview",
    expect: "invalid",
    reports: [{ at: "/side_effect_class", keyword: "const" }],
  },
  "action-preview.invalid-floor-without-buyer-pay.json": {
    schema: "action-preview",
    expect: "invalid",
    reports: [{ at: "/buyer_pay_quote", keyword: "type" }],
    repair: [
      {
        op: "replace",
        path: "/buyer_pay_quote",
        value: {
          quote_ref: "01K4D3H2F9Q7A6M5N4P3R2S1TZ",
          currency: "USD",
          buyer_total_minor: 735,
          applies_to: "next_auction",
        },
      },
    ],
  },
  "action-preview.invalid-access-details-as-normal.json": {
    schema: "action-preview",
    expect: "invalid",
    reports: [{ at: "/risk_class", keyword: "const" }],
    repair: [{ op: "replace", path: "/risk_class", value: "higher" }],
  },
  "retrieval-snapshot.valid.json": { schema: "retrieval-snapshot", expect: "valid" },
  "retrieval-snapshot.invalid.json": {
    schema: "retrieval-snapshot",
    expect: "invalid",
    reports: [{ at: "/sources/0/state", keyword: "const" }],
    repair: [{ op: "replace", path: "/sources/0/state", value: "current" }],
  },
  "conversation-export.valid.json": { schema: "conversation-export", expect: "valid" },
  "conversation-export.invalid.json": {
    schema: "conversation-export",
    expect: "invalid",
    reports: [{ at: "/download_url", keyword: "type" }],
  },
  "gateway-accounting.valid.json": { schema: "gateway-accounting", expect: "valid" },
  "gateway-accounting.invalid.json": {
    schema: "gateway-accounting",
    expect: "invalid",
    reports: [{ at: "/scale", keyword: "const" }],
  },
  "gateway-accounting.invalid-moderation-purpose.json": {
    schema: "gateway-accounting",
    expect: "invalid",
    reports: [{ at: "/purpose", keyword: "const" }],
    repair: [{ op: "replace", path: "/purpose", value: "assistant" }],
  },
  "gateway-accounting.invalid-non-usd.json": {
    schema: "gateway-accounting",
    expect: "invalid",
    reports: [{ at: "/currency", keyword: "const" }],
    repair: [{ op: "replace", path: "/currency", value: "USD" }],
  },
  "feature021-evidence.valid.json": { schema: "feature021-evidence", expect: "valid" },
  "feature021-evidence.invalid.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/dependency_locks", keyword: "contains" }],
  },
  "feature021-evidence.invalid-og01-approved-without-hosts.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/approval_gates/0/additional_decisions", keyword: "minItems" }],
    repair: [
      {
        op: "replace",
        path: "/approval_gates/0/additional_decisions",
        value: [{ id: "D999", sha256: "8".repeat(64) }],
      },
    ],
  },
  "feature021-evidence.invalid-live-without-fallback.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/lanes/provider/models_called", keyword: "minItems" }],
    repair: [{ op: "add", path: "/lanes/provider/models_called/-", value: "openai/gpt-5.6-luna" }],
  },
  "feature021-evidence.invalid-avatar-in-action-digest.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/action_digests/1/name", keyword: "not" }],
    repair: [{ op: "remove", path: "/action_digests/1" }],
  },
  // D104 item 4: the hosts/order ruling OG021-01 needs is not D104 (or D85) cited a second time.
  "feature021-evidence.invalid-og01-hosts-ruling-is-d104.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/approval_gates/0/additional_decisions/0/id", keyword: "not" }],
    repair: [
      {
        op: "replace",
        path: "/approval_gates/0/additional_decisions",
        value: [{ id: "D999", sha256: "8".repeat(64) }],
      },
    ],
  },
  // D107 "History still cannot ship": D107 alone never approves OG021-03. Two negatives, each
  // repaired by a different route, so both routes are proven to open and neither is dead.
  "feature021-evidence.invalid-og03-approved-on-d107-alone.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [
      { at: "", keyword: "anyOf" },
      { at: "/approval_gates/2/additional_decisions", keyword: "contains" },
    ],
    repair: [
      {
        op: "replace",
        path: "/approval_gates/2/additional_decisions",
        value: [{ id: "D999", sha256: "9".repeat(64) }],
      },
    ],
  },
  "feature021-evidence.invalid-og03-approval-cites-d107.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [
      { at: "", keyword: "anyOf" },
      { at: "/approval_gates/2/additional_decisions/0/id", keyword: "not" },
    ],
    repair: [
      { op: "replace", path: "/approval_gates/2/additional_decisions", value: [] },
      { op: "add", path: "/dependency_locks/-", value: FEATURE012_RETENTION_LOCK },
    ],
  },
  // D109 amends D87: OG021-05 is pinned to D109, not D87, and D87 no longer blocks a capability.
  // Both negatives are valid under the pre-D109 schema, so they are what keeps the old pin out.
  "feature021-evidence.invalid-og05-pinned-to-d87.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [
      { at: "/approval_gates", keyword: "contains" },
      { at: "/approval_gates/4/decision_id", keyword: "const" },
    ],
    repair: [
      { op: "replace", path: "/approval_gates/4/decision_id", value: "D109" },
      {
        op: "replace",
        path: "/approval_gates/4/decision_sha256",
        value: "21b39e10c4655d5b35e8040b90e151643afb74f1fc93f48172809044094eccd1",
      },
    ],
  },
  "feature021-evidence.invalid-d87-blocks-capability.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [
      { at: "/approvals", keyword: "contains" },
      { at: "/approvals/6/applicability", keyword: "enum" },
    ],
    repair: [
      {
        op: "replace",
        path: "/approvals/6/applicability",
        value: "amended_by_later_decision",
      },
    ],
  },
  "feature021-evidence.invalid-eleventh-lock-not-retention.json": {
    schema: "feature021-evidence",
    expect: "invalid",
    reports: [{ at: "/dependency_locks", keyword: "if" }],
    repair: [{ op: "replace", path: "/dependency_locks/10", value: FEATURE012_RETENTION_LOCK }],
  },
};

/** The rulings this package cites, by the file names they are filed under. */
const FILED = {
  D103: { file: "D103-rank-claims-carry-the-buyer-fee.md" },
  D104: {
    file: "D104-assistant-model-deepseek-v41-flash-luna-fallback.md",
    sha256: "a3e878f441de926c8aaad07b914e02a74877bf4413266e781046f96510d4e476",
    gate: "OG021-01",
  },
  D105: {
    file: "D105-assistant-is-sign-in-only.md",
    sha256: "38995a21123713618bded1d9faa42d9ee7715a4a11f59019145b573f91f2dcd6",
    gate: "OG021-04", // closed and withdrawn by D105
  },
  D106: {
    file: "D106-assistant-model-spend-fifty-dollars-a-day.md",
    sha256: "1e03ae06b22912a770573f082d6ffd17daedfe8b0481bf05c111e08cc664069b",
    gate: "OG021-02",
  },
  D107: {
    file: "D107-assistant-chats-kept-until-deleted-zero-retention.md",
    sha256: "0aa325ad95bc8640e6672735ee990611ca721010842274849e343926c78b88a0",
    gate: "OG021-03",
  },
  D108: {
    file: "D108-what-the-assistant-may-change.md",
    sha256: "86a0732d957f4ca6601293573aec78312276b6ef63afcaed7ee13b35ce95018a",
    gate: "OG021-07",
  },
  D109: {
    file: "D109-uploads-are-allowed.md",
    sha256: "21b39e10c4655d5b35e8040b90e151643afb74f1fc93f48172809044094eccd1",
    gate: "OG021-05",
  },
  D110: { file: "D110-agent-caps-at-checkout-or-console.md" },
  D111: { file: "D111-front-page-see-details-fetches-on-open.md" },
  D112: { file: "D112-legal-drafts-updated-now-counsel-later.md" },
};

// D105 binding constraint 3 names these two greps; both are re-run on every file, this one too.
const D105_GREPS = [
  /guest|OG021-04/i, // D105 grep 1: guest material
  /every route|every page|user-invariant|route-manifest|route manifest|shell manifest|first html|first-html|landmark|a visitor/i, // D105 grep 2
];

/**
 * The only markers that excuse a D105 grep match. A bare "D105" is not one: a line that restores
 * what D105 withdrew can cite D105 as easily as a line that withdraws it, and it did pass that way.
 */
const D105_MARKER = /(?:Withdrawn|Narrowed|Added) \(D105\b/g;
/** A shell line narrowed by D105 names the audience it serves outside the marker... */
const D105_SCOPED = /signed[- ](?:in|out)\b/i;
/** ...and never widens back to every reader. */
const D105_EVERY_READER =
  /signed[- ]in or (?:not|signed[- ]out)|signed[- ]out or (?:not|signed[- ]in)|every (?:visitor|reader)|for everyone|logged[- ]out included|all visitors/i;

/**
 * Matches that may stay without a D105 marker, each with its reason. Written as one string per
 * entry — file, the text the line contains, the reason — so a formatter cannot split a reason
 * from the line it excuses.
 */
const D105_ALLOWED = [
  'contracts/examples/conversation.invalid.json :: "assistant_guest" :: D105 negative fixture; the gate asserts its rejection at /scope_kind',
  'contracts/examples/feature021-evidence.valid.json :: "OG021-04" :: D105 withdrawn-gate row; the schema pins it to state withdrawn with D105\'s SHA-256',
  'contracts/examples/feature021-evidence.invalid-og01-approved-without-hosts.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-live-without-fallback.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-avatar-in-action-digest.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-og01-hosts-ruling-is-d104.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-og03-approved-on-d107-alone.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-og03-approval-cites-d107.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-eleventh-lock-not-retention.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-og05-pinned-to-d87.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/examples/feature021-evidence.invalid-d87-blocks-capability.json :: "OG021-04" :: D105 withdrawn-gate row inherited from the positive fixture',
  'contracts/feature021-evidence.schema.json :: "OG021-04" :: D105 pin: the schema requires OG021-04 withdrawn with D105\'s SHA-256',
  "spec.md :: **FR091** Route-manifest tests MUST prove no public/private audio :: voice absence, not the shell (D105 constraint 3 keeps it)",
  "tasks.md :: T136 Add voice-disabled production route-manifest :: voice absence, not the shell (D105 constraint 3 keeps it)",
  "tasks.md :: T139 [P] Add a build-graph/route-manifest test :: voice absence, not the shell (D105 constraint 3 keeps it)",
  "tasks.md :: T146 Extend `apps/web/playwright.config.ts` :: accessibility journeys for signed-in readers (D105 constraint 3 keeps them)",
  "checklists/requirements.md :: CK111 Route-manifest evidence proves no transcription route :: voice absence, not the shell (D105 constraint 3 keeps it)",
  "research.md :: focus order, landmarks, status announcements :: WCAG landmarks for signed-in readers (D105 constraint 3 keeps them)",
  "traceability.md :: | KB021-01 | remove assistant landmark from one signed-in error route | :: the signed-in control D105 constraint 3 keeps beside its mirror KB021-13",
  "quickstart.md :: git grep -n -i -E 'guest|OG021-04' :: the first D105 grep itself",
  "quickstart.md :: git grep -n -i -E 'every route|every page|user-invariant :: the second D105 grep itself",
  // Citations of D105 that restore nothing. Each used to pass on the bare token alone.
  'contracts/validate-contracts.cjs :: gate: "OG021-04" :: the ruling pin for the gate D105 withdrew',
  "spec.md :: **Status**: Draft — reconciled :: the Status line records OG021-04 as closed by D105 and withdrawn",
  "spec.md :: | D105 | Sign-in only; guest design withdrawn :: the D105 row of the ruling reconciliation table",
  "spec.md :: - D65 as narrowed by D105: :: the D65 law, scoped to routes a signed-in account loads",
  "spec.md :: - D105: only a signed-in account gets the assistant :: the D105 law itself, which drops guest chat",
  "spec.md :: | Confirmed product fact | D65 as narrowed by D105 :: the ledger's statement of D65 as narrowed, for signed-in readers",
  "spec.md :: | OG021-04 | *Withdrawn (D105): :: the withdrawn gate's own row, which says nothing is left to gate",
  "approval-gates.md :: | OG021-04 — *Withdrawn (D105)* | :: the withdrawn gate's own row, which forbids every guest carrier",
  "approval-gates.md :: `withdrawn` (OG021-04 only) :: the evidence rule for the withdrawn gate",
  "requirement-map.md :: | OG021-04 | Withdrawn (D105) :: the withdrawn gate's own row",
  "traceability.md :: | OG021-04 | Withdrawn (D105) :: the withdrawn gate's own row",
  "tasks.md :: | OG021-04 | *Withdrawn (D105)* :: the withdrawn gate's own row",
  "tasks.md :: - [ ] T161 Refuse every signed-out request :: the task that builds the check against guest carriers coming back",
  "tasks.md :: - [ ] T162 Add a signed-out error route :: the signed-out absence mirror D105 constraint 3 asks for",
  "traceability.md :: | FR001–FR015 | :: the shell trace row, run signed in and signed out",
  "traceability.md :: | KB021-13 | inject the assistant landmark into one signed-out route :: the signed-out mirror of KB021-01",
  "quickstart.md :: every route loaded signed in has a first-HTML textarea and every route loaded signed out has no assistant markup :: the artifact inspection for both audiences D105 separates",
  "research.md :: It defines no guest-session authority for F021, and under D105 none is wanted :: records that Feature 007 offers no such authority",
  "research.md :: Decision: route-manifest axe tests (signed-in and signed-out loads, D105) :: accessibility runs for both audiences D105 separates",
  "research.md :: so no guest carrier, conversation, tool set, bucket or merge exists :: the consequence of the withdrawal: none of it exists",
  "research.md :: | Feature 007 guest-session reuse | :: a rejected alternative, rejected again by D105",
  "research.md :: | Automatic guest merge | :: a rejected alternative, with nothing to merge under D105",
].map((entry) => {
  const [file, includes, reason] = entry.split(" :: ");
  return { file, includes, reason };
});

/**
 * Status words OG021-01 and OG021-03 must never carry: D104 item 4 keeps OG021-01 open on hosts
 * and provider order, and D107's "History still cannot ship" keeps OG021-03 open on its digest.
 * Conditional sentences ("once OG021-01 is approved") are legitimate and not matched.
 */
const FORBIDDEN_CLAIMS = [
  /closed by D10[47]/i,
  /OG021-0[13] is closed\b/i,
  /OG021-0[13]\**\s*(?:—|:)\s*\**(?:closed|approved)\b/i,
  /\bapproved by D10[47]\b/i,
  // A sentence that opens on the gate and says it is approved; "once/when/if OG021-01 is
  // approved" does not open on the gate, so it is not matched.
  /(?:^|[.;!?]\s+|\*\*|\|\s*)OG021-0[13] (?:is|are|was|has been) (?:now )?approved\b/i,
];

function readPackage() {
  const files = {};
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (/\.(md|json|ya?ml|cjs)$/.test(entry.name)) {
        files[path.relative(packageDir, full).split(path.sep).join("/")] = fs.readFileSync(
          full,
          "utf8",
        );
      }
    }
  };
  walk(packageDir);
  return files;
}

function pointerParts(pointer) {
  return pointer
    .split("/")
    .slice(1)
    .map((part) => part.replace(/~1/g, "/").replace(/~0/g, "~"));
}

function applyRepair(document, ops) {
  const doc = structuredClone(document);
  for (const op of ops) {
    const parts = pointerParts(op.path);
    const last = parts.pop();
    let parent = doc;
    for (const part of parts) parent = parent[part];
    if (op.op === "remove") {
      if (Array.isArray(parent)) parent.splice(Number(last), 1);
      else delete parent[last];
    } else if (op.op === "add" && Array.isArray(parent) && last === "-") {
      parent.push(op.value);
    } else {
      parent[last] = op.value;
    }
  }
  return doc;
}

function compileSchemas(files) {
  const ajv = new Ajv2020({ strict: true, allErrors: true });
  addFormats(ajv);
  const problems = [];
  const validators = new Map();
  const present = Object.keys(files)
    .filter((name) => /^contracts\/[^/]+\.schema\.json$/.test(name))
    .map((name) => name.slice("contracts/".length, -".schema.json".length));
  for (const name of present) {
    if (!SCHEMAS.includes(name)) problems.push(`contracts/${name}.schema.json: not a known family`);
  }
  for (const name of SCHEMAS) {
    const text = files[`contracts/${name}.schema.json`];
    if (!text) {
      problems.push(`contracts/${name}.schema.json: missing`);
      continue;
    }
    try {
      const schema = JSON.parse(text);
      ajv.addSchema(schema);
      validators.set(name, schema.$id);
    } catch (error) {
      problems.push(`contracts/${name}.schema.json: ${error.message}`);
    }
  }
  for (const [name, id] of validators) {
    try {
      validators.set(name, ajv.getSchema(id));
    } catch (error) {
      problems.push(`contracts/${name}.schema.json: strict compile failed: ${error.message}`);
      validators.delete(name);
    }
  }
  return { ajv, validators, problems };
}

function checkFixtures(files, fixtures, compiled) {
  const problems = [];
  const coverage = new Map(SCHEMAS.map((name) => [name, { valid: 0, invalid: 0 }]));
  const onDisk = Object.keys(files)
    .filter((name) => name.startsWith("contracts/examples/") && name.endsWith(".json"))
    .map((name) => name.slice("contracts/examples/".length));
  for (const name of onDisk) {
    if (!fixtures[name]) problems.push(`examples/${name}: no expectation claims this fixture`);
  }
  for (const [name, rule] of Object.entries(fixtures)) {
    const text = files[`contracts/examples/${name}`];
    if (text === undefined) {
      problems.push(`examples/${name}: claimed but missing`);
      continue;
    }
    const validate = compiled.validators.get(rule.schema);
    if (!validate) {
      problems.push(`examples/${name}: schema ${rule.schema} did not compile`);
      continue;
    }
    const document = JSON.parse(text);
    const accepted = validate(document);
    const errors = validate.errors ?? [];
    if (rule.expect === "valid") {
      if (!accepted) {
        problems.push(`examples/${name}: expected acceptance; ${compiled.ajv.errorsText(errors)}`);
      } else coverage.get(rule.schema).valid += 1;
      continue;
    }
    if (accepted) {
      problems.push(`examples/${name}: expected rejection, but the schema accepted it`);
      continue;
    }
    const missing = (rule.reports ?? []).filter(
      (want) => !errors.some((e) => e.instancePath === want.at && e.keyword === want.keyword),
    );
    if (missing.length > 0 || !rule.reports?.length) {
      problems.push(
        `examples/${name}: rejected, but not for the pinned reason ${JSON.stringify(missing)}`,
      );
      continue;
    }
    if (rule.repair) {
      if (!validate(applyRepair(document, rule.repair))) {
        problems.push(
          `examples/${name}: the repair did not make it valid, so it fails for another reason too; ${compiled.ajv.errorsText(validate.errors)}`,
        );
        continue;
      }
    }
    coverage.get(rule.schema).invalid += 1;
  }
  for (const [schema, counts] of coverage) {
    if (counts.valid === 0)
      problems.push(`${schema}: no accepted fixture — the schema proved nothing`);
    if (counts.invalid === 0) {
      problems.push(`${schema}: no rejected fixture — a schema that accepts anything would pass`);
    }
  }
  return problems;
}

/**
 * Where each D105 marker's withdrawn, narrowed or added text ends: the closing `*` of an italic
 * marker, the closing quote of a JSON string, otherwise the end of the sentence.
 */
function markerSpans(line) {
  const spans = [];
  for (const m of line.matchAll(D105_MARKER)) {
    const opener = line[m.index - 1];
    let end;
    if (opener === "*" || opener === '"') end = line.indexOf(opener, m.index);
    else {
      const stop = /\.(?:\s|$)/g;
      stop.lastIndex = m.index;
      end = stop.exec(line)?.index ?? -1;
    }
    const from = opener === "*" || opener === '"' ? m.index - 1 : m.index;
    spans.push([from, end < 0 ? line.length : end + 1]);
  }
  return spans;
}

/**
 * The validator's own grep literals and allowlist quote the text they match, so those two array
 * literals are exempt. Nothing else in this file is.
 */
function selfQuotedLines(text = "") {
  const lines = text.split(/\r?\n/);
  const exempt = new Set();
  for (const [open, close] of [
    ["const D105_GREPS = [", "];"],
    ["const D105_ALLOWED = [", "].map("],
  ]) {
    const start = lines.findIndex((line) => line.startsWith(open));
    if (start < 0) continue;
    for (let i = start + 1; i < lines.length && !lines[i].startsWith(close); i += 1) exempt.add(i);
  }
  return exempt;
}

function checkD105Greps(files, allowed) {
  const problems = [];
  const used = new Set();
  const selfExempt = selfQuotedLines(files[SELF]);
  for (const [file, text] of Object.entries(files)) {
    text.split(/\r?\n/).forEach((line, index) => {
      const hits = D105_GREPS.map((pattern) => [
        ...line.matchAll(new RegExp(pattern.source, "gi")),
      ]);
      if (hits.every((found) => found.length === 0)) return;
      if (file === SELF && selfExempt.has(index)) return;
      const hit = allowed.findIndex((a) => a.file === file && line.includes(a.includes));
      if (hit >= 0) {
        used.add(hit);
        return;
      }
      const where = `${file}:${index + 1}`;
      const excerpt = line.trim().slice(0, 120);
      const spans = markerSpans(line);
      if (spans.length === 0) {
        problems.push(
          `${where}: a D105 grep matches with no Withdrawn/Narrowed/Added (D105) marker and no allowlisted reason: ${excerpt}`,
        );
        return;
      }
      const inside = (at) => spans.some(([from, to]) => at >= from && at < to);
      const outside = line
        .split("")
        .map((char, at) => (inside(at) ? " " : char))
        .join("");
      if (hits[0].some((m) => !inside(m.index))) {
        problems.push(`${where}: a first-grep match sits outside its D105 marker: ${excerpt}`);
      } else if (
        hits[1].some((m) => !inside(m.index)) &&
        (!D105_SCOPED.test(outside) || D105_EVERY_READER.test(outside))
      ) {
        problems.push(
          `${where}: a shell line outside its D105 marker is not scoped to signed-in or signed-out readers: ${excerpt}`,
        );
      }
    });
  }
  allowed.forEach((a, index) => {
    if (!used.has(index))
      problems.push(`allowlist entry matches nothing (stale): ${a.file} :: ${a.includes}`);
  });
  return problems;
}

const RANGE = /\b(FR|SC|CK|T)(\d{3})\s*[–-]\s*(?:FR|SC|CK|T)?(\d{3})\b/g;
const SINGLE = /\b(FR|SC|CK|T)(\d{3})\b/g;

function referencedIds(text) {
  const ids = new Set();
  for (const match of text.matchAll(RANGE)) {
    const [, prefix, from, to] = match;
    for (let n = Number(from); n <= Number(to); n += 1)
      ids.add(`${prefix}${String(n).padStart(3, "0")}`);
  }
  for (const match of text.matchAll(SINGLE)) ids.add(`${match[1]}${match[2]}`);
  return ids;
}

function definedIds(files) {
  const grab = (text, pattern) => new Set([...text.matchAll(pattern)].map((m) => m[1]));
  const spec = files["spec.md"] ?? "";
  return {
    FR: grab(spec, /^- \*\*(FR\d{3})\*\*/gm),
    SC: grab(spec, /^- \*\*(SC\d{3})\*\*/gm),
    T: grab(files["tasks.md"] ?? "", /^- \[[ x]\] (T\d{3})\b/gm),
    CK: grab(files["checklists/requirements.md"] ?? "", /^- \[[ x]\] (CK\d{3})\b/gm),
    KB: grab(files["traceability.md"] ?? "", /^\| (KB021-\d{2}) \|/gm),
    OG: grab(spec, /^\| (OG021-\d{2}) \|/gm),
    DEP: grab(files["requirement-map.md"] ?? "", /^\| (DEP021-\d{3}-\d{2}) \|/gm),
    P: grab(spec, /^\| (P-021-\d{2}) \|/gm),
  };
}

function checkIdClosure(files) {
  const problems = [];
  const defined = definedIds(files);
  for (const [kind, set] of Object.entries(defined)) {
    if (set.size === 0)
      problems.push(`no ${kind} ids are defined — the parser or the package is broken`);
  }
  const map = files["requirement-map.md"] ?? "";
  const trace = files["traceability.md"] ?? "";
  const rowIds = (text, pattern) => new Set([...text.matchAll(pattern)].map((m) => m[1]));
  const frRows = rowIds(map, /^\| (FR\d{3}) \|/gm);
  const scRows = rowIds(map, /^\| (SC\d{3}) \|/gm);
  for (const id of defined.FR) if (!frRows.has(id)) problems.push(`${id}: no requirement-map row`);
  for (const id of defined.SC) if (!scRows.has(id)) problems.push(`${id}: no requirement-map row`);
  for (const id of frRows)
    if (!defined.FR.has(id)) problems.push(`requirement-map row ${id}: not defined in spec.md`);
  for (const id of scRows)
    if (!defined.SC.has(id)) problems.push(`requirement-map row ${id}: not defined in spec.md`);

  const traced = new Set([...referencedIds(map), ...referencedIds(trace)]);
  for (const id of defined.T)
    if (!traced.has(id)) problems.push(`${id}: no requirement-map or traceability reference`);
  for (const id of defined.SC)
    if (!referencedIds(trace).has(id)) problems.push(`${id}: not in traceability's scenario map`);

  const ckRanges = [...trace.matchAll(/^\| (CK\d{3})(?:–(CK\d{3}))? \|/gm)];
  const ckCovered = new Set();
  for (const [, from, to] of ckRanges) {
    for (const end of [from, to].filter(Boolean)) {
      if (!defined.CK.has(end))
        problems.push(`traceability checklist range names undefined ${end}`);
    }
    for (let n = Number(from.slice(2)); n <= Number((to ?? from).slice(2)); n += 1) {
      ckCovered.add(`CK${String(n).padStart(3, "0")}`);
    }
  }
  for (const id of defined.CK)
    if (!ckCovered.has(id)) problems.push(`${id}: outside every traceability checklist range`);

  for (const [file, text] of Object.entries(files)) {
    if (!file.endsWith(".md")) continue;
    for (const id of referencedIds(text)) {
      const kind = id.replace(/\d+$/, "");
      if (!defined[kind].has(id)) problems.push(`${file}: references undefined ${id}`);
    }
    for (const m of text.matchAll(
      /\b(KB021-\d{2}|OG021-\d{2}|DEP021-\d{3}-\d{2}|P-021-\d{2})\b/g,
    )) {
      const kind = m[1].startsWith("KB")
        ? "KB"
        : m[1].startsWith("OG")
          ? "OG"
          : m[1].startsWith("DEP")
            ? "DEP"
            : "P";
      if (!defined[kind].has(m[1])) problems.push(`${file}: references undefined ${m[1]}`);
    }
  }

  for (const gate of defined.OG) {
    for (const [file, pattern] of [
      ["approval-gates.md", new RegExp(`^\\| ${gate} `, "m")],
      ["requirement-map.md", new RegExp(`^\\| ${gate} \\|`, "m")],
      ["traceability.md", new RegExp(`^\\| ${gate} \\|`, "m")],
      ["tasks.md", new RegExp(`^\\| ${gate} \\|`, "m")],
    ]) {
      if (!pattern.test(files[file] ?? "")) problems.push(`${gate}: no row in ${file}`);
    }
  }

  const evidence = files["contracts/feature021-evidence.schema.json"] ?? "";
  const schemaKb = new Set([...evidence.matchAll(/"const": "(KB021-\d{2})"/g)].map((m) => m[1]));
  for (const id of defined.KB)
    if (!schemaKb.has(id)) problems.push(`${id}: not required by the evidence schema`);
  for (const id of schemaKb)
    if (!defined.KB.has(id)) problems.push(`${id}: in the evidence schema but not in traceability`);
  for (const id of defined.DEP) {
    if (!evidence.includes(`"${id}"`))
      problems.push(`${id}: not an external blocker in the evidence schema`);
    if (!new RegExp(`^\\| ${id} \\|`, "m").test(trace)) problems.push(`${id}: no traceability row`);
  }
  return problems;
}

function checkRulings(files) {
  const problems = [];
  const filedNames = new Set(Object.values(FILED).map((r) => r.file));
  for (const [file, text] of Object.entries(files)) {
    for (const m of text.matchAll(/\bD1(?:0[3-9]|1[0-2])-[a-z0-9-]+\.md\b/g)) {
      if (!filedNames.has(m[0]))
        problems.push(`${file}: cites ${m[0]}, which is not a filed ruling`);
    }
    text.split(/\r?\n/).forEach((line, index) => {
      if (file === SELF) return;
      if (FORBIDDEN_CLAIMS.some((claim) => claim.test(line))) {
        problems.push(
          `${file}:${index + 1}: describes OG021-01 or OG021-03 as closed or approved: ${line.trim().slice(0, 120)}`,
        );
      }
    });
  }
  const gates = files["approval-gates.md"] ?? "";
  const spec = files["spec.md"] ?? "";
  const evidence = files["contracts/feature021-evidence.schema.json"] ?? "";
  for (const [id, ruling] of Object.entries(FILED)) {
    if (!ruling.gate) continue;
    const row = gates.split(/\r?\n/).find((line) => line.startsWith(`| ${ruling.gate} `)) ?? "";
    if (!new RegExp(`\\b${id}\\b`).test(row)) {
      problems.push(`approval-gates.md ${ruling.gate}: does not cite ${id}`);
    }
    if (!spec.split(/\r?\n/).some((line) => line.startsWith(`| ${id} |`))) {
      problems.push(`spec.md: the ruling reconciliation table has no row for ${id}`);
    }
    if (
      !evidence.includes(`"product/decisions/${ruling.file}"`) ||
      !evidence.includes(ruling.sha256)
    ) {
      problems.push(`evidence schema: ${id} is not pinned to its filed path and SHA-256`);
    }
  }
  const status = spec.split(/\r?\n/).find((line) => line.startsWith("**Status**:")) ?? "";
  if (!/awaits approval/i.test(status)) {
    problems.push("spec.md: the Status line must say the package awaits approval");
  }
  return problems;
}

function checkOpenApi(files) {
  const problems = [];
  const text = files["contracts/openapi.yaml"] ?? "";
  const lines = text.split(/\r?\n/);
  if (lines[0] !== "openapi: 3.1.1")
    problems.push("openapi.yaml: first line must be `openapi: 3.1.1`");
  // The carrier names D105 withdrew, assembled so this file itself holds no bare grep match.
  const G = "Gu" + "est";
  const g = G.toLowerCase();
  const withdrawn = [
    `forwardedAssistant${G}`,
    `x-ever-now-assistant-${g}`,
    `ever_now_assistant_${g}`,
  ];
  for (const banned of withdrawn) {
    if (text.includes(banned))
      problems.push(`openapi.yaml: D105-withdrawn carrier present: ${banned}`);
  }
  const sections = new Map();
  let current = null;
  let inComponents = false;
  for (const line of lines) {
    if (/^\S/.test(line)) inComponents = line === "components:";
    const section = inComponents && line.match(/^ {2}([A-Za-z]+):\s*$/);
    if (section) {
      current = section[1];
      sections.set(current, new Set());
      continue;
    }
    const key = inComponents && current && line.match(/^ {4}([A-Za-z0-9_.-]+):/);
    if (key) sections.get(current).add(key[1]);
  }
  for (const m of text.matchAll(/\$ref: '#\/components\/([A-Za-z]+)\/([A-Za-z0-9_.-]+)'/g)) {
    if (!sections.get(m[1])?.has(m[2]))
      problems.push(`openapi.yaml: unresolved $ref #/components/${m[1]}/${m[2]}`);
  }
  for (const m of text.matchAll(/(?:\$ref: '|schema: )\.\/([a-z0-9-]+\.schema\.json)/g)) {
    if (!files[`contracts/${m[1]}`]) problems.push(`openapi.yaml: $ref to missing ./${m[1]}`);
  }
  const schemes = sections.get("securitySchemes") ?? new Set();
  for (const m of text.matchAll(/^\s*- ([A-Za-z]+): \[\]\s*$/gm)) {
    if (!schemes.has(m[1]))
      problems.push(`openapi.yaml: security requirement names undefined scheme ${m[1]}`);
  }
  let inPaths = false;
  for (const line of lines) {
    if (/^\S/.test(line)) inPaths = line === "paths:";
    const route = inPaths && line.match(/^ {2}(\/\S*):\s*$/);
    if (route && /audio|voice|transcri|speech|upload/i.test(route[1])) {
      problems.push(
        `openapi.yaml: Feature 021 declares an audio or upload route ${route[1]}; voice is Feature 028`,
      );
    }
  }
  return problems;
}

function runAll(files, fixtures = FIXTURES, allowed = D105_ALLOWED) {
  const compiled = compileSchemas(files);
  return {
    schemas: compiled.problems,
    fixtures: checkFixtures(files, fixtures, compiled),
    d105: checkD105Greps(files, allowed),
    ids: checkIdClosure(files),
    rulings: checkRulings(files),
    openapi: checkOpenApi(files),
  };
}

function selfTest() {
  const pristine = readPackage();
  const problems = [];
  const control = runAll(pristine);
  for (const [check, found] of Object.entries(control)) {
    if (found.length > 0)
      problems.push(`control: ${check} is not clean on the untouched package: ${found[0]}`);
  }

  const expectRed = (label, check, mutate, fixtures) => {
    const files = structuredClone(pristine);
    mutate(files);
    const found = runAll(files, fixtures)[check];
    if (found.length === 0) problems.push(`${label}: the ${check} check stayed green`);
  };

  expectRed("the D105-narrowed scope widened again", "fixtures", (files) => {
    const schema = JSON.parse(files["contracts/conversation.schema.json"]);
    schema.properties.scope_kind.enum.push(`assistant_${"gu"}est`);
    files["contracts/conversation.schema.json"] = JSON.stringify(schema);
  });
  expectRed(
    "a planted fixture that claims rejection but is valid",
    "fixtures",
    (files) => {
      files["contracts/examples/conversation.invalid-planted.json"] =
        files["contracts/examples/conversation.valid.json"];
    },
    {
      ...FIXTURES,
      "conversation.invalid-planted.json": {
        schema: "conversation",
        expect: "invalid",
        reports: [{ at: "/scope_kind", keyword: "enum" }],
      },
    },
  );
  expectRed("a negative that fails for a second reason too", "fixtures", (files) => {
    const doc = JSON.parse(files["contracts/examples/conversation.invalid.json"]);
    doc.next_sequence = 0;
    files["contracts/examples/conversation.invalid.json"] = JSON.stringify(doc);
  });
  expectRed("an FR deleted from spec.md", "ids", (files) => {
    files["spec.md"] = files["spec.md"].replace(/^- \*\*FR045\*\*.*$/m, "");
  });
  expectRed("a task no map traces", "ids", (files) => {
    files["tasks.md"] += "\n- [ ] T999 Untraced task.\n";
  });
  expectRed("a checklist item outside every range", "ids", (files) => {
    files["checklists/requirements.md"] += "\n- [ ] CK999 Unmapped check.\n";
  });
  expectRed("the D105-narrowed shell widened again", "d105", (files) => {
    files["spec.md"] += `\n- **FR999** Every ${"route"} MUST render the assistant.\n`;
  });
  expectRed("a D105-withdrawn carrier restored", "d105", (files) => {
    files["data-model.md"] += `\nThe ${"gu"}est envelope is back.\n`;
  });
  // A citation is not a withdrawal: each of these restorations names D105 and must still go red.
  expectRed("a withdrawn carrier restored under a bare D105 citation", "d105", (files) => {
    files["data-model.md"] +=
      `\n${"Gu"}est model chat MAY persist through \`__Host-ever_now_assistant_${"gu"}est\` (see D105).\n`;
  });
  expectRed("the every-reader shell restored under a bare D105 citation", "d105", (files) => {
    files["spec.md"] = files["spec.md"].replace(
      /^- \*\*FR001\*\*.*$/m,
      `- **FR001** Every ${"route"} MUST render one \`complementary\` assistant land${"mark"} in initial server HTML for every visitor, signed in or not (D105).`,
    );
  });
  expectRed("a withdrawn carrier restored beside a Withdrawn marker", "d105", (files) => {
    files["data-model.md"] +=
      `\n*Withdrawn (D105): the old envelope.* ${"Gu"}est model chat MAY persist for the current visit.\n`;
  });
  expectRed("the every-reader shell restored beside a Narrowed marker", "d105", (files) => {
    files["spec.md"] +=
      `\n- **FR999** *Narrowed (D105).* Every ${"route"} MUST render the assistant for every visitor, signed in or not.\n`;
  });
  expectRed("a narrowed shell line that names no audience", "d105", (files) => {
    files["plan.md"] +=
      `\n*Narrowed (D105).* Every ${"route"} renders the assistant land${"mark"}.\n`;
  });
  expectRed("OG021-03 described as approved by D107", "rulings", (files) => {
    files["plan.md"] += "\nOG021-03 is approved by D107, so history ships.\n";
  });
  expectRed("OG021-01 stated as approved", "rulings", (files) => {
    files["research.md"] += "\nThe hosts are set. OG021-01 is approved.\n";
  });
  expectRed("a ruling cited under an unfiled name", "rulings", (files) => {
    files["research.md"] += `\nSee ${"D104-assistant-chat-model"}-and-fallback.md.\n`;
  });
  expectRed("OG021-01 described as closed", "rulings", (files) => {
    files["plan.md"] += "\nOG021-01 is closed by D104.\n";
  });
  expectRed("an approval-gates row without its ruling id", "rulings", (files) => {
    files["approval-gates.md"] = files["approval-gates.md"].replace("| D106 — ruled:", "| Ruled:");
  });
  expectRed("a ruling dropped from the reconciliation table", "rulings", (files) => {
    files["spec.md"] = files["spec.md"].replace(
      "| D107 | Kept until deleted",
      "| Kept until deleted",
    );
  });
  expectRed("the D105-withdrawn security scheme restored", "openapi", (files) => {
    files["contracts/openapi.yaml"] += `\n    forwardedAssistant${"Gu"}est:\n      type: apiKey\n`;
  });
  expectRed("a dangling OpenAPI reference", "openapi", (files) => {
    files["contracts/openapi.yaml"] = files["contracts/openapi.yaml"].replace(
      "$ref: '#/components/schemas/ConversationPage'",
      "$ref: '#/components/schemas/ConversationPageGone'",
    );
  });

  if (problems.length > 0) {
    process.stderr.write(`self-test failed:\n${problems.map((p) => `  - ${p}`).join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  process.stdout.write(
    "self-test passed: every check is clean on the package and red on its planted break\n",
  );
}

if (process.argv.includes("--self-test")) {
  selfTest();
} else {
  const files = readPackage();
  const results = runAll(files);
  const failures = Object.entries(results).flatMap(([check, found]) =>
    found.map((f) => `[${check}] ${f}`),
  );
  if (failures.length > 0) {
    process.stderr.write(`${failures.join("\n")}\n`);
    process.exitCode = 1;
  } else {
    const ids = definedIds(files);
    process.stdout.write(
      `feature 021 package: ${SCHEMAS.length} strict schemas, ${Object.keys(FIXTURES).length} fixtures, ` +
        `${ids.FR.size} FR / ${ids.SC.size} SC / ${ids.T.size} T / ${ids.CK.size} CK closed, both D105 greps clean, ` +
        "filed rulings and OpenAPI references checked\n",
    );
  }
}
