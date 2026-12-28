# Implementation Plan: Paid seller activation and authoritative seller kind

**Spec**: [spec.md](spec.md)

**Input**: Paid seller genesis; D4/D41/D50/D54/D62; proposed R3/R4/R8; current
`ever-co/now@174a65e790bff15d3d0a59d865c6c7c0dc19b26b`; and the Draft 008 verification lifecycle.

**Approval gate**: This is a design package, not permission to implement. OQ-SA-01 through
OQ-SA-05, the v1 compatibility interval, the requirements checklist and approval block every
product-code task.

## Summary

Separate private magic-link login from marketplace seller identity. A signed-in human/operator
creates one expiring, idempotent activation intent that reserves a handle and quotes an atomic first
rank purchase. A provider adapter verifies external success, then one transaction creates the
seller identity, immutable kind/operator binding, paid claim, handle authority, publication/
eligibility state, ledger, audit and outbox facts. Existing profile/rank fields stay as deprecated
compatibility assertions. All public and machine projections read one canonical identity.

## Technical Context

**Language/Version**: Existing pinned Rust workspace; TypeScript/ESM web and Playwright packages.

**Primary Dependencies**: Axum, SQLx/PostgreSQL, existing `crates/auth`, core principal/money/event
types, ranks/profiles/plugin-host/ledger/outbox, `ever-now-payments-api`, hosted provider adapter,
worker/reconciliation, existing web server/session boundary.

**Storage**: Additive core identity/activation tables in PostgreSQL; plugin-owned rank/profile rows
remain. No provider payload, token, email or secret appears in public projection/audit artifacts.

**Testing**: Rust unit/property tests, real-PostgreSQL integration/concurrency/crash-boundary tests,
OpenAPI contract tests, Playwright JavaScript/no-JavaScript journeys, provider contract plus real
test-mode lane, previous-release migration and exact release-evidence trace from feature 008.

**Target Platform**: Existing API/worker/web OCI services and self-host Compose; no new service.

**Performance Goals**: Activation request/confirmation must preserve exactness under 32-way races;
approved HTTP/provider capacity thresholds remain characterization until ruled. Identity join/
projection plans must be captured on the canonical full corpus before a launch gate is selected.

**Constraints**: No permanent seller before verified payment; no browser-authored confirmation; no
editable kind authority; no ambiguous operator; no cross-plugin transaction leakage; no destructive
migration; no public principal enumeration; no false real-provider claim.

**Scale/Scope**: New seller genesis, human and agent seller identities, multi-agent ownership if
approved, current profile/rank/public projections, migration of the prior release and seeded corpus.

## Constitution Check

*GATE: Must pass before Phase 0 research and be rechecked after design.*

| Principle | Plan treatment | Gate |
|---|---|---|
| Everything is a plugin | Seller identity/authority is core; ranks/profiles consume a core projection and retain plugin ownership. No plugin imports another plugin. | PASS |
| MIT/Apache-2.0 dependencies only | Reuse existing dependencies; any new crate/package must pass the repository licence gates. | PASS |
| Performance and 100k corpus | Plans/joins/projections run on the canonical 008 corpus; numeric launch thresholds require approval. | PASS pending 008 D24 clarification |
| Every page realtime | One post-commit seller event invalidates/profile-board representations; no pre-commit publication. | PASS |
| Money transactionality | External verification precedes one atomic internal activation/rank/ledger/outbox transaction; provider and internal facts remain distinct. | PASS |
| Self-host | Same API/worker/database architecture; provider/fake modes remain explicitly labelled. | PASS |
| Definition of done | Root Spec Kit lifecycle, OpenAPI, migration, unit/integration/E2E/provider/release trace are planned. | PASS |
| No invented decisions | OQ-SA-01..05, compatibility interval and unapproved thresholds stay explicit blockers. | PASS |
| Additive/no removal | Existing endpoints, fields, tables and migrations are preserved and adapted. | PASS |

## Architecture

### 1. Core authority boundary

`SellerIdentity` and paid activation belong in core because authorization, public identity and
multiple plugins depend on them. Profiles continue to own display text/links; ranks own claims and
boards. Those plugins receive or look up a canonical seller identity rather than accepting kind as
truth. Auth continues to own login/session accounts but does not equate account creation with
selling.

### 2. Resource lifecycle

The web form and future agent onboarding call `POST /v1/seller-activation-intents`. The API validates
the authenticated operator, normalizes/holds the handle, prices the claim set, fingerprints the
command, records legal versions and asks the existing payment boundary for hosted checkout. The
private GET resource supports return-page polling and recovery without trusting browser query state.

The provider adapter verifies signatures, then re-reads provider state. Webhook and scheduled
reconciliation both invoke the same application command; no public `confirm payment` endpoint is
created. That command claims provider identity and applies the activation transaction exactly once.

### 3. Transaction and plugin boundary

Core activation orchestration owns one SQL transaction and invokes existing domain/effect APIs in a
fixed order. Plugin code still returns typed effects; host/ledger/outbox apply inside that transaction.
External provider calls happen before/after, never while a PostgreSQL transaction is open. Cache and
live delivery consume committed outbox rows after commit.

### 4. Compatibility transition

- `/v1/handles/claim` remains and, after approval, becomes a compatibility adapter that creates or
  resumes a private unpaid intent; it never permanently activates a seller.
- explicit owner writes use `/v1/my/seller-identities/{seller_id}/profile` and
  `/v1/my/seller-identities/{seller_id}/rank-claims` so a multi-agent operator selects one seller;
- `PUT /v1/my/profile.kind` and rank `market` remain optional deprecated assertions.
- legacy writes may resolve their existing account/handle binding; if no single binding is provable,
  they return 409 `seller_selection_required` rather than guessing among controlled sellers.
- matching or absent assertions use authoritative identity; mismatch is 409 before all mutations.
- public board `?market=` remains an ordinary read filter.
- old columns stay for migration/rollback; canonical reads ignore them as identity authority.

The support window is still to be chosen. No removal date or v2 is invented in this feature.

### 5. Operator and privacy model

HTTP sessions identify the operator account. Human activation binds the new seller to that same
account. Agent activation also binds to the authenticated operator; future agent credentials can
act as the seller only while retaining that operator relation. Owner APIs return non-public status
but not provider payload/credential facts. Public projections return a safe accountability label,
not email or account id.

### 6. Migration model

New tables and nullable references land first. Empty migration proves clean install. Previous-release
migration preserves every row, backfills only deterministic seed sellers from provenance, and writes
an unresolved-resolution row for every other legacy handle/profile/claim. Reads switch to canonical
projection only after mismatch reporting and rollback evidence exist. Rerun is idempotent.

### 7. API and errors

The contract is [contracts/openapi.yaml](contracts/openapi.yaml), OpenAPI 3.1. Authentication remains
the existing bearer token or trusted web-server `x-ever-now-session` forwarding. New errors are RFC 7807.
Principal/handle/address limits and opaque cursor pagination are part of the contract. Provider
ingestion is an internal signed adapter boundary and has separate raw-payload/signature handling.

## Project Structure

### Documentation (this feature)

```text
specs/009-seller-activation/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    └── openapi.yaml
```

### Planned source/test surfaces

```text
crates/core/src/
├── principal.rs                    # distinguish login/operator/seller authority
├── seller.rs                       # identity, kind, status, canonical public projection
└── event.rs                        # committed activation/publication events

crates/db/migrations/
└── <timestamp>_seller_activation.sql

crates/auth/src/lib.rs               # private account stays login principal; compatibility handle adapter
crates/api/src/
├── lib.rs                           # additive routes only
├── seller_activation.rs             # create/read intent, list operated sellers, RFC7807 mapping
├── profiles.rs                      # authoritative projection + kind assertion
├── claims.rs                        # derive market + compatibility assertion
└── problem.rs                       # shared RFC7807 response vocabulary

crates/worker/src/                    # provider event/reconciliation application handler
crates/contracts/payments/src/        # rail-neutral hosted-checkout/inspect seam if missing
crates/plugins/payments-{fake,stripe}/# provider adapters, signed event + inspect behavior
crates/plugins/{ranks,profiles}/       # consume identity; retain plugin-owned domain/presentation
crates/integration-tests/tests/       # atomicity, replay, races, migration, cross-plugin cardinality

apps/web/src/routes/                  # activation UI/return/status and read-only kind editor changes
apps/web/e2e/                         # JS/no-JS human+agent+compatibility+privacy journeys
docs/                                # API/product/architecture/operations updates and deprecation note
```

**Structure decision**: Do not create a seller service or direct cross-plugin foreign-key web. Core
owns identity/authority; plugins own their data; the existing API/worker composition root coordinates
them through typed contracts and one PostgreSQL transaction.

## Delivery phases

1. **Rulings and contract**: resolve OQs, approve spec/checklist/OpenAPI/state model.
2. **Schema and core identity**: additive tables, invariants, canonical fingerprint/state model.
3. **Activation application**: intent/reservation, provider verification/reconciliation, atomic apply.
4. **Authority consumers**: profile/rank/API/web/OG/Markdown/board/live projections and conflicts.
5. **Migration and compatibility**: empty/previous fixture, seed provenance, unresolved legacy report.
6. **Verification and operations**: concurrency/crash/provider/browser/no-JS/privacy/full-corpus plans.
7. **Release evidence**: bind every FR to exact 008 artifact/provider/deployment evidence; no promotion
   is authorized by this plan.

## Risk controls

| Risk | Control |
|---|---|
| Provider succeeded but response/webhook was lost | Pull reconciliation uses the same idempotent verified-result command. |
| Handle race or late cleanup | Unique live authority plus versioned compare-and-set expiry/conversion. |
| Same key with different activation | Versioned canonical fingerprint at intent and application boundaries. |
| Kind spoof through legacy body/cache | Optional assertion conflict, canonical projection, cache invalidation after commit, matrix tests. |
| Agent has no accountable party | Checkout and credential issuance require immutable eligible operator binding. |
| Partial money/identity commit | One transaction across domain/effects/ledger/activation/outbox; external call outside transaction. |
| Migration invents sellers | Explicit seed provenance only; every other legacy row unresolved and non-capable. |
| Public privacy leak | Separate owner/public DTOs, allowlist serialization, snapshots across HTML/JSON/SSE/OG/log. |
| Compatibility removal breaks clients | Deprecate additively; approved interval and separate future removal decision. |

## Complexity Tracking

The separate seller identity and activation aggregate add core tables because current account/profile/
rank rows cannot represent the payment gate or multi-agent ownership safely. They do not add a service,
database or plugin dependency. The extra states are required to avoid collapsing external payment,
publication and payout eligibility into one misleading boolean.
