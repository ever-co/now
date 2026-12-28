"use strict";

/**
 * Feature 016's contract gate: four strict schemas, every named fixture, and proof it can fail.
 *
 * ## Why it has a coverage floor and a self-test
 *
 * `tools/preflight.sh` runs this file (and its self-test), and `ajv` is a root dev dependency. A
 * contract gate nobody runs leaves its fixtures — eleven of them deliberately invalid, each pinning
 * a specific rule — unchecked against the schema they were written for.
 *
 * FR-083 asks for exactly this and for its failure mode: *"Contract validation MUST strict-compile
 * OpenAPI 3.1 and every JSON Schema, validate all positive fixtures, reject every named negative
 * fixture, and fail when a required validator or fixture is skipped, pending, retried away,
 * unselected, or absent."* The last clause needs a floor: with an empty `examples/` directory the
 * loop below would run zero times and the script would print success.
 * That is the vacuous-green shape the repo already refuses everywhere else, so the coverage floor
 * and the self-test are here for the same reason every other checker in `tools/` has one.
 *
 * Run: `node specs/016-public-marketplace-discovery/contracts/validate-contracts.cjs`
 * Self-test: the same with `--self-test`, which plants a fixture that MUST be rejected and a
 * control that must not be, and fails if the validator cannot tell them apart.
 */

const fs = require("node:fs");
const path = require("node:path");
const Ajv2020 = require("ajv/dist/2020").default;
const addFormats = require("ajv-formats");

const contractDir = __dirname;
const exampleDir = path.join(contractDir, "examples");
const FAMILIES = ["public-discovery", "discovery-event", "page-route-manifest", "crawler-manifest"];
const schemas = new Map(
  FAMILIES.map((name) => [
    name,
    JSON.parse(fs.readFileSync(path.join(contractDir, `${name}.schema.json`), "utf8")),
  ]),
);

const ajv = new Ajv2020({ strict: true, allErrors: true });
addFormats(ajv);
for (const schema of schemas.values()) ajv.addSchema(schema);

const validators = new Map([...schemas].map(([name, schema]) => [name, ajv.getSchema(schema.$id)]));
const failures = [];

/** How many positive and negative fixtures each family was actually asked to judge. */
const coverage = new Map(FAMILIES.map((name) => [name, { valid: 0, invalid: 0 }]));

for (const file of fs
  .readdirSync(exampleDir)
  .filter((name) => name.endsWith(".json"))
  .sort()) {
  const family = [...validators.keys()].find((name) => file.startsWith(`${name}.`));
  if (!family) {
    failures.push(`${file}: fixture name has no schema family`);
    continue;
  }

  const fixture = JSON.parse(fs.readFileSync(path.join(exampleDir, file), "utf8"));
  const validate = validators.get(family);
  const accepted = validate(fixture);
  const expected = file.includes(".invalid-") ? false : file.includes(".valid") ? true : null;
  if (expected === null) {
    failures.push(`${file}: fixture name must contain .valid or .invalid-`);
  } else if (accepted !== expected) {
    failures.push(
      `${file}: expected ${expected ? "acceptance" : "rejection"}; ${ajv.errorsText(validate.errors)}`,
    );
  } else {
    const counts = coverage.get(family);
    if (expected) counts.valid += 1;
    else counts.invalid += 1;
  }
}

/**
 * A schema nobody exercised is not a schema that passed.
 *
 * Both directions are required per family, and for different reasons: with no positive fixture a
 * schema that rejects everything looks perfect, and with no negative one a schema that accepts
 * everything looks exactly the same. Deleting a fixture file is the cheapest way to make this
 * gate stop testing something, so it is also the thing the floor is aimed at.
 */
for (const [family, counts] of coverage) {
  if (counts.valid === 0)
    failures.push(`${family}: no accepted fixture — the schema proved nothing`);
  if (counts.invalid === 0) {
    failures.push(`${family}: no rejected fixture — a schema that accepts anything would pass`);
  }
}

/**
 * Proof the validator can say no.
 *
 * Not a substitute for the negative fixtures — those pin named product rules, this pins the
 * mechanism. It takes the package's own valid board snapshot, breaks one required thing, and
 * requires a rejection; then re-runs the untouched original and requires an acceptance, so a
 * validator that rejected everything could not pass either half.
 */
function selfTest() {
  const problems = [];
  const validate = validators.get("public-discovery");
  const original = JSON.parse(
    fs.readFileSync(path.join(exampleDir, "public-discovery.valid.board.json"), "utf8"),
  );

  if (!validate(structuredClone(original))) {
    problems.push(`the control fixture was rejected: ${ajv.errorsText(validate.errors)}`);
  }

  const broken = structuredClone(original);
  broken.projection.contract_version = 12345; // a string field handed a number
  if (validate(broken)) problems.push("a fixture with a numeric contract_version was accepted");

  const emptied = structuredClone(original);
  delete emptied.projection;
  if (validate(emptied)) {
    problems.push(
      "a fixture with no projection — no version, no as-of, no watermark — was accepted",
    );
  }

  if (problems.length > 0) {
    process.stderr.write(`self-test failed:\n${problems.map((p) => `  - ${p}`).join("\n")}\n`);
    process.exitCode = 1;
    return;
  }
  process.stdout.write("self-test passed: the validator accepts the control and rejects a break\n");
}

if (process.argv.includes("--self-test")) {
  selfTest();
} else if (failures.length > 0) {
  process.stderr.write(`${failures.join("\n")}\n`);
  process.exitCode = 1;
} else {
  const total = [...coverage.values()].reduce((sum, c) => sum + c.valid + c.invalid, 0);
  process.stdout.write(
    `validated ${schemas.size} strict schemas against ${total} fixtures ` +
      `(${[...coverage].map(([f, c]) => `${f} ${c.valid}+/${c.invalid}-`).join(", ")})\n`,
  );
}
