# Quickstart and acceptance protocol — Feature 019

This is an implementation/evidence protocol, not a claim that named commands already exist. Run only in
an isolated test environment with synthetic accounts, owner-controlled provider recipients and no real
user evidence.

## 1. Establish exact candidate and policy inputs

```bash
git rev-parse HEAD
git diff --check
node tools/check-notification-catalogue.mjs
node tools/check-feature019-reciprocal-contracts.mjs
node tools/check-analytics-definitions.mjs
```

Record candidate SHA and SHA-256 digests for:

- Feature 019 package;
- N1–N25 catalogue;
- Feature 011 action/scope registry;
- cross-feature owner registry;
- moderation policy/model/prompt/schema bundle;
- analytics dictionary;
- migration catalogue.

Fail immediately if any required approved policy remains pending for an enabled launch entry. Do not edit
evidence to call a blocked entry disabled after the test.

## 2. Validate contracts and examples

```bash
npx --yes @redocly/cli@2.49.0 lint specs/019-marketplace-integrity/contracts/openapi.yaml
node tools/check-feature019-contract-examples.mjs
node tools/check-feature019-traceability.mjs
```

Expected JSON outcomes:

- notification draft catalogue: valid;
- empty catalogue: invalid;
- zero-money integrity adjustment: valid;
- integrity adjustment with ledger entry: invalid;
- full 100k-each terminal evidence: valid;
- tiny/skipped evidence: invalid.

Parser mutation controls MUST fail on an unknown catalogue id, duplicate id, 20 enabled MVP workflows,
enabled policy-pending entry, unknown scope/action, provider acceptance labelled delivered and a public
admin route.

## 3. Start isolated PostgreSQL and apply migrations

Use the repository's normal compose/test Postgres and ordered plugin migration runner. Never point this
protocol at production or a shared developer database.

```bash
docker compose up -d postgres
cargo test -p ever-now-db --test feature019_migrations -- --nocapture
cargo test -p ever-now-db --test feature019_catalog -- --nocapture
```

Verify:

1. all new tables live in plugin-owned schemas;
2. runtime roles cannot directly write protected tables;
3. functions/constraints reject illegal transitions and money effects;
4. upgrade from current main preserves `p_notify.done` and `mail_outbox` without calling them delivered;
5. plugin disabled/re-enabled startup retains data and resumes from watermarks;
6. applied migration checksum bytes are unchanged.

## 4. Catalogue and logical-intent acceptance

Create synthetic source events for every enabled workflow and each audience branch. For N4/N5 include the
existing source shapes as compatibility controls.

```bash
cargo test -p ever-now-plugin-notify --test intent_dedupe -- --nocapture
cargo test -p ever-now-plugin-notify --test render_matrix -- --nocapture
cargo test -p ever-now-plugin-notify --test money_copy -- --nocapture
```

Required observations:

- exact expected intent count by entry/audience;
- source replay changes no logical key;
- two concurrent consumers create one intent;
- all attempts are absent before dispatcher execution;
- account/operator audience resolution rejects body/event substitutions;
- amount/currency/entity/receipt and money-state copy match Feature 010 tuples;
- requested/reserved/pending/ambiguous outcomes never contain terminal wording;
- agent action resolves the accountable operator;
- N12/N16/N23/N24 create no intent under current prerequisites.

## 5. Provider fault matrix

Run the fake provider before any protected provider test:

```bash
cargo test -p ever-now-plugin-notifications-fake -- --nocapture
cargo test -p ever-now-plugin-notify --test dispatch_crash -- --nocapture
cargo test -p ever-now-plugin-notify --test provider_storm -- --nocapture
cargo test -p ever-now-api --test notification_provider_observations -- --nocapture
```

For each logical intent inject:

| Fault | Required result |
|---|---|
| failure before request | bounded retry, same intent/idempotency |
| accepted | `provider_accepted`, not delivered |
| timeout after accept | `delivery_ambiguous`, reconcile before resend |
| delivered observation | terminal delivered after signature/dedupe |
| bounce/complaint | append observation and governed channel state |
| duplicate/reordered observation | one monotonic reduction, all observations retained |
| poison render/provider reject | bounded DLQ with diagnosis |
| crash after call before adoption | reconcile same provider identity |
| stale worker after lease | compare-and-set loser writes no transition |

Run 10,000 duplicate/reordered events and observations with multiple workers. Compare exact intent,
attempt, observation and terminal-state counts to the generated expectation, not merely “no error”.

## 6. Moderation fail-closed matrix

```bash
cargo test -p ever-now-plugin-moderation-ai --test fail_closed -- --nocapture
cargo test -p ever-now-plugin-moderation-ai --test version_binding -- --nocapture
cargo test -p ever-now-integration-tests --test moderation_publication -- --nocapture
```

For one clean, one fail and one unsure fixture, persist exact input/policy/model/prompt/schema/provider
versions. Then mutate each boundary independently:

- model timeout;
- invalid JSON/unknown enum/extra property;
- correct pass with wrong content digest;
- correct pass for old subject version;
- repeated pass authorization consume;
- caller-supplied action/scope/model/prompt;
- owner publish compare-and-set conflict;
- provider says pass but evidence persistence fails.

Only the exact clean current-version pass may authorize one owner publication. All other cases are held;
no timeout or staff identity is a fallback pass.

## 7. Reports, cases and evidence

```bash
cargo test -p ever-now-api --test reports -- --nocapture
cargo test -p ever-now-plugin-moderation-policy --test queue_race -- --nocapture
cargo test -p ever-now-integration-tests --test evidence_quarantine -- --nocapture
cargo test -p ever-now-api --test admin_evidence -- --nocapture
```

Required cases:

- exact public subject/version accepted; stale/unknown/unauthorized behaves neutrally;
- related reports aggregate but each reporter fact remains;
- due/severity/created/id order is stable and overdue is visible;
- two reviewers race one lease; stale/revoked/reassigned reviewer cannot decide;
- traversal, symlink, polyglot, oversize, archive bomb, malicious and scan-timeout objects stay quarantined;
- evidence content requires clean state plus current evidence-review capability;
- response is private/no-store and never discloses storage URL;
- every view produces evidence-access audit;
- D78 retention stays `policy_pending` and no purge transition is callable.

## 8. Capability and no-money matrices

```bash
cargo test -p ever-now-api --test admin_scope_matrix -- --nocapture
cargo test -p ever-now-api --test admin_scope_race -- --nocapture
cargo test -p ever-now-integration-tests --test appeal_evidence_no_money -- --nocapture
```

Construct one account/grant fixture per semantic capability plus zero-grant and revoked-grant controls.
Try every action with every grant. Require only the diagonal authorized cells; field projections also remain
capability-specific. Explicitly prove:

- evidence review cannot rule appeal or refund;
- appeal ruling cannot refund/reverse/payout or change `release_state=refunded`;
- refund cannot read evidence merely because it moves money;
- ledger read cannot suspend/promote/grant;
- grant/revoke is implied by nothing and cannot self-escalate;
- revocation racing a target action produces action+audit or neither.

Scan schema/source/generated assets for `is_staff`, role-tier shortcuts and unconditional legacy
`Principal::Staff` authority. A deny-only compatibility representation is acceptable; authority is not.

## 9. Admin-origin browser isolation

Build public and admin applications independently. Record both manifests/digests.

```bash
pnpm --filter @ever-now/web build
pnpm --filter @ever-now/admin build
pnpm exec playwright test apps/admin/e2e/origin-isolation.spec.ts
```

Verify public route/build/chunk/import/sourcemap/manifest/sitemap has no admin module. Verify admin uses a
distinct host-only cookie, CORS/CSP/CSRF policy, robots deny, noindex and private/no-store. Attempt credential
crossover in both directions and a public-XSS fixture read; all fail. Admin code adds zero bytes to public
bundles and changes no public Lighthouse budget.

## 10. Integrity and no-money property tests

```bash
cargo test -p ever-now-integration-tests --test linked_sale_credit -- --nocapture
cargo test -p ever-now-plugin-risk --test board_credit -- --nocapture
cargo test -p ever-now-integration-tests --test integrity_archive_correction -- --nocapture
cargo test -p ever-now-plugin-risk --test refusal_rate -- --nocapture
```

Required invariants:

1. linked sale pays/fees/fulfilment normally and contributes zero board/review credit;
2. only shared instrument, verified identity or accountable operator establishes D57 linkage;
3. IP/device/domain observations alone do not exclude credit;
4. one buyer contributes no more than 50% under every ordering/tie/residual/overflow property case;
5. expungement changes current/frozen public projections and retains source/fees/audit;
6. appeal restoration is a compensating adjustment, never source-row overwrite;
7. refusal numerator counts every refusal, denominator/window are exact;
8. unset threshold yields observe-only and no automatic suspension effect/action.

Validate every emitted adjustment against `integrity-adjustment.schema.json` and additionally assert its
ledger/provider/refund/payout/fee-reversal deltas are zero in the database.

## 11. Honest counter recomputation

```bash
cargo test -p ever-now-plugin-analytics --test recompute -- --nocapture
cargo test -p ever-now-integration-tests --test honest_counters -- --nocapture
pnpm exec playwright test apps/web/e2e/analytics-privacy.spec.ts apps/web/e2e/counter-corrections.spec.ts
```

For every protected public counter, recompute from source facts plus ordered corrections and compare exact
integer output, definition version and watermarks. Inject one each fake, seed, staff, Ever Now-operated,
bot and proven-wash fact. Acceptance must fail if the protected counter changes contrary to its definition.

Browser network/storage assertions must find no third-party analytics script, cross-site id, fingerprint
or consent-banner cookie. Counter degradation must show stale/unavailable with last `as_of`, never “live”.

## 12. Deterministic 100k-each performance corpus

```bash
cargo run -p ever-now-db --bin seed-feature019 -- --seed 190019 --manifest target/feature019/corpus.json
node tools/check-feature019-corpus.mjs target/feature019/corpus.json
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -f tools/measure-feature019.sql
node tools/measure-feature019-workers.mjs --manifest target/feature019/corpus.json
```

Manifest minimums:

- 100,000 logical intents;
- 100,000 attempts;
- 100,000 cases;
- 100,000 reports;
- 100,000 risk observations;
- 100,000 analytics facts.

Also record hot-key/long-tail/poison/duplicate distributions. Reject a run where large unrelated tables
exist but any measured target table is tiny. Capture actual query plans, scanned rows, latency, memory,
throughput, lag and fairness; do not infer scale from a successful seed command.

## 13. Protected real-provider evidence

Use only secret-store credentials and operator-controlled synthetic inboxes. Never print or store values in
artifacts.

```bash
cargo test -p ever-now-integration-tests --test novu_resend_protected -- --nocapture
cargo test -p ever-now-integration-tests --test moderation_provider_protected -- --nocapture
```

Required terminal lanes:

- one logical Novu+Resend send observed delivered at the synthetic inbox;
- authenticated bounce/complaint reconciliation control;
- moderation clean/pass;
- moderation policy-fail;
- moderation malformed/timeout/unsure.

Missing credential, skip, pending provider observation, only-provider-accepted, fake-only lane or wrong SHA
is failure. Record redacted provider environment/config versions, logical count, terminal observation count,
timestamps and evidence digests.

Verify Novu's raw request with `webhook-id`, `webhook-timestamp` and `webhook-signature`; verify Resend's
raw request with `svix-id`, `svix-timestamp` and `svix-signature`. Parse JSON only after verification and
dedupe the native event id. Also prove the configured hosted Novu plan exposes the required message events;
if it does not, the lane is blocked rather than replaced by a dashboard screenshot.

## 14. Browser manifests

Run exact reviewed normal, launch-auth and admin manifests. Every expected test id/actor/posture must have
one terminal passed result with zero retries, skips, flakes, interruptions and root/report errors.

Journeys include:

- account delivery history/preference and degraded provider;
- report creation/coarse status/no oracle;
- clean/fail/unsure publication behavior;
- moderation queue/lease/decision;
- seller evidence view plus non-money appeal;
- linked-credit reason/appeal restoration;
- delivery DLQ/replay;
- every capability visibility/action negative;
- counter correction/staleness;
- admin/public origin crossover;
- 320 px, touch target, keyboard, focus, screen reader and 200% zoom.

Run parser controls: `N/N` passes, `N-1/N` fails, listed-zero-result fails, skipped fails, actor mutation with
unchanged cardinality fails and same-source loop ids remain distinct.

## 15. Assemble terminal evidence

```bash
node tools/feature019-evidence.mjs \
  --candidate "$(git rev-parse HEAD)" \
  --corpus target/feature019/corpus.json \
  --out artifacts/feature019/evidence-manifest.json
node tools/check-feature019-contract-examples.mjs --evidence artifacts/feature019/evidence-manifest.json
```

Before accepting, deliberately mutate one input at a time: wrong SHA/digest, missing gate, tiny corpus,
provider pending, skipped browser id, retry, root error, absent protected lane and fake counter. Each must
make the evidence gate fail.

Completion requires terminal CI for the exact candidate after every merge. A green older SHA, queued job,
aggregate success that skipped protected lanes or locally edited evidence is not reusable.
