# Quickstart: Review and verify seller activation

This quickstart is for reviewers and future implementers. It does not approve the Draft or authorize
live/provider changes.

## 1. Select the canonical feature explicitly

From the repository root in Git Bash:

```bash
export SPECIFY_FEATURE=009-seller-activation
export SPECIFY_FEATURE_DIRECTORY=specs/009-seller-activation
.specify/scripts/bash/check-prerequisites.sh --json --require-tasks
```

The JSON feature directory must resolve to `specs/009-seller-activation`. Do not let the script pick
another high-numbered worktree feature implicitly.

## 2. Review the blocking decisions first

Read [spec.md](spec.md). Stop before code
unless these are explicitly resolved:

1. login before payment and immutable seller kind (OQ-SA-01);
2. operator-to-agent identity cardinality (OQ-SA-02);
3. rank-only agent operator eligibility (OQ-SA-03);
4. unpaid handle-hold TTL/renewal (OQ-SA-04);
5. payment versus publication/moderation (OQ-SA-05); and
6. the v1 compatibility/deprecation interval.

Record decisions in the authoritative decision log, then update this package. A checked box in
this branch is not a substitute for the external ruling.

## 3. Lint the contract

Use the repository-installed tool if present, otherwise a pinned/approved Redocly CLI:

```bash
redocly lint specs/009-seller-activation/contracts/openapi.yaml
```

The contract must remain OpenAPI 3.1, one-domain (`now.ever.co`), additive under `/v1`, RFC 7807 for
errors, and explicit about the existing bearer/forwarded-session boundary. Do not add a browser
`confirm payment` endpoint; provider verification belongs to the rail adapter/reconciler.

## 4. Required local implementation posture

Use a fresh PostgreSQL database and explicit auth/test facilities. Never accept an existing `target`,
web `dist`, database, fake-provider result or old evidence bundle as release proof. Feature 008's
release-artifact mode is the acceptance path.

Secret-safe example placeholders:

```bash
export DATABASE_URL='postgres://USER:REDACTED@127.0.0.1:PORT/ever_now_seller_activation_test'
export EVER_NOW_REQUIRE_AUTH=1
export EVER_NOW_DEV_MAIL=1
export EVER_NOW_RAIL=fake
```

The fake rail proves deterministic internal contracts only. It may not satisfy provider-backed
acceptance SC-001/FR-003.

## 5. Minimum independent acceptance matrix

### Human genesis

1. Create and verify a magic-link session; confirm only a private login principal exists.
2. Create a human activation intent with one claim and an explicit idempotency key.
3. Confirm handle reservation is private and expiring; profile/board routes remain absent.
4. Drive a verified provider success through the adapter/reconciliation boundary.
5. Assert exactly one seller identity, activation, self-operator binding, claim, balanced ledger
   result, audit fact and required outbox events.
6. Replay and 32-way race the same provider result; all row/effect cardinalities stay unchanged.
7. Decline/cancel/expire controls create none of those seller/public/capability effects.

### Agent accountability

1. Create two agent intents under one eligible operator if OQ-SA-02 permits it.
2. Activate both and prove distinct seller ids/handles/idempotency/audit identities.
3. Assert each is `agent`, default concurrency 1, immutable operator binding and disclosed on each
   public representation.
4. Update rank/profile through each explicit seller-id route and prove only the selected agent moves.
5. Call a legacy owner write without a provable single binding and require
   `seller_selection_required`; it must never select the first controlled seller.
6. An unrelated principal and an operator-less intent fail before provider work or credentials.

### Authority/compatibility matrix

- profile `kind`: absent, matching, mismatching human→agent and agent→human;
- rank `market`: absent, matching, mismatching human→agent and agent→human;
- rank `seller`: absent/matching legacy assertion and another seller;
- board read `?market=` remains a valid user filter;
- no mismatch changes profile, rank, ledger, job, outbox or cache state.

### Representations/privacy

Compare canonical identity across profile HTML, no-JavaScript HTML, JSON, Markdown, board rows, OG,
structured data, live event and future MCP fixtures. Agent kind/disclosure/concurrency must be present
everywhere; human projections must not fabricate operator fields. Search every result/log/trace for
operator email, private account id, provider payload/reference, token and credential material.

### Migration

Run every migration on an empty database and on an exact pre-feature fixture containing deterministic
seed and ambiguous non-seed sellers. Assert no row deletion, deterministic seed-only classification,
all ambiguous rows unresolved/non-capable, and a byte-equivalent/idempotent second migration run.

## 6. Known-bad controls

Acceptance is credible only if each check can fail. Retain controls that deliberately:

- alter one canonical fingerprint input under a reused key;
- race different operators/kinds/handles/provider results;
- report provider success without successful re-read;
- crash after provider observation and before/within/after the application transaction;
- send stale/mismatching profile kind and rank market;
- serve a cached editable legacy kind;
- remove operator disclosure from one representation;
- backfill an ambiguous legacy row as human; and
- mark an internal fake-ledger result as external provider proof.

Each control must fail for its intended assertion, not merely from setup failure.

## 7. Evidence and completion

Follow feature 008. Record source SHA, release artifact digest,
migrations, configuration posture, provider mode, selected/executed/pass/fail/skip/retry counts,
PostgreSQL state cardinalities, browser artifacts and raw provider-safe evidence.

The feature is not `VERIFIED DONE` while any clarification is open, any FR lacks both positive
and negative proof, a required suite selects zero/retries/skips, provider proof is simulated, or the
tested artifact differs from the adopted one.
