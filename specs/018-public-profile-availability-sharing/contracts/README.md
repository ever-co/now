# Contract verification

Compile every `*.schema.json` as JSON Schema draft 2020-12 in strict mode with format validation enabled, then apply the following fixture expectations. A negative fixture passing validation is a failure. `fixture-manifest.json` is the machine-readable inventory; `verify-contracts.mjs` rejects an unclaimed, missing, duplicated, or wrongly classified fixture.

| Schema | Must pass | Must fail |
|---|---|---|
| `public-profile.schema.json` | `examples/public-profile.valid.json`, `examples/public-profile.valid-agent.json` | `examples/public-profile.invalid-buyer-identity.json`, `examples/public-profile.invalid-unverified-evidence.json`, `examples/public-profile.invalid-agent-operator.json` |
| `public-profile.schema.json#/$defs/Offer` | `examples/offer.valid-block.json` | `examples/offer.invalid-pricing-mode.json` |
| `profile-command.schema.json` | `examples/profile-command.valid-replace.json`, `examples/profile-command.valid-verification-result.json`, `examples/profile-command.valid-verification-revocation.json` | `examples/profile-command.invalid-provider-secret.json`, `examples/profile-command.invalid-verification-binding.json`, `examples/profile-command.invalid-unavailable-ranges.json`, `examples/profile-command.invalid-upload.json` |
| `outbound-attribution.schema.json` | `examples/outbound-attribution.valid.json` | `examples/outbound-attribution.invalid-visitor-id.json`, `examples/outbound-attribution.invalid-unsigned.json` |
| `profile-event.schema.json` | `examples/profile-event.valid.json` | `examples/profile-event.invalid-private-payload.json`, `examples/profile-event.invalid-empty-sections.json` |
| `oauth-continuation.schema.json` | `examples/oauth-continuation.valid.json` | `examples/oauth-continuation.invalid-open-redirect.json` |
| `feature011-action-run.schema.json` | `examples/feature011-action-run.valid.json` | `examples/feature011-action-run.invalid-local-status.json` |
| `dependency-lock.schema.json` | `examples/dependency-lock.valid.json` | `examples/dependency-lock.invalid-enabled-blocker.json` |
| `feature018-evidence.schema.json` | `examples/feature018-evidence.valid.json` | semantic mutation controls in `examples/feature018-evidence.known-bad.json` |
| `feature018-known-bad.schema.json` | `examples/feature018-evidence.known-bad.json` | generated duplicate/missing/unknown mutation controls in the verifier self-test |

Install or expose AJV 8.17.1 and `ajv-formats` 3.0.1, then run `node contracts/verify-contracts.mjs`. After schema validation, run `node contracts/verify-release-evidence.mjs contracts/examples/feature018-evidence.valid.json --sha aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa --dependency-lock contracts/examples/dependency-lock.valid.json --self-test` from this package. The script verifies the dependency-lock bytes, one repository/SHA/run, real-runtime passing lanes, corpus floor, disabled unresolved gates, disabled incompatible dependencies, required negative controls, and all eight known-bad mutations. Schema-only success is insufficient.

The OpenAPI document composes the schemas by relative reference and must lint with zero warnings using `redocly.yaml`. That configuration disables only the generic “operation must have a 2xx response” rule because `/out/{id}` is intentionally redirect-only; adding a fictional success body would weaken the contract. Profile mutation paths are documented as dormant until exact F011 registry tuples exist, and their responses compose only `feature011-action-run.schema.json`. The command, OAuth binding, dependency, evidence, and event contracts are seams at the existing API boundary; they authorize no new service, writer, payout control, upload surface, or transport.

**D109.** Profile media uploads are allowed, including the existing avatar route `PUT /v1/my/avatar`. These contracts carry none of it: the profile command carries no upload, file or attachment field, and `examples/profile-command.invalid-upload.json` must keep failing on `/profile` `additionalProperties` `upload`. Picture bytes enter only through the dedicated avatar route, specified with its storage, disarm and scan seam in `specs/027-uploads-media-storage/`.
