# Quickstart: Legal Publication and Transaction-Bound Consent

This is the implementation and review runbook for Feature 012. It does not authorize publication,
provider charges, or legal choices. Commands assume the repository root and a disposable development or
stage database unless the rollout step explicitly says otherwise.

## 1. Prove the Authority Gates

Before implementation or publication, map exact immutable artifacts to every gate in `spec.md`:

```text
GATE-001..006
COUNSEL-001..009
CROSS-SPEC-001..003
```

Required outcomes:

- all four canonical launch documents are counsel-approved for the exact entity/market/locale and have
  no placeholders;
- publication/key/emergency/rollback roles and separation are approved;
- locale/market derivation, waiver, age, privacy/subprocessor, retention, material-change, agent mandate,
  and post-slot window/appeal policies are exact;
- Feature 007 canonical mailbox/auth/account-proof and Features 009/010 seller/payment contracts exist;
- GATE-005 names exact window values and any abuse/counter-pressure thresholds; absent values remain
  disabled/fail-closed, never inferred.
- GATE-006 and COUNSEL-002 name the permitted custody/flow-of-funds posture per payment rail. Until then,
  facilitated dispatch remains disabled and neither legal copy nor UI may claim custody or non-custody for it.

Run the implementation gate test:

```powershell
cargo nextest run -p ever-now-integration-tests legal_launch_gates legal_cross_spec_contract
```

Expected: PASS with every artifact digest and role recorded. A missing gate reports its stable id and
provider dispatch remains disabled.

## 2. Validate This Package Before Coding

```powershell
git diff --check -- specs/012-legal-publication-consent
$markers=@(('T'+'BD'),('T'+'ODO'),('NEEDS '+'CLARIFICATION'),('[FEAT'+'URE'),('[DA'+'TE'),('[##'+'#')); foreach($m in $markers){ rg -n -F $m specs/012-legal-publication-consent }
rg -n '^\s*- \[x\]' specs/012-legal-publication-consent
```

Expected:

- `git diff --check` exits 0;
- placeholder scan finds only intentional explanatory uses such as rejecting legal-corpus placeholders,
  not an unresolved template marker;
- checked-box scan returns no result.

Validate JSON contracts and YAML parse with the repository's contract tooling once implemented:

```powershell
cargo nextest run -p ever-now-legal schema_contracts canonical_vectors
cargo nextest run -p ever-now-api openapi
```

Expected: every positive fixture passes; every negative fixture returns its specified reason code; generated
OpenAPI contains the legal overlay on every covered mutation.

## 3. Migrate Additively and Inventory History

Use a disposable restored database. Existing databases require the repository's normal backup/restore and
migration evidence gates before mutation.

```powershell
cargo nextest run -p ever-now-db legal_schema legal_immutability legal_applicability legal_correlations legal_upgrade legal_audit
cargo sqlx prepare --workspace --check
cargo run -p ever-now-admin -- legal inventory --format json --output legal-inventory.json
```

Expected:

- all legal/evidence foreign keys are non-cascading;
- runtime roles cannot insert/update/delete immutable artifacts or receipts directly;
- concurrent overlapping applicability has one winner and no deadlock;
- existing rows remain byte/count-identical and are reported as missing evidence where appropriate;
- inventory is deterministic and does not fabricate consent.

Do not apply a destructive down migration. Before activation, application rollback leaves the additive
tables unused.

## 4. Publish a Disposable Test Package

Use synthetic, counsel-approved test text and a non-production test signer:

```powershell
cargo run -p ever-now-admin -- legal draft-check --manifest crates/legal/tests/fixtures/package-valid.json
cargo run -p ever-now-admin -- legal approval-check --manifest crates/legal/tests/fixtures/package-valid.json
cargo run -p ever-now-admin -- legal sign --manifest crates/legal/tests/fixtures/package-valid.json --out package.signed.json
cargo run -p ever-now-admin -- legal publish --manifest package.signed.json --dry-run
cargo run -p ever-now-admin -- legal publish --manifest package.signed.json
cargo run -p ever-now-admin -- legal activate --package-id 01TESTLEGALPACKAGE0000000000
cargo run -p ever-now-admin -- legal verify package --package-id 01TESTLEGALPACKAGE0000000000 --offline
```

Expected:

- draft/approval/sign checks verify exact canonical bytes/digests and separated roles;
- no private signing material appears in output, database, or artifacts;
- publication re-reads immutable storage and verifies its hash;
- one package applies to its exact entity/market/locale/action/time and the offline verifier passes.
- `manifest_sha256` equals SHA-256 of RFC 8785 bytes with both digest/signature members omitted; the detached
  Ed25519 signature verifies only the domain-separated `ever-now-legal-manifest-signing-input-v1` digest bytes;
- `/v1/legal/keys/{key_id}` returns the exact current or historic public key/lifecycle needed to reproduce
  verification after retirement/revocation/compromise without substituting the current key.

Negative controls must refuse with zero activation change:

- alter one document byte;
- remove one required document;
- leave a placeholder;
- mix entity or locale/source versions;
- use an inactive key;
- overlap an applicability range;
- request an unapproved locale fallback.
- include digest/signature in their own signing payload, change the payload profile, or substitute a current
  key for the historic key id.

## 5. Exercise the Guard With No Provider

Keep provider dispatch disabled. Resolve a legal challenge for a synthetic action, submit each typed act,
and force a failure after every statement:

```powershell
cargo nextest run -p ever-now-legal challenge receipt resolver
cargo nextest run -p ever-now-api legal_action_registry legal_failure_order legal_contract
```

Expected:

- challenge binds package digest, canonical action fingerprint, idempotency, acts, issue/expiry;
- entity/market/locale/version/action changes refuse;
- separate withdrawal waiver defaults false and cannot be bundled;
- equivalent replay returns the same receipt; conflicting replay refuses;
- every rollback leaves zero provider/domain/ledger/general-outbox effect.

## 6. Prove Signed-Out Payment Ordering and No Oracle

Use paired canonical known/unknown mailboxes owned by the test harness and a fake payment plugin:

```powershell
cargo nextest run -p ever-now-api signed_out_payment_oracle
cargo nextest run -p ever-now-worker payment_operations
cargo nextest run -p ever-now-integration-tests legal_identity_contract legal_money_ordering legal_concurrency
```

Expected known-mailbox branch:

```text
receipt + unexecuted action-intent binding + generic login-continuation outbox = 1 each
payment operation/provider call = 0
account/domain/ledger/general event delta = 0
public response = account-neutral
```

Expected new-mailbox branch:

```text
before qualifying capture success: receipt + Feature 007 action intent + Feature 010 payment operation = 1 each; account/domain/ledger/general event = 0
decline: no account or success effect
ambiguous/timeout: pending, no guessed account/effect
qualifying capture with provider_outcome_state=succeeded: one atomic account proof + domain + balanced ledger + outbox + application_state=applied finalization
setup/onboard/authorize/action_required/pending/ambiguous/simulated: account/session delta = 0
duplicate/reordered results: same outcome, no second charge/effect
```

Run the deterministic 10,000-event race. Exactly one receipt/action-intent/provider effect/account/domain/ledger/logical
event set may exist, and lock waits remain bounded.

Run the production-artifact browser settlement boundary, not an API-only substitute:

```powershell
pnpm --filter @ever-now/web exec playwright test e2e/legal-payment-session-boundary.spec.ts --workers=1
```

The synthetic new mailbox completes the fake-provider qualifying capture. Before explicit verification,
the database and browser contexts must show exactly one account/proof, one settled continuation, and zero
sessions/cookies/bearer tokens. Before settlement, the mailbox-controlled flow must expose the approved
resume/status path without a raw intent/provider id, account oracle, account session, or agent/operator URL.
The still-live magic link then uses the ordinary `/v1/auth/verify` journey;
two parallel confirmation POSTs produce exactly one session/cookie and one neutral loser. A control that
mints a session during settlement must make this test fail.

## 7. Prove Post-Slot Automatic Settlement

Use a purchased slot with immutable `end_at`, response-policy version, deadline, and package/receipt:

```powershell
cargo nextest run -p ever-now-integration-tests legal_post_slot_settlement legal_post_slot_abuse_gate
```

Expected:

- before `end_at`: refusal/release is ineligible;
- from `end_at` through just before the approved deadline: valid buyer refusal creates an immediate,
  idempotent auto-refund without staff or frozen state;
- at/after the approved deadline: silence creates one auto-release;
- refusal-versus-release race has one terminal winner under the same lock/DB clock;
- seller contest opens one staff appeal only after refund and never delays/reverses it;
- no abuse threshold, evidence demand, strike, restriction, or appeal remedy activates without exact
  GATE-005/counsel approval.

The purchase and history views must show the exact accepted `end_at`, window/refund/appeal consequences,
Terms/Refund versions, and amount/fee treatment.

## 8. Prove Four-Surface and Accessibility Parity

```powershell
cargo nextest run -p ever-now-integration-tests legal_surface_parity
pnpm --filter @ever-now/web test
pnpm --filter @ever-now/web e2e -- legal-publication.spec.ts legal-consent.spec.ts legal-nojs.spec.ts legal-accessibility.spec.ts signed-out-payment.spec.ts
```

Expected:

- browser, REST, assistant, and MCP match on package/acts/fingerprint/principal/initiator/entity/market/
  locale/money/fees/outcome;
- assistant prose/tool invocation alone cannot consent; agents cannot widen operator mandate;
- all legal pages/actions pass WCAG 2.2 AA, keyboard/screen-reader, zoom/reflow, labels/errors/focus, no-JS,
  language/history/download, and un-pre-ticked separate waiver controls;
- legal reads work with authentication enforcement, worker/provider failure, and SSE outage.

## 9. Verify History and Scale

```powershell
cargo run -p ever-now-admin -- seed-legal --rows 100000 --seed 12012
cargo nextest run -p ever-now-legal throughput verify
cargo run -p ever-now-admin -- legal export --output legal-export.ndjson
cargo run -p ever-now-admin -- legal verify export --input legal-export.ndjson --output legal-report.json
cargo run -p ever-now-admin -- legal verify export --input legal-export.ndjson --output legal-report-2.json
Compare-Object (Get-Content -Raw legal-report.json) (Get-Content -Raw legal-report-2.json)
```

Expected:

- at least 100,000 rows in every qualifying legal table;
- current resolution/receipt lookup has no historical sequential scan and action p95 overhead is ≤10%
  of the locked no-provider baseline;
- verifier uses bounded memory and current mutable config/private signer keys/network are unnecessary;
- reports are byte-identical and each tamper cohort has its exact deterministic reason/count.

## 10. Rehearse Withdrawal and Rollback

```powershell
cargo nextest run -p ever-now-integration-tests legal_rollback
cargo run -p ever-now-admin -- legal withdraw --package-id 01TESTLEGALPACKAGE0000000000 --reason-code emergency_test
```

Expected:

- all new covered mutations fail closed after withdrawal;
- versioned historic reads/signatures/receipts still verify;
- a separately approved prior package can be activated prospectively;
- signer outage cannot trigger unsigned publication;
- pending/ambiguous Feature 010 payment operations remain reconcilable with original package/idempotency;
- no document, package, receipt, account, payment operation/provider observation, ledger, or audit record is deleted/rewritten.

## 11. Controlled Enablement Evidence

Record for each environment:

```text
commit/image digest
database identity and migration set
approved package/manifest/document/key digests
product/counsel/cross-spec gate ids
mutation-registry count
test commands, controls, counts, timings, artifacts
known/unknown oracle metrics
payment-operation/finalization backlog and ambiguity count
verifier summary digest
backup/restore point where data-bearing rollout rules require it
rollback package/id and dispatch-disable mechanism
```

Sequence:

1. additive schema/verifier/legal reads, provider dispatch off;
2. receipts with fake provider in stage;
3. emergency withdrawal/rollback rehearsal;
4. one explicitly approved real-provider cohort;
5. verify receipt precedes provider, account follows success, atomics balance, known mailbox never charges,
   and post-slot rules bind exact purchase evidence;
6. widen only when SC-001..SC-018 and every product/counsel gate including GATE-005 and rail-specific
   GATE-006 pass.
