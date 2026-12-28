import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const Ajv2020 = require("ajv/dist/2020").default;
const addFormats = require("ajv-formats");
const contractDirectory = dirname(fileURLToPath(import.meta.url));
const exampleDirectory = join(contractDirectory, "examples");
const manifest = JSON.parse(readFileSync(join(contractDirectory, "fixture-manifest.json"), "utf8"));
const ajv = new Ajv2020({ allErrors: true, strict: true });
addFormats(ajv);

const schemaFiles = readdirSync(contractDirectory)
  .filter((name) => name.endsWith(".schema.json"))
  .sort();
const schemaIds = new Map();
for (const name of schemaFiles) {
  const schema = JSON.parse(readFileSync(join(contractDirectory, name), "utf8"));
  if (!schema.$id) throw new Error(`${name}: missing $id`);
  if (schemaIds.has(schema.$id)) throw new Error(`${name}: duplicate $id ${schema.$id}`);
  schemaIds.set(name, schema.$id);
  ajv.addSchema(schema);
}
for (const [name, id] of schemaIds) {
  if (!ajv.getSchema(id)) throw new Error(`${name}: strict compilation failed`);
}

if (
  manifest.contract_version !== "feature018-fixture-manifest.v1" ||
  !Array.isArray(manifest.suites)
) {
  throw new Error("fixture-manifest.json: unsupported shape or contract version");
}

const claimedFixtures = new Map();
let assertionCount = 0;
for (const suite of manifest.suites) {
  if (!schemaIds.has(suite.schema)) throw new Error(`unknown suite schema ${suite.schema}`);
  const schemaKey = `${schemaIds.get(suite.schema)}${suite.fragment ?? ""}`;
  const validate = ajv.getSchema(schemaKey);
  if (!validate) throw new Error(`unresolved suite schema ${schemaKey}`);
  for (const [expectation, entries] of [
    [true, suite.passes],
    [false, suite.fails],
  ]) {
    if (!Array.isArray(entries)) throw new Error(`${suite.schema}: passes/fails must be arrays`);
    for (const entry of entries) {
      const name = expectation ? entry : entry?.file;
      const expectedError = expectation ? null : entry?.error;
      if (
        typeof name !== "string" ||
        (!expectation && (!expectedError || typeof expectedError !== "object"))
      ) {
        throw new Error(`${suite.schema}: invalid fixture expectation entry`);
      }
      if (claimedFixtures.has(name)) throw new Error(`${name}: duplicate fixture claim`);
      const document = JSON.parse(readFileSync(join(exampleDirectory, name), "utf8"));
      const actual = validate(document);
      if (actual !== expectation) {
        throw new Error(
          `${name}: expected ${expectation ? "valid" : "invalid"}; ${ajv.errorsText(validate.errors, { separator: " | " })}`,
        );
      }
      if (!expectation) {
        const matchedExpectedReason = validate.errors?.some(
          (error) =>
            error.instancePath === expectedError.instance_path &&
            error.keyword === expectedError.keyword &&
            Object.hasOwn(error.params, expectedError.parameter) &&
            JSON.stringify(error.params[expectedError.parameter]) ===
              JSON.stringify(expectedError.value),
        );
        if (!matchedExpectedReason) {
          throw new Error(
            `${name}: failed for the wrong reason; expected ${JSON.stringify(expectedError)}`,
          );
        }
      }
      claimedFixtures.set(name, expectation);
      assertionCount += 1;
    }
  }
}

const exampleFiles = readdirSync(exampleDirectory)
  .filter((name) => name.endsWith(".json"))
  .sort();
const unclaimed = exampleFiles.filter((name) => !claimedFixtures.has(name));
const missing = [...claimedFixtures.keys()].filter((name) => !exampleFiles.includes(name));
if (unclaimed.length || missing.length) {
  throw new Error(
    `fixture inventory mismatch: unclaimed=${unclaimed.join(",") || "none"}; missing=${missing.join(",") || "none"}`,
  );
}

console.log(
  `feature018 contracts verified: ${schemaFiles.length} strict schemas, ${assertionCount} fixture assertions`,
);
