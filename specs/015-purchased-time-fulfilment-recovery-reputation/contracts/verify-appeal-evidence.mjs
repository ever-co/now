// Verifies `appeal-evidence.schema.json` against every `examples/appeal-evidence-*.json` fixture.
//
// Why it exists: D109 lifted D87's upload ban for evidence files, and its binding constraint 4 says
// the specs enforcing the ban are revised, not switched off. The schema now admits server-issued
// Feature 027 upload ids and must go on refusing a client-supplied storage locator, inline bytes,
// a verified label and fetched link content. A schema change nobody executes is a claim, so this
// runs every fixture, requires each negative to fail for its NAMED reason, and refuses an unclaimed
// fixture. `--self-test` breaks the schema in memory, one rule at a time, and proves each break is
// caught — a verifier that passes a broken schema would report green for ever.
//
// The rules the self-test breaks are DERIVED from the schema, not listed by hand: every `const`,
// `enum`, `pattern`, `minimum`, `maximum`, `maxItems`, `uniqueItems: true` and
// `additionalProperties: false` reachable through `properties`, `$defs`, `items` and an `allOf`
// branch's `then`. A hand list pinned only the rules its author thought of: with it, a file labelled
// verified, a link labelled verified, a storage key or URL in `upload_id`, an uncapped file size and
// stored or scanned link content all stayed green. Now a rule added to the schema without a fixture
// that catches its removal fails the self-test. Not derived, and so not claimed: `type`,
// `required`, `format`, string lengths, `anyOf` branches, and `if` conditions (deleting a keyword
// inside an `if` narrows what passes rather than widening it).
//
// Run: node specs/015-purchased-time-fulfilment-recovery-reputation/contracts/verify-appeal-evidence.mjs [--self-test]
import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const Ajv2020 = require("ajv/dist/2020").default;
const addFormats = require("ajv-formats");

const contractDirectory = dirname(fileURLToPath(import.meta.url));
const exampleDirectory = join(contractDirectory, "examples");
const schemaPath = join(contractDirectory, "appeal-evidence.schema.json");

const fileKinds = ["image/png", "image/jpeg", "image/webp"];
const uploadIdPattern = "^[0-9A-HJKMNP-TV-Z]{26}$";

const expectations = [
  { file: "appeal-evidence-valid.json", valid: true },
  { file: "appeal-evidence-valid-files.json", valid: true },
  {
    file: "appeal-evidence-invalid-upload.json",
    valid: false,
    error: {
      instancePath: "/files/0",
      keyword: "additionalProperties",
      param: "additionalProperty",
      value: "object_key",
    },
  },
  {
    file: "appeal-evidence-invalid-inline-bytes.json",
    valid: false,
    error: {
      instancePath: "",
      keyword: "additionalProperties",
      param: "additionalProperty",
      value: "encrypted_content",
    },
  },
  {
    file: "appeal-evidence-invalid-file-credential.json",
    valid: false,
    error: {
      instancePath: "/source/credential_kind",
      keyword: "const",
      param: "allowedValue",
      value: "human_session",
    },
  },
  {
    file: "appeal-evidence-invalid-too-many-files.json",
    valid: false,
    error: { instancePath: "/files", keyword: "maxItems", param: "limit", value: 10 },
  },
  {
    file: "appeal-evidence-invalid-file-kind.json",
    valid: false,
    error: {
      instancePath: "/files/0/kind",
      keyword: "enum",
      param: "allowedValues",
      value: fileKinds,
    },
  },
  {
    file: "appeal-evidence-invalid-fetch.json",
    valid: false,
    error: {
      instancePath: "/linked_content_fetched",
      keyword: "const",
      param: "allowedValue",
      value: false,
    },
  },
  {
    file: "appeal-evidence-invalid-verified.json",
    valid: false,
    error: {
      instancePath: "/verification_status",
      keyword: "const",
      param: "allowedValue",
      value: "unverified",
    },
  },
  // D109 binding constraint 8: an uploaded file is not verified evidence.
  {
    file: "appeal-evidence-invalid-file-verified.json",
    valid: false,
    error: {
      instancePath: "/files/0/verification_status",
      keyword: "const",
      param: "allowedValue",
      value: "unverified",
    },
  },
  // D87's link rule, kept by D109: never present link evidence as verified. The record-level label
  // in this fixture stays `unverified`, so only the link's own rule can refuse it.
  {
    file: "appeal-evidence-invalid-link-verified.json",
    valid: false,
    error: {
      instancePath: "/links/0/verification_status",
      keyword: "const",
      param: "allowedValue",
      value: "unverified",
    },
  },
  // A storage key or a URL carried inside `upload_id` is still a client-supplied locator.
  {
    file: "appeal-evidence-invalid-upload-id-storage-key.json",
    valid: false,
    error: {
      instancePath: "/files/0/upload_id",
      keyword: "pattern",
      param: "pattern",
      value: uploadIdPattern,
    },
  },
  {
    file: "appeal-evidence-invalid-upload-id-url.json",
    valid: false,
    error: {
      instancePath: "/files/0/upload_id",
      keyword: "pattern",
      param: "pattern",
      value: uploadIdPattern,
    },
  },
  {
    file: "appeal-evidence-invalid-file-not-server-derived.json",
    valid: false,
    error: {
      instancePath: "/files/0/server_derived",
      keyword: "const",
      param: "allowedValue",
      value: true,
    },
  },
  // D109 item 7's size limit, at the Feature 027 proposal's 5 MB (awaiting approval).
  {
    file: "appeal-evidence-invalid-file-too-large.json",
    valid: false,
    error: {
      instancePath: "/files/0/byte_length",
      keyword: "maximum",
      param: "limit",
      value: 5242880,
    },
  },
  {
    file: "appeal-evidence-invalid-file-empty.json",
    valid: false,
    error: { instancePath: "/files/0/byte_length", keyword: "minimum", param: "limit", value: 1 },
  },
  {
    file: "appeal-evidence-invalid-file-admission.json",
    valid: false,
    error: {
      instancePath: "/files/0/admission",
      keyword: "const",
      param: "allowedValue",
      value: "image_re_encoded",
    },
  },
  {
    file: "appeal-evidence-invalid-duplicate-file.json",
    valid: false,
    error: { instancePath: "/files", keyword: "uniqueItems", param: "j", value: 0 },
  },
  // D87, kept by D109: linked content is never stored or scanned ("Content scanning does not come
  // back"), and a link carries no fetched metadata.
  {
    file: "appeal-evidence-invalid-linked-content-stored.json",
    valid: false,
    error: {
      instancePath: "/linked_content_stored",
      keyword: "const",
      param: "allowedValue",
      value: false,
    },
  },
  {
    file: "appeal-evidence-invalid-linked-content-scanned.json",
    valid: false,
    error: {
      instancePath: "/linked_content_scanned",
      keyword: "const",
      param: "allowedValue",
      value: false,
    },
  },
  {
    file: "appeal-evidence-invalid-link-preview.json",
    valid: false,
    error: {
      instancePath: "/links/0",
      keyword: "additionalProperties",
      param: "additionalProperty",
      value: "preview_title",
    },
  },
  {
    file: "appeal-evidence-invalid-link-scheme.json",
    valid: false,
    error: {
      instancePath: "/links/0/url_as_given",
      keyword: "pattern",
      param: "pattern",
      value: "^[Hh][Tt][Tt][Pp][Ss]?://",
    },
  },
  {
    file: "appeal-evidence-invalid-too-many-links.json",
    valid: false,
    error: { instancePath: "/links", keyword: "maxItems", param: "limit", value: 32 },
  },
  // D109 Amends D78 §6: the 180-day purge is for evidence files, in Feature 027. This record's text
  // and links keep the interim state.
  {
    file: "appeal-evidence-invalid-retention-state.json",
    valid: false,
    error: {
      instancePath: "/retention_state",
      keyword: "const",
      param: "allowedValue",
      value: "dispute_lifetime_pending_q4",
    },
  },
  {
    file: "appeal-evidence-invalid-privacy-class.json",
    valid: false,
    error: {
      instancePath: "/privacy_class",
      keyword: "const",
      param: "allowedValue",
      value: "restricted_appeal_evidence",
    },
  },
  {
    file: "appeal-evidence-invalid-source-extra.json",
    valid: false,
    error: {
      instancePath: "/source",
      keyword: "additionalProperties",
      param: "additionalProperty",
      value: "on_behalf_of_party_id",
    },
  },
  {
    file: "appeal-evidence-invalid-source-not-server-derived.json",
    valid: false,
    error: {
      instancePath: "/source/server_derived",
      keyword: "const",
      param: "allowedValue",
      value: true,
    },
  },
  {
    file: "appeal-evidence-invalid-credential-kind.json",
    valid: false,
    error: {
      instancePath: "/source/credential_kind",
      keyword: "enum",
      param: "allowedValues",
      value: ["human_session", "api_key", "delegated_credential"],
    },
  },
  {
    file: "appeal-evidence-invalid-credential-version.json",
    valid: false,
    error: {
      instancePath: "/source/credential_version",
      keyword: "minimum",
      param: "limit",
      value: 1,
    },
  },
  {
    file: "appeal-evidence-invalid-id.json",
    valid: false,
    error: {
      instancePath: "/appeal_id",
      keyword: "pattern",
      param: "pattern",
      value: "^[A-Za-z0-9][A-Za-z0-9_.:-]*$",
    },
  },
  {
    file: "appeal-evidence-invalid-submission-digest.json",
    valid: false,
    error: {
      instancePath: "/submission_sha256",
      keyword: "pattern",
      param: "pattern",
      value: "^[a-f0-9]{64}$",
    },
  },
];

function loadFixtures() {
  const fixtures = new Map();
  for (const name of readdirSync(exampleDirectory)) {
    if (name.startsWith("appeal-evidence-") && name.endsWith(".json")) {
      fixtures.set(name, JSON.parse(readFileSync(join(exampleDirectory, name), "utf8")));
    }
  }
  return fixtures;
}

// Throws on the first disagreement; returns the number of assertions on success.
function verify(schema, fixtures) {
  const ajv = new Ajv2020({ allErrors: true, strict: true });
  addFormats(ajv);
  const validate = ajv.compile(schema);
  const claimed = new Set();
  for (const expectation of expectations) {
    if (claimed.has(expectation.file)) throw new Error(`${expectation.file}: claimed twice`);
    claimed.add(expectation.file);
    const document = fixtures.get(expectation.file);
    if (!document) throw new Error(`${expectation.file}: fixture missing`);
    const actual = validate(document);
    if (actual !== expectation.valid) {
      throw new Error(
        `${expectation.file}: expected ${expectation.valid ? "valid" : "invalid"}; ${ajv.errorsText(validate.errors, { separator: " | " })}`,
      );
    }
    if (!expectation.valid) {
      const { instancePath, keyword, param, value } = expectation.error;
      const matched = validate.errors?.some(
        (error) =>
          error.instancePath === instancePath &&
          error.keyword === keyword &&
          Object.hasOwn(error.params, param) &&
          JSON.stringify(error.params[param]) === JSON.stringify(value),
      );
      if (!matched) {
        throw new Error(
          `${expectation.file}: failed for the wrong reason; expected ${JSON.stringify(expectation.error)}, got ${ajv.errorsText(validate.errors, { separator: " | " })}`,
        );
      }
    }
  }
  const unclaimed = [...fixtures.keys()].filter((name) => !claimed.has(name));
  if (unclaimed.length) throw new Error(`unclaimed fixtures: ${unclaimed.join(", ")}`);
  return claimed.size;
}

// Keywords whose removal widens what the schema admits. `uniqueItems` and `additionalProperties`
// count only in their refusing form.
const valueKeywords = ["const", "enum", "pattern", "minimum", "maximum", "maxItems"];

const escapePointer = (segment) => segment.replaceAll("~", "~0").replaceAll("/", "~1");
const unescapePointer = (segment) => segment.replaceAll("~1", "/").replaceAll("~0", "~");

// Every rule-bearing keyword in the schema, as a JSON pointer to the keyword itself.
function deriveRules(schema) {
  const rules = [];
  const visit = (node, pointer) => {
    if (node === null || typeof node !== "object" || Array.isArray(node)) return;
    for (const keyword of valueKeywords) {
      if (Object.hasOwn(node, keyword)) rules.push(`${pointer}/${keyword}`);
    }
    if (node.uniqueItems === true) rules.push(`${pointer}/uniqueItems`);
    if (node.additionalProperties === false) rules.push(`${pointer}/additionalProperties`);
    for (const container of ["properties", "$defs"]) {
      for (const [name, child] of Object.entries(node[container] ?? {})) {
        visit(child, `${pointer}/${container}/${escapePointer(name)}`);
      }
    }
    if (node.items) visit(node.items, `${pointer}/items`);
    (node.allOf ?? []).forEach((branch, index) => {
      if (branch?.then) visit(branch.then, `${pointer}/allOf/${index}/then`);
    });
  };
  visit(schema, "");
  return rules;
}

function deleteAt(schema, pointer) {
  const segments = pointer.split("/").slice(1).map(unescapePointer);
  const keyword = segments.pop();
  let parent = schema;
  for (const segment of segments) parent = parent[segment];
  if (!Object.hasOwn(parent, keyword)) throw new Error(`self-test: ${pointer} does not resolve`);
  delete parent[keyword];
}

const schema = JSON.parse(readFileSync(schemaPath, "utf8"));
const fixtures = loadFixtures();

if (process.argv.includes("--self-test")) {
  const derived = deriveRules(schema);
  // The D87/D109 rules the preflight step names, each with what its absence would allow. If the
  // walk stops reaching one, or the schema loses one, the self-test fails here instead of quietly
  // deriving fewer mutations.
  const named = [
    ["a file reference accepts a client locator", "/$defs/EvidenceFileRef/additionalProperties"],
    ["the record accepts inline bytes", "/additionalProperties"],
    ["an upload id may be any string", "/$defs/EvidenceFileRef/properties/upload_id/pattern"],
    [
      "a file may be labelled verified",
      "/$defs/EvidenceFileRef/properties/verification_status/const",
    ],
    [
      "a link may be labelled verified",
      "/$defs/SubmittedLink/properties/verification_status/const",
    ],
    ["the record may be labelled verified", "/properties/verification_status/const"],
    ["linked content may be fetched", "/properties/linked_content_fetched/const"],
    ["linked content may be stored", "/properties/linked_content_stored/const"],
    ["linked content may be scanned", "/properties/linked_content_scanned/const"],
    ["a link may carry fetched metadata", "/$defs/SubmittedLink/additionalProperties"],
    ["no file count cap", "/properties/files/maxItems"],
    ["no file size cap", "/$defs/EvidenceFileRef/properties/byte_length/maximum"],
    ["any file kind", "/$defs/EvidenceFileRef/properties/kind/enum"],
    [
      "a file reference need not be server-derived",
      "/$defs/EvidenceFileRef/properties/server_derived/const",
    ],
  ];
  const labels = new Map(named.map(([label, pointer]) => [pointer, label]));
  const lost = named.filter(([, pointer]) => !derived.includes(pointer));
  if (lost.length) {
    throw new Error(
      `self-test: the schema no longer carries, or the walk no longer reaches, ${lost.map(([label, pointer]) => `${pointer} (without it, ${label})`).join(", ")}`,
    );
  }
  // Each mutation removes exactly one rule. The self-test passes only if `verify` rejects every
  // mutated schema, which proves a fixture exists that the rule is the only thing refusing.
  const mutations = [
    ...derived.map((pointer) => [
      labels.get(pointer) ?? `${pointer} is deleted`,
      (s) => deleteAt(s, pointer),
    ]),
    // Structure the walk does not model: removing these widens the schema in ways a single keyword
    // deletion cannot express.
    ["the record has no files", (s) => delete s.properties.files],
    ["any credential may attach files", (s) => delete s.allOf],
  ];
  for (const [label, mutate] of mutations) {
    const broken = structuredClone(schema);
    mutate(broken);
    let caught = false;
    try {
      verify(broken, fixtures);
    } catch (error) {
      // A mutation that breaks schema COMPILATION would be caught too, and would prove nothing
      // about the fixtures. Only a fixture disagreement counts.
      caught = /^appeal-evidence-[a-z0-9-]+\.json: /.test(error.message);
    }
    if (!caught) throw new Error(`self-test: a schema where ${label} was not refused by a fixture`);
  }
  const extra = new Map(fixtures);
  extra.set("appeal-evidence-unclaimed.json", {});
  let caughtUnclaimed = false;
  try {
    verify(schema, extra);
  } catch {
    caughtUnclaimed = true;
  }
  if (!caughtUnclaimed) throw new Error("self-test: an unclaimed fixture was not refused");
  // The control: the real schema verifies, so the refusals above are about the mutations.
  verify(schema, fixtures);
  console.log(
    `appeal-evidence self-test: ${mutations.length + 1} broken inputs refused (${derived.length} rules derived from the schema), control verified`,
  );
} else {
  const count = verify(schema, fixtures);
  console.log(`appeal-evidence contract verified: 1 strict schema, ${count} fixture assertions`);
}
