# Verification quickstart — Feature 017

This is a release-evidence recipe, not evidence that the feature is currently complete. Use an isolated
database and synthetic accounts. Never print credentials, provider payloads, KYC data, contact addresses,
export download secrets or raw object URLs.

## 1. Pin the checkout and decisions

```bash
git rev-parse HEAD
git diff --check
```

Validate `contracts/dependency-pins.json` and recompute every dependency HEAD/path/SHA-256/publication
state. Verify GATE-017-01..08 plus D77/D87/D88 exist and are the exact reviewed decisions. An unresolved
decision or unpublished/dirty dependency must produce an unavailable capability and a negative test; it
cannot be omitted or replaced by copied prose/schema.

## 2. Validate contracts

```bash
npx --yes @redocly/cli@2.49.0 lint \
  specs/017-account-dashboard-lifecycle/contracts/openapi.yaml
```

Compile `export-manifest.schema.json`, `lifecycle-evidence.schema.json`,
`dependency-pins.schema.json`, and `evidence-mutation.schema.json` with AJV draft 2020-12,
`strict: true`, `allErrors: true`, and `ajv-formats`. Validate the dependency pins, canonical export
manifest and exact-SHA evidence object.

Validate every lifecycle-evidence mutation descriptor against the mutation schema, clone the canonical
evidence in memory, apply its single `replace`/`remove` JSON pointer, and compare actual validation with
`expected.valid`. The suite must surgically reject missing decisions, changed corpus identity, fake
enabled-provider proof, facilitated outward I/O, skipped browser results, non-terminal CI, stale exact-SHA
attestation and failed performance. The explicit self-host transform must remain valid with no enabled
external effects.

Run `tools/check-dashboard-contract.mjs` so dependency pins, owner registry, OpenAPI, router, generated
types, action registry, tuple copy map and browser manifest agree bidirectionally. Its owner drift lane
  must prove Feature 011's committed retired-handle action/capability matches exactly while Feature 007
  reauthentication/release port, Feature 010 withdrawal admission, Feature 015 D87 evidence and a committed
  Feature 018 profile contract are absent where currently unpublished; every affected operation remains unavailable.

## 3. Database and migration controls

Against a disposable restored production-shaped schema:

```bash
cargo test -p ever-now-db --test account_lifecycle_catalog -- --nocapture
cargo test -p ever-now-db --test account_lifecycle_migration -- --nocapture
cargo test -p ever-now-account-lifecycle --all-targets -- --nocapture
```

Prove additive upgrade, current-reader compatibility, strict transition CHECKs, unique operation/effect
keys, lease recovery, no cascading account deletion, role/grant ownership and no invented legacy policy.

## 4. API privacy and authority

```bash
cargo test -p ever-now-api --test dashboard_contract -- --nocapture
cargo test -p ever-now-api --test dashboard_auth -- --nocapture
cargo test -p ever-now-api --test dashboard_tenant_isolation -- --nocapture
cargo test -p ever-now-api --test dashboard_privacy -- --nocapture
cargo test -p ever-now-api --test dashboard_authority -- --nocapture
```

Use two unrelated accounts, one agent/operator pair, two staff accounts with disjoint suspension/release
capabilities, and missing/dead/malformed/ambiguous
credentials. For every route assert body/path/query identity cannot substitute for the current principal,
unknown/not-owned references are neutral, all responses are private/no-store, shared-cache probes leak
nothing, and rejected requests leave domain/ledger/provider/credential/lifecycle/outbox counts unchanged.
Probe 429 and `Vary: Cookie` on every operation/response class. Prove generic settings PUT is absent or
method-not-allowed with zero write, and direct attempts at blocked withdrawal, reauthentication-dependent authority or
retired-handle release never enter an owner/provider handler.

## 5. Command races

Run two clients against each settings field and every action class:

- stale tab versus fresh save;
- duplicate identical idempotency key;
- same key changed payload;
- direct API submission of locked/Soon fields;
- operator key attempting self-escalation/approval;
- kill versus admission and kill versus provider dispatch;
- withdrawal request versus KYC/hold/corridor change;
- closure preflight versus new auction/hold/dispute/credential;
- export/closure crash before dispatch, after dispatch and after lost acknowledgement.
- staff suspension authority attempting retired-handle release and timer/job release attempts;
- file/multipart/upload-object fields versus exact appeal evidence: upload-object fields are rejected, and
  Feature 027 upload ids are accepted after approval (D87, D109).

Exactly one lawful effect may occur. Ambiguous external outcomes remain ambiguous until reconciled.

## 6. Money copy mutation suite

Enumerate the complete Cartesian set of reachable owner states. The generated copy map must have one
entry for every lawful tuple and none for unlawful tuples. Mutate evidence one dimension at a time:

- requested refund without dispatch;
- dispatched without provider acknowledgement;
- provider pending/ambiguous;
- provider success before ledger application;
- ledger reservation without provider success;
- payout in transit/failed/reversed;
- reconciliation mismatch;
- delayed close with expired-at-first-render deadline.

Scan rendered text and fail any “paid”, “sent”, “returned”, “back”, “available” or “completed” assertion
before its required tuple.

## 7. Export and closure

Build an export with every category, verify manifest digests/row counts/watermarks, mutate every file, and
prove authenticated download does not expose object storage. Expire/revoke it and prove bytes cannot be
retrieved.

For closure, create each blocker independently and together. Source unavailability must block. Exercise
the monotonic stages, duplicated worker leases, ambiguous provider cleanup, legal hold, manual recovery and
no-orphan terminal audit. No unruled cooling-off transition is permitted.

## 8. Deterministic scale corpus

Seed exactly the ten named 100,000-row relations in the evidence schema and record seed, generator
version, digest, counts and distribution. A renamed, omitted or count-changed relation fails validation.

For each named API/query/browser measurement record `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)`, rows
read/returned, payload bytes, p50/p95/p99, digest and stable cursor behavior during concurrent inserts.
Fail unbounded scans, N+1 calls, provider calls in reads, shared-cache reuse or silent truncation.
GATE-017-08 must be pinned before a numerical pass is possible; measurements alone do not claim pass.

## 9. Browser postures

Run the exact same manifest in:

```text
e2e / compatibility  EVER_NOW_REQUIRE_AUTH=0  isolated DB
e2e / launch-auth    EVER_NOW_REQUIRE_AUTH=1  isolated DB, release API + production web artifact
```

The manifest covers login handoff, all dashboard sections, attention, stale multi-tab settings, sales,
purchases, money truth, wallet/KYC/withdrawal posture, notification settings, operator controls,
export/closure, D87 unverified appeal evidence (with Feature 027 file ids under D109; closure keeps
in-period evidence files), D88 reason-free retired 410/sitemap/no-inheritance, stream degradation and logout/revocation. Validate exact IDs, actor classes and one terminal pass per
posture; skip/filter/list-only/absence/interruption fails.

At mobile and desktop sizes require accessibility 100, correct focus/order/announcements, 320 CSS-pixel
layout, 200% zoom, reduced motion and minimum touch targets. Interactive content may not use
`content-visibility` to hide target geometry.

## 10. Protected providers and self-host

Each enabled payout/KYC/external-cleanup effect requires protected real-provider evidence for the exact
rail/corridor. For withdrawal, run a known-good Connect Express control and then select the facilitated
adapter through the same real call path; it must return the permanent mode-naming refusal before any
outward request. Fake evidence proves local semantics but cannot enable a real corridor, and a globally
broken dispatcher cannot satisfy the paired control. Never enter or print payment card/identity-document
data; use owner-controlled provider fixtures and secret-isolated CI.

A clean self-host install with no external provider must boot and render truthful disabled controls while
overview/profile/tags/sales/purchases remain usable.

## 11. D87/D88 privacy and identity controls

Submit seller appeal free text and multiple links. Prove each authorized view preserves the URL as given,
adds the server submission time and labels it unverified. Reject multipart, binary, object/blob
reference, MIME type and scan-status fields before mutation; once Feature 027 is approved, accept a
server-issued Feature 027 upload id (D109). Never fetch the target as a validation step. Also prove account closure leaves an in-period evidence file retained.

For handles, prove reserved/unclaimed is neutral 404; retired is reason-free 410 with no policy/date/reason,
`noindex`, and no sitemap entry. Prove no clock/job/account suspension automatically releases it. A staff
principal with only suspension authority cannot release it; the committed Feature 011 capability remains
unexecutable until Feature 007 publishes its exact target port and reauthentication. On the future controlled reissue fixture, verify the new identity receives zero
old identity/history/feedback/rank/sales/private-ref/watermark/cache rows.

## 12. Secret and privacy scan

Register every actual issued credential/contact/export capability locally without printing it. Scan child
stdout/stderr, application logs, SSR HTML, DOM, URLs, history, referrer, browser storage, screenshots,
traces, videos and uploaded artifacts. Include an unlabeled synthetic leak control and prove the scanner
catches it before allowing the zero-finding summary.

## 13. Terminal CI evidence

Run full preflight and exact-head CI. Evidence requires terminal `success` for gates, normal E2E,
launch-auth E2E and performance/accessibility. A queued/in-progress/cancelled/skipped job is not a verdict.
Validate `target/feature017-evidence/summary.json` against the strict schema and ensure its `git_sha` equals
the tested checkout, CI `head_sha` and explicit SHA-attestation subject. Require every named job to be
terminal `success`; queued/pending/cancelled/skipped is failure, not incomplete evidence.
