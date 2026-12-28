# Data model: MVP verification evidence

These are artifact entities, not product database tables. They are serialized into an immutable
evidence bundle and validated before a feature or release claim is accepted.

## FeatureEvidence

| Field | Meaning |
|---|---|
| `schema_version` | Version of the evidence contract. |
| `feature_id` | Canonical Spec Kit directory identifier. |
| `requirement_ids` | Normative requirements covered by this bundle. |
| `decision_ids` | Controlling rulings. |
| `source` | Repository, full SHA, clean-tree assertion. |
| `artifact` | Kind, immutable digest, build-manifest reference. |
| `schema` | Database identity and ordered migration hashes. |
| `configuration` | Deployment posture, auth/dev-mail/test-clock/provider modes with secrets omitted. |
| `workflow` | Provider, run/job IDs, UTC start/end, result. |
| `runner` | OS/image, CPU/memory description, relevant tool versions. |
| `attained_levels` | Evidence levels actually satisfied. |
| `missing_levels` | Applicable levels not satisfied, with reason. |
| `fragments` | Requirement trace, tests, corpus, invariants, browser, scale, operations, deploy. |

**Invariant**: A missing applicable level or unresolved controlling clarification prevents
`verified=true`. A source/artifact/schema/configuration/ruling change expires the bundle.

## RequirementTrace

| Field | Meaning |
|---|---|
| `requirement_id` | Stable ID from an approved spec. |
| `implementation` | Code/docs surfaces implementing the contract. |
| `positive_tests` | Tests/artifacts showing the required fact exists. |
| `negative_controls` | Tests/artifacts showing forbidden behavior is absent and the assertion can fail. |
| `evidence_level` | Highest level directly supported by the referenced evidence. |
| `status` | `proved`, `missing`, `expired`, `blocked`, or `not_applicable`. |
| `reason` | Required unless `proved`. |

**Invariant**: Every normative requirement appears exactly once. `not_applicable` requires an
approved rationale and cannot be used to bypass a minimum evidence level.

## TestManifest

| Field | Meaning |
|---|---|
| `suite` | Stable suite/lane identifier. |
| `command` | Exact invocation with secrets redacted. |
| `selected/executed/passed/failed/skipped/retried` | Cardinalities from the runner. |
| `exit_code` | Process result. |
| `reports` | JUnit/Playwright/Lighthouse/log artifact references and hashes. |
| `database` | PostgreSQL version, database identity and schema reference if used. |
| `known_bad_control` | Fixture/mutation and proof that the gate failed as expected. |

**Invariant**: Blocking suites require selected > 0, selected = executed, failed = skipped = retried = 0,
exit code 0, and a passing known-bad-control check where absence/gate behavior is asserted.

## CorpusManifest

| Field | Meaning |
|---|---|
| `seed` | Deterministic RNG seed and generator version. |
| `counts` | Counts for every required entity, including event history. |
| `distribution` | Power-law parameters and observed percentiles/top-partition shares. |
| `hot_entities` | Stable identifiers of hottest tags/profiles/auctions used by workloads. |
| `schema_ref` | Schema/migration identity used during seed. |
| `generation_time` | UTC interval and duration. |

**Invariant**: Blocking scale work starts only after all approved counts and skew checks pass.

## StateInvariantReport

| Field | Meaning |
|---|---|
| `journey_id` | Stable user journey. |
| `domain_facts` | Entity identifiers/statuses and committed row cardinalities. |
| `ledger_facts` | Entry count, currency totals, zero-sum and chain/hash result. |
| `job_facts` | Intent/job identity, attempts, state and ambiguity classification. |
| `outbox_facts` | Committed event count, delivery/deduplication state. |
| `notification_facts` | Intended recipient/template/delivery facts with identifiers pseudonymized. |
| `provider_facts` | Provider/test mode, sanitized object references and observed states. |

**Invariant**: Exact replay produces the same facts without additional side effects. Conflicting
reuse fails atomically. Provider absence cannot be represented as provider success.

## DeploymentEvidence

| Field | Meaning |
|---|---|
| `environment` | `develop`, `stage`, or `production`. |
| `registry_digest` | Accepted immutable image digest. |
| `gitops_digest` | Digest declared by canonical deployment configuration. |
| `runtime_image_id` | Digest observed in the running workload. |
| `runtime_source_sha` | Source identity reported by the running application. |
| `migration_result` | Ordered migration set and terminal state. |
| `edge_smoke` | Real hostname, checks, UTC time and sanitized report. |
| `soak` | Duration, restart/deploy events, errors, stream gaps and backlog. |
| `rollback_target` | Previously verified digest and procedure reference. |

**Invariant**: All digest/SHA facts agree. Promotion order is develop → stage → production; this
artifact records adoption but does not grant permission to promote.

## Bundle layout

```text
evidence/<feature-id>/<source-sha>/
├── feature-evidence.json
├── requirements-trace.json
├── test-manifest.json
├── corpus-manifest.json              # when scale applies
├── state-invariants.json             # when state/money applies
├── deployment-evidence.json          # when release applies
├── reports/                           # raw reports and plans
└── checksums.sha256
```
