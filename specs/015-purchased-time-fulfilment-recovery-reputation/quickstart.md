# Quickstart: Purchased-Time Fulfilment, Recovery, and Reputation


This is a verification guide for the future implementation. It authorizes no unresolved policy or
live provider action.

## 1. Prerequisites

- PostgreSQL 17 is running and `DATABASE_URL` points to the test database; never substitute SQLite.
- Features 009–012 cross-contract gates pass, including Feature 012's exact applicable/published/
  accepted Connect Express legal package and D79 checkout disclosure; any stale contract that can
  enable facilitated outward money is a failure under D77.
- Deterministic fake payment/notifier/storage adapters are selected.
- Real-provider, review deadline/weight, and unruled abuse configurations are disabled unless the
  corresponding approved artifact digest is present. D82's evidence-read and appeal-rule capabilities
  are closed product law but remain fail-closed until their exact Feature 011 manifests/grants exist. Refusal
  counting is enabled, but the suspension threshold is null and automatic suspension is disabled.

```powershell
docker compose up -d postgres
cargo run -p ever-now-admin -- migrate
cargo run -p ever-now-admin -- seed --deterministic --profiles 100000 --fulfilment-scale
```

## 2. Run the contract and invariant slice

```powershell
cargo nextest run -p ever-now-plugin-fulfilment -p ever-now-plugin-feedback
cargo nextest run -p ever-now-integration-tests fulfilment_contract
cargo nextest run -p ever-now-api fulfilment_openapi
```

Expected: unknown fields/kinds fail; task/deliverable/quality evidence fails; historic generations are
immutable; the generic action endpoint and caller-supplied principal/legal/provider fields fail; reschedule
acceptance without Feature 012 change authority fails; invented gate values fail.

## 3. Verify boundary and economic races

```powershell
cargo nextest run -p ever-now-integration-tests fulfilment_boundary
cargo nextest run -p ever-now-integration-tests fulfilment_economic_races
```

Use a controlled database clock and deterministic barriers. Assert:

- buyer cancel succeeds only strictly before `start_at`;
- on-time, exactly-at-start, and delayed auction close use post-lock database `finalized_at`; a late close
  cannot silently shift the promised interval and fails closed until OWN015-008 selects consented shift,
  fail/compensate, or an exact bounded automatic shift; any completed generation has `end_at > finalized_at`
  and a Feature 012 response deadline strictly after `end_at`;
- post-slot response fails before `end_at`;
- refusal is allowed from `end_at` through strictly before `end_at + 2h` for 7h59m59s blocks and
  strictly before `end_at + 24h` for exactly 8h and 12h blocks; the Feature 012 checkout disclosure
  digest and finalization snapshot must match;
- at/after the deadline, silence release wins if no refusal exists;
- anonymous/guest, body-buyer, mailbox, receipt/account proof, and identity/payment/action continuation
  attempts cannot authorize refusal; an explicit still-live Feature 007 magic-link verification may mint
  a session, after which Feature 011 must resolve that current credential to the stored legal buyer;
- 32 concurrent/duplicate callers produce one economic decision, one full-charge-including-buyer-fee
  Feature 010 `refund` with capture `primary_source_operation_id`, and one refusal-rate contribution;
- no normal path produces legacy `disputed/frozen`, emits an expired appeal action, swaps the appeal
  recipient, omits release/resolution notification intents, or claims requested money reached the buyer.

The cross-feature drift probe must also find the final Feature 007/011 continuation authority: the
purpose/path-separated HttpOnly `ever-now-continuation-authority-v1` cookie, private status `GET`, and empty
same-origin resume `POST`. A raw continuation token/request-binding-grant request body is an expected failure,
and even a valid acquisition continuation remains forbidden as refusal authority.

## 4. Verify provider/fault recovery

```powershell
cargo nextest run -p ever-now-integration-tests fulfilment_provider_recovery
cargo nextest run -p ever-now-worker fulfilment_worker_restart
```

Inject crash before call, provider success before local commit, local commit before response, duplicate/
reordered/missing callback, ambiguous timeout, terminal refund failure, worker kill, lease expiry, and
rolling replica. The stable operation/provider key must converge and Feature 010 `execution_state`,
internal `provider_outcome_state` (API `provider_outcome`), `application_state`, and `continuation_id`
remain independently visible. Assert distinct timestamps/evidence for decision recorded, operation
requested, first dispatch, verified provider fact, and application; UI may say
pending/ambiguous but not refunded/released until truth exists. Alternative refund/break stays open where required.

Plant the current `MoneyCommand::Refund`-without-`PaymentRail::refund`, duplicate `capture_ref`, and
legacy `ResolveBody.upheld` controls. They must fail: recorded is not requested, requested is not dispatched, dispatched is not
provider-confirmed, provider-confirmed is not applied, capture binding is unique, and appeal polarity is
the closed `decision` discriminator.

The recovery response and telemetry must contain no provider object/reference/locator/fact id or second
payment-operation identity. Verify cursor pages contain at most 100 rows, bounded diagnostics, `as_of`,
and an opaque cursor; each
resolved recovery fixture matches exactly one `recovery-case.schema.json` resolution variant and that a
request trying to submit provider outcome/application/result fields fails.

## 5. Verify proof neutrality and privacy

```powershell
cargo nextest run -p ever-now-integration-tests fulfilment_evidence
cargo nextest run -p ever-now-api fulfilment_authorization
```

Exercise authenticated party attestations, agent heartbeat sequence/signature/replay, partial/conflicting
evidence, corrections, retention policy, wrong-party/anonymous reads, public stream redaction, logs, and
exports. Search schemas/events/log capture for task, deliverable, work product, satisfaction, quality,
contact/access, hidden review, raw linkage, or provider secret leakage.

## 6. Verify reviews and manipulation controls

```powershell
cargo nextest run -p ever-now-plugin-feedback review_contract
cargo nextest run -p ever-now-integration-tests review_races
```

Prove one pair per paid billing block; no drive-by/early/wrong-party/duplicate review; concealment until
approved reveal; no notification/assistant/timing leak; linked sale pays but receives zero weight; same
IP/domain alone does not link; correction/moderation/expungement is append-only and rebuilds archives.

Also verify D78/D87 separately: the seller can append only private free text and links to its open
72-hour appeal. Preserve each URL exactly as given with server submission time, always display it as
unverified, retain the URL/text record as `dispute_lifetime_pending_q4`, reject client-supplied
upload/media/storage fields, and prove zero linked-content fetch/proxy/preview/storage/scanning/verification calls. Each append is bounded
to 65,536 text characters and 32 links; exactly 100 rows fit per appeal, while sequential and concurrent
101st attempts return `appeal_evidence_limit_reached` and leave the 100 committed rows unchanged.
Under D109, also verify that server-issued Feature 027 `upload_ids` are accepted on the seller's open appeal while client-supplied
storage locators, URLs, base64 or encrypted bodies stay rejected (`contracts/verify-appeal-evidence.mjs`),
that an eleventh file fails with `appeal_evidence_file_limit_reached`, and that an evidence file outlives
account deletion until its purge date. Buyer evidence files stay absent until their flow is ruled.
Staff evidence/rate reads and decisions fail closed without D82's exact current Feature 011 grants. Appeal decisions use the closed
`appeal_rejected|appeal_upheld_non_money|risk_review_required` discriminator and create zero payment
operations. The risk input carries the rolling refusal numerator/denominator/window/as-of while a null
threshold makes automatic suspension impossible.

Also verify D89: the block price remains fully owed regardless of minutes used; no unused-time or partial
refund, `pricing_mode`, metered settlement state, or metered-status API exists in the MVP artifact.

## 7. Verify surface and accessibility parity

```powershell
pnpm --filter @ever-now/web test
pnpm --filter @ever-now/web exec playwright test e2e/fulfilment.spec.ts e2e/reviews.spec.ts e2e/a11y.spec.ts
cargo nextest run -p ever-now-integration-tests fulfilment_surface_parity
```

Compare browser server actions, REST, assistant, and MCP fixtures. Test keyboard, screen reader names/
errors/status/focus, 200%/400% reflow, timezone clarity, reduced motion, color independence, live-stream
failure with honest as-of state, and no-JS completion of core actions.

For every critical notification, distinguish intent recorded, queued, provider accepted, delivered,
bounced/failed, and exhausted. A queued/accepted result must never satisfy delivery evidence or user copy.

## 8. Run the protected real-provider lane

Run this only in an isolated provider test account after the exact Connect Express Feature 012 legal
artifact, payout-launch controls, selected-lane marker, and mutation allowlist are present. Do not print credentials
or provider locators.

```powershell
$env:EVER_NOW_REAL_PROVIDER_LANE_REQUIRED='1'
$env:EVER_NOW_REAL_PROVIDER_RAIL='stripe_connect_express'
cargo test -p ever-now-integration-tests --test fulfilment_real_provider --release -- --ignored --nocapture
```

The known-good lane must use a uniquely tagged bounded source capture, call `PaymentRail::refund`,
reconcile provider confirmation and Feature 010 application/balanced ledger truth, simulate webhook
loss/replay, and prove the exact replay creates no second provider effect. In the same protected run, a
facilitated-mode outward call must return `facilitated_outward_money_permanently_refused` before provider
I/O, with zero provider request, ledger posting, or money-moved notification. A missing selected lane,
credential/gate, skipped/pending test, unreconciled provider object, or cleanup failure is a failing result.

## 9. Run deterministic scale and rollback rehearsal

```powershell
cargo test -p ever-now-integration-tests --test fulfilment_scale --release -- --ignored --nocapture
cargo run -p ever-now-admin -- verify-fulfilment --all --offline-report .artifacts/fulfilment-verify.json
cargo nextest run -p ever-now-integration-tests fulfilment_migration_rollback
```

The scale report must enumerate qualifying tables and prove at least 100,000 rows in each, then report
plans, p50/p95/p99, throughput, memory, lock/lease contention, ledger ceiling, and recovery backlog.
Rollback must disable new dispatch while continuing reconciliation for existing obligations and
preserving historic verification/forward recovery.

## 10. Required release evidence

- OWN015/COUNSEL015/payout-launch gate manifest, D82 exact Feature 011 manifest/grant evidence, plus the Connect Express Feature 012 artifact with exact
  approved digests, D77 facilitated permanent-refusal control, and no placeholder activation.
- SC001–SC024 results, real-Postgres logs, protected real-provider result, accessibility/privacy/
  secret scans, migration/rollback report, scale report, and provider/ledger reconciliation report.
- `git diff --check`, scope-only changed-file list, gapless ID/unchecked-box validator, JSON Schema and
  OpenAPI Overlay composition/coverage results and protected-lane fail-on-skip/pending result.
