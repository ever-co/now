// SPDX-License-Identifier: Apache-2.0
"use strict";

/**
 * The webhook event catalogue's contract gate (spec 033 FR-004, acceptance A1).
 *
 * Every `<type>.v<n>.schema.json` here must strict-compile as JSON Schema 2020-12, every named
 * fixture under `fixtures/` must get the verdict its name states (`.valid` accepted,
 * `.invalid-<rule>` refused), and every schema must be exercised in both directions — with no
 * accepted fixture a schema that refuses everything looks perfect, and with no refused one a schema
 * that accepts everything looks exactly the same. The pattern is Feature 016's
 * `validate-contracts.cjs`, for the same reasons.
 *
 * Three rules beyond a fixture loop, each because the spec states it and nothing else holds it:
 *
 * - **A version is a strict superset of the one before it** (FR-002, plan "Assumptions"). Every
 *   property and every required field of `v<n-1>` is in `v<n>`, and every accepted `v<n>` fixture is
 *   also accepted by `v<n-1>` — which is the property a consumer written against the old shape
 *   relies on when the new one arrives.
 * - **`v2` and later require `schema_version`, and every schema declares it as a FLOOR**
 *   (`minimum: <n>`, never a `const`) (FR-002): a body written at a later version still validates
 *   against this one, which a pinned number would refuse.
 * - **The reference documents every type at its current version**: `/docs/api`'s catalogue table
 *   (`apps/web/src/routes/docs/api.tsx`) names each type beside the newest version published here,
 *   so the page an integrator reads cannot fall behind the files they validate against.
 * - **A negative fixture fails for the rule its name states** (`invalid-missing-<field>` is a
 *   `required` error naming that field; the other rule names are in `NAMED_RULES`), so a fixture
 *   refused for a different reason cannot pass as pinning a rule it never exercised.
 *
 * The Rust side (`crates/test-utils/src/event_schema.rs`) judges the rows the product actually
 * writes, on real Postgres, against the same files, and is held to the same fixture verdicts by
 * `crates/integration-tests/tests/event_catalogue.rs`.
 *
 * Run: `node contracts/events/validate-events.cjs`
 * Self-test: the same with `--self-test`: a recorded fixture with a required field deleted, an
 * unknown sale type, a money field as text, a broken superset, a pinned version, a payout whose
 * lines no longer sum to its amount, a refund naming a sale and no slot (and a slot and no buyer),
 * a listing change naming no term or one term twice, a payout with no lines, and a negative refused
 * for a reason other than its name's must each be caught, and the untouched originals must pass, or
 * the gate proves nothing.
 */

const fs = require("node:fs");
const path = require("node:path");
const Ajv2020 = require("ajv/dist/2020").default;
const addFormats = require("ajv-formats");

const dir = __dirname;
const fixtureDir = path.join(dir, "fixtures");
const docsPage = path.join(dir, "..", "..", "apps", "web", "src", "routes", "docs", "api.tsx");

/** `{ type, version, file, schema }` for every schema file, sorted. */
function loadSchemas() {
  return fs
    .readdirSync(dir)
    .filter((name) => name.endsWith(".schema.json"))
    .sort()
    .map((file) => {
      const match = /^(.+)\.v(\d+)\.schema\.json$/.exec(file);
      if (!match) throw new Error(`${file}: a schema is named <type>.v<n>.schema.json`);
      return {
        type: match[1],
        version: Number(match[2]),
        file,
        schema: JSON.parse(fs.readFileSync(path.join(dir, file), "utf8")),
      };
    });
}

function compile(schemas) {
  const ajv = new Ajv2020({ strict: true, allErrors: true, allowUnionTypes: true });
  addFormats(ajv);
  const validators = new Map();
  for (const entry of schemas) {
    validators.set(`${entry.type}.v${entry.version}`, ajv.compile(entry.schema));
  }
  return { ajv, validators };
}

/** The rules a schema set must hold whatever its fixtures say. */
function checkSchemas(schemas) {
  const failures = [];
  const byKey = new Map(schemas.map((entry) => [`${entry.type}.v${entry.version}`, entry]));
  for (const entry of schemas) {
    const id = `urn:ever-now:events:${entry.type}:v${entry.version}`;
    if (entry.schema.$id !== id) failures.push(`${entry.file}: $id must be ${id}`);
    if (entry.schema.title !== `${entry.type} v${entry.version}`) {
      failures.push(`${entry.file}: title must be "${entry.type} v${entry.version}"`);
    }
    const properties = entry.schema.properties ?? {};
    const required = entry.schema.required ?? [];
    // A declared version is a FLOOR, never a pin: a body written at a later version is a strict
    // superset, and a consumer validating with this schema must still accept it.
    const declared = properties.schema_version;
    if (
      declared &&
      (declared.type !== "integer" || declared.minimum !== entry.version || "const" in declared)
    ) {
      failures.push(
        `${entry.file}: schema_version must be an integer with minimum ${entry.version}, not a pin`,
      );
    }
    if (entry.version >= 2) {
      if (!required.includes("schema_version") || !declared) {
        failures.push(`${entry.file}: v${entry.version} requires schema_version`);
      }
      const previous = byKey.get(`${entry.type}.v${entry.version - 1}`);
      if (!previous) {
        failures.push(`${entry.file}: v${entry.version - 1} is not published beside it`);
        continue;
      }
      for (const name of Object.keys(previous.schema.properties ?? {})) {
        if (!(name in properties)) {
          failures.push(`${entry.file}: drops ${name}, which v${previous.version} has (FR-002)`);
        }
      }
      for (const name of previous.schema.required ?? []) {
        if (!required.includes(name)) {
          failures.push(`${entry.file}: no longer requires ${name} (FR-002: a superset)`);
        }
      }
    }
  }
  return failures;
}

/**
 * What a negative fixture's name says it breaks, as the ajv error that must be among its errors —
 * so a fixture refused for some OTHER reason (a typo two fields away) cannot pin a rule it never
 * tested. `missing-<field>` is a `required` error naming the field; the rest are named here.
 */
const NAMED_RULES = {
  "sale-type-metered": { instancePath: "/sale_type", keyword: "enum" },
  "kind-robot": { instancePath: "/kind", keyword: "enum" },
  "why-unknown": { instancePath: "/why", keyword: "enum" },
  "reason-unknown": { instancePath: "/reason", keyword: "enum" },
  "source-unknown": { instancePath: "/source", keyword: "enum" },
  "line-kind-unknown": { instancePath: "/lines/0/kind", keyword: "enum" },
  "status-wrong": { instancePath: "/status", keyword: "const" },
  "scheduled-start-null": { instancePath: "/scheduled_start", keyword: "type" },
  "seller-fee-as-text": { instancePath: "/price/seller_fee_minor", keyword: "type" },
  "price-without-net": { instancePath: "/price", keyword: "required", missing: "net_minor" },
  // A refund's sale fields are null together with its slot_id (spec 033): the
  // branch the condition chose is the one that failed.
  "sale-without-slot": { instancePath: "", keyword: "if", failing: "then" },
  "slot-without-sale": { instancePath: "", keyword: "if", failing: "else" },
  "changed-empty": { instancePath: "/changed", keyword: "minItems" },
  "changed-repeated": { instancePath: "/changed", keyword: "uniqueItems" },
  "lines-empty": { instancePath: "/lines", keyword: "minItems" },
};

/**
 * What a body must hold beyond its schema — the rules JSON Schema cannot state — by type. A fixture
 * is accepted only when its schema accepts it AND every invariant of its type holds; a negative
 * fixture named after an invariant must be refused by that invariant.
 *
 * - `payout.paid`: the lines sum to `amount_minor`, to the cent (spec 033 FR-016, SC-004). The
 *   worker composes them so (`crates/worker/src/payout_events.rs` `lines_reconcile` is the Rust
 *   statement of the same rule); A6's control is a fixture with a line dropped.
 */
const INVARIANTS = {
  "payout.paid": {
    "lines-unreconciled": (body) =>
      Array.isArray(body.lines) &&
      body.lines.length > 0 &&
      body.lines.reduce((sum, line) => sum + (line?.amount_minor ?? Number.NaN), 0) ===
        body.amount_minor,
  },
};

/** The invariants of `type` that `body` breaks, by rule name. */
function brokenInvariants(type, body) {
  return Object.entries(INVARIANTS[type] ?? {})
    .filter(([, holds]) => !holds(body))
    .map(([rule]) => rule);
}

/** Whether `errors` contain the failure the rule names; a sentence when the rule is unknown. */
function ruleHolds(rule, errors) {
  const missing = /^missing-([a-z0-9-]+)$/.exec(rule);
  const expected = missing
    ? { instancePath: "", keyword: "required", missing: missing[1].replaceAll("-", "_") }
    : NAMED_RULES[rule];
  if (!expected) return `the rule "${rule}" is not one this gate knows how to check`;
  return (errors ?? []).some(
    (error) =>
      error.instancePath === expected.instancePath &&
      error.keyword === expected.keyword &&
      (expected.missing === undefined || error.params?.missingProperty === expected.missing) &&
      (expected.failing === undefined || error.params?.failingKeyword === expected.failing),
  );
}

/** Judges every fixture; returns failures and per-schema coverage. */
function checkFixtures(schemas, validators, ajv) {
  const failures = [];
  const coverage = new Map(
    schemas.map((entry) => [`${entry.type}.v${entry.version}`, { valid: 0, invalid: 0 }]),
  );
  const files = fs.existsSync(fixtureDir)
    ? fs
        .readdirSync(fixtureDir)
        .filter((name) => name.endsWith(".json"))
        .sort()
    : [];
  for (const file of files) {
    const match = /^(.+\.v\d+)\.(valid(?:-[a-z0-9-]+)?|invalid-[a-z0-9-]+)\.json$/.exec(file);
    if (!match) {
      failures.push(`${file}: a fixture is <type>.v<n>.valid[-what].json or .invalid-<rule>.json`);
      continue;
    }
    const [, key, verdict] = match;
    const validate = validators.get(key);
    if (!validate) {
      failures.push(`${file}: no schema ${key}`);
      continue;
    }
    const fixture = JSON.parse(fs.readFileSync(path.join(fixtureDir, file), "utf8"));
    const expected = verdict.startsWith("valid");
    const [, fixtureType] = /^(.+)\.v\d+$/.exec(key);
    const broken = brokenInvariants(fixtureType, fixture);
    const schemaAccepts = validate(fixture);
    if ((schemaAccepts && broken.length === 0) !== expected) {
      failures.push(
        `${file}: expected ${expected ? "acceptance" : "rejection"}; ${ajv.errorsText(validate.errors)}${broken.length ? `; breaks ${broken.join(", ")}` : ""}`,
      );
      continue;
    }
    if (!expected) {
      const rule = verdict.slice("invalid-".length);
      const holds = broken.includes(rule) || ruleHolds(rule, validate.errors);
      if (holds !== true) {
        failures.push(
          `${file}: ${holds || "refused, but not for the rule its name states"} — ${ajv.errorsText(validate.errors)}`,
        );
        continue;
      }
    }
    const counts = coverage.get(key);
    if (expected) counts.valid += 1;
    else counts.invalid += 1;
    // A consumer of the previous version reads this body unchanged (FR-002).
    const [, type, version] = /^(.+)\.v(\d+)$/.exec(key);
    const older = validators.get(`${type}.v${Number(version) - 1}`);
    if (expected && older && !older(fixture)) {
      failures.push(
        `${file}: a v${version} body the v${Number(version) - 1} schema refuses — ${ajv.errorsText(older.errors)}`,
      );
    }
  }
  for (const [key, counts] of coverage) {
    if (counts.valid === 0)
      failures.push(`${key}: no accepted fixture — the schema proved nothing`);
    if (counts.invalid === 0) {
      failures.push(`${key}: no refused fixture — a schema that accepts anything would pass`);
    }
  }
  return { failures, coverage };
}

/** `/docs/api` names every type beside its newest version. */
function checkDocs(schemas) {
  const failures = [];
  const page = fs.readFileSync(docsPage, "utf8");
  const newest = new Map();
  for (const entry of schemas)
    newest.set(entry.type, Math.max(newest.get(entry.type) ?? 0, entry.version));
  for (const [type, version] of newest) {
    const row = new RegExp(`type: "${type.replace(/\./g, "\\.")}",\\s*version: ${version}\\b`);
    if (!row.test(page)) {
      failures.push(`/docs/api has no catalogue row for ${type} at version ${version}`);
    }
  }
  return failures;
}

function run() {
  const schemas = loadSchemas();
  const { ajv, validators } = compile(schemas);
  const failures = [...checkSchemas(schemas)];
  const fixtures = checkFixtures(schemas, validators, ajv);
  failures.push(...fixtures.failures, ...checkDocs(schemas));
  if (schemas.length === 0) failures.push("no schemas at all — the gate would pass on nothing");
  if (failures.length > 0) {
    process.stderr.write(`${failures.join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  const total = [...fixtures.coverage.values()].reduce((sum, c) => sum + c.valid + c.invalid, 0);
  process.stdout.write(
    `validated ${schemas.length} strict event schemas against ${total} fixtures; ` +
      "every version a superset of the one before, every type on /docs/api\n",
  );
}

/**
 * Proof the gate can say no — by breaking the real recorded fixture and the real schemas, so a
 * gate that stopped reading either cannot pass.
 */
function selfTest() {
  const problems = [];
  const schemas = loadSchemas();
  const { validators } = compile(schemas);
  const validate = validators.get("time.slot_won.v2");
  const recorded = JSON.parse(
    fs.readFileSync(path.join(fixtureDir, "time.slot_won.v2.valid.json"), "utf8"),
  );
  if (!validate?.(structuredClone(recorded))) {
    problems.push("the recorded time.slot_won v2 fixture was refused");
  }
  const missing = structuredClone(recorded);
  delete missing.slot_id;
  if (validate?.(missing)) problems.push("a time.slot_won v2 without slot_id was accepted");
  const metered = structuredClone(recorded);
  metered.sale_type = "metered";
  if (validate?.(metered)) problems.push("a sale_type outside the catalogue was accepted");
  const sloppy = structuredClone(recorded);
  sloppy.price.seller_fee_minor = "450";
  if (validate?.(sloppy)) problems.push("a money field as a string was accepted");

  // The superset rule: a v2 that dropped a field v1 had must be refused by the schema check.
  const broken = schemas.map((entry) => structuredClone(entry));
  const v2 = broken.find((entry) => entry.type === "time.slot_won" && entry.version === 2);
  delete v2.schema.properties.escrow;
  v2.schema.required = v2.schema.required.filter((name) => name !== "escrow");
  if (checkSchemas(broken).length === 0) problems.push("a v2 that dropped a v1 field passed");
  if (checkSchemas(schemas).length !== 0) problems.push("the real schemas fail the schema rules");
  // A pinned version is refused: it would make a later version's body fail an earlier schema.
  const pinned = schemas.map((entry) => structuredClone(entry));
  const lapsed = pinned.find((entry) => entry.type === "auction.lapsed");
  lapsed.schema.properties.schema_version = { const: 1 };
  if (checkSchemas(pinned).length === 0) problems.push("a schema pinning schema_version passed");

  // A6's control: the recorded payout with a line dropped breaks the sum, though its schema holds.
  const payout = JSON.parse(
    fs.readFileSync(path.join(fixtureDir, "payout.paid.v1.valid-workspace-two-lines.json"), "utf8"),
  );
  if (brokenInvariants("payout.paid", payout).length !== 0) {
    problems.push("the recorded two-line payout was found unreconciled");
  }
  const dropped = structuredClone(payout);
  dropped.lines.pop();
  if (!validators.get("payout.paid.v1")?.(dropped)) {
    problems.push("the line-dropped payout should be schema-valid, so only the sum can catch it");
  }
  if (!brokenInvariants("payout.paid", dropped).includes("lines-unreconciled")) {
    problems.push("a payout with a line dropped passed the sum check");
  }

  // The rules between and within fields, each planted on a recorded body.
  const refundValidate = validators.get("money.refund_started.v2");
  const recordedRefund = (name) =>
    JSON.parse(
      fs.readFileSync(path.join(fixtureDir, `money.refund_started.v2.${name}.json`), "utf8"),
    );
  const refund = recordedRefund("valid");
  if (!refundValidate?.(structuredClone(refund))) {
    problems.push("the recorded refund of a sale was refused");
  }
  if (!refundValidate?.(recordedRefund("valid-no-sale"))) {
    problems.push("the recorded refund of no sale was refused");
  }
  const strayed = structuredClone(refund);
  strayed.slot_id = null;
  if (refundValidate?.(strayed)) problems.push("a refund naming a sale and no slot was accepted");
  if (ruleHolds("slot-without-sale", refundValidate?.errors) === true) {
    problems.push("a refund naming no slot passed as one naming a slot without its sale");
  }
  const orphaned = structuredClone(refund);
  orphaned.buyer = null;
  if (refundValidate?.(orphaned)) problems.push("a refund naming a slot and no buyer was accepted");
  const listingValidate = validators.get("listing.updated.v1");
  const listing = JSON.parse(
    fs.readFileSync(path.join(fixtureDir, "listing.updated.v1.valid.json"), "utf8"),
  );
  if (!listingValidate?.(structuredClone(listing))) {
    problems.push("the recorded listing change was refused");
  }
  const unchanged = structuredClone(listing);
  unchanged.changed = [];
  if (listingValidate?.(unchanged)) problems.push("a listing change naming no term was accepted");
  const twice = structuredClone(listing);
  twice.changed = [listing.changed[0], listing.changed[0]];
  if (listingValidate?.(twice)) problems.push("a listing change naming a term twice was accepted");
  const unpaid = structuredClone(payout);
  unpaid.lines = [];
  if (validators.get("payout.paid.v1")?.(unpaid)) {
    problems.push("a payout with no lines was accepted by its schema");
  }

  // A negative is held to the rule its name states: a kind refused is not a sale type refused.
  const robot = structuredClone(recorded);
  robot.kind = "robot";
  validate?.(robot);
  if (ruleHolds("kind-robot", validate?.errors) !== true) {
    problems.push("the kind rule did not recognise a refused kind");
  }
  if (ruleHolds("sale-type-metered", validate?.errors) === true) {
    problems.push("a fixture refused for its kind passed as pinning the sale type");
  }
  if (ruleHolds("missing-slot-id", validate?.errors) === true) {
    problems.push("a fixture with its slot id present passed as missing it");
  }

  if (problems.length > 0) {
    process.stderr.write(`self-test failed:\n${problems.map((p) => `  - ${p}`).join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  process.stdout.write(
    "self-test passed: the gate accepts the recorded fixture and refuses each planted break\n",
  );
}

if (process.argv.includes("--self-test")) selfTest();
else run();
