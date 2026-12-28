# Implementation Plan: The webhook event catalogue for sellers and seller workspaces

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D119**); `develop` with
spec 036 phase A merged, so teams (030), badges and `operated_by` (031), the Teams board (032),
seller workspaces with workspace webhook endpoints and the `workspace/{id}` topic (034, `20261025130000_workspace_endpoints.sql`,
`store::owned_topics`) all exist.

**Approval gate**: passed — approved with every default it documents (OP-033-1 … OP-033-4).

## Summary

The outbound webhook body gains the outbox row's ULID as `id` (`webhook-id` stays the delivery id), and every
catalogued event gains `schema_version`. One **event registry** in code lists each type's topic families,
current version, JSON Schema file and `PublicProjection` entry, and a completeness test fails on an
unregistered type written to an endpoint-ownable topic. The existing sale-lifecycle events move to v2
(additive: `slot_id`, `schema_version`, and `time.slot_won`'s richer payload); `time.slot_started` is new (a
`slot.started` job at `slot.start`). Phase B adds the refund **seller copy**, `listing.updated`, outbound
`payout.paid`, the trial schemas, per-endpoint version pins, the checkout `ref`, and completes the workspace
topic routing and `/v1/events` workspace scope that Feature 034 started. Signing, retries and transport are
unchanged (spec 020).

## Technical Context

**Primary Dependencies**: `crates/plugins/webhooks` (envelope, `owned_topics`, pins), `crates/worker`
(`send_webhook` body, `refund_events.rs`, the transfer success path), `crates/plugins/auction` (`engine.rs`,
`service.rs`, `settlement.rs` payloads, the `slot.started` job, listing writes), `crates/realtime/src/public.rs`
(`PublicProjection::ever_now_defaults`), `crates/plugins/notify` (refund e-mail dedupe), `crates/api`
(`webhook_desk.rs` `/v1/events`, `openapi.rs` `webhooks`, checkout `ref`), `contracts/events/` (new: schemas +
fixtures), `contracts/developer/sdk-conformance.json` (a v2 vector).

**Storage**: phase B only — one webhooks-plugin migration for per-endpoint version pins (`event_versions
jsonb`), and one for the checkout intent's `ref` (owner: the checkout crate's tables). No other table changes:
`slot_id` and the new payload fields are read from rows that already exist.

**Testing**: real-Postgres tests for A2–A6, A8, A9; schema validation of every recorded fixture and every
event the fake-rail E2E suite emits (A1, SC-001); the SDK conformance vector verified by an off-the-shelf
Standard Webhooks library (A7).

**Constraints**: D13 — every new event is written in its change's transaction; D86 — no buyer e-mail, name or
company in any outbox row; D30 — no rail ids; D74 §2.14 / FR-021 — new fields off the public allowlist unless
public by nature, enforced by `public_projection_coverage`; D115 — `seller_fee_minor`/`net_minor` null until
settlement; constitution I — each plugin emits its own events.

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Each plugin extends its own events; the registry lists them | PASS |
| II. Permissive licences | JSON Schema validation reuses the repo's existing validator (ajv in JS; Rust side via the existing test tooling) | PASS (verify) |
| III. Money path is privileged | Refund copies and `payout.paid` are written in the money transaction; no money moves differently | PASS |
| IV. Real-time | Public SSE wire unchanged except FR-021's allowlisted fields | PASS |
| V. Measured performance | One extra outbox row per refund of a sold slot; one per listing change; one per transfer | PASS |
| VI. Spec first | Approved, D119 filed | PASS |
| VII. Done = spec + docs + tests | A1–A9 with controls | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — envelope, registry, existing events v2** | body `id`; `schema_version`; the event registry + completeness test; `contracts/events/*.v<n>.schema.json` + fixtures + the OpenAPI `webhooks` object; `time.slot_won` v2; `slot.contact_exchange_ready`, `time.slot_ended`, `time.slot_cancelled`, `escrow.*`, `feedback.revealed` v2; `time.slot_started` v1 + its job; FR-021 classification for these | FR-001–FR-008, FR-010–FR-012, FR-021 (part) | A1, A2, A3, A7, A8, A9 |
| **B — new events, refunds, routing, pins** | refund seller copies + notify dedupe; `listing.updated`; `payout.paid`; trial v1 schemas; workspace topic routing completed + `/v1/events` with a workspace credential (verify what 034 built); per-endpoint version pins; checkout `ref` → `engagement_ref` | FR-002 (pins), FR-009, FR-013–FR-020, FR-021 (rest) | A4, A5, A6, SC-003, SC-004 |

## Assumptions (recorded per "use defaults")

- Every v2 in this feature is a strict superset of its v1 (FR-002 allows additive changes within a version;
  these bump the version because the shape gains required fields). A v1 consumer therefore reads a v2 body
  unchanged; pins exist so a FUTURE breaking version can be held back, and delivery of a pinned older version
  for 90 days (OP-033-4) is built as the mechanism, exercised by a test fixture version.
- Outbox rows written before this feature are not rewritten; replay returns them as v1 (no `schema_version`,
  no body `id` change — the `id` is the row's ULID, which old rows already have).
- Fields whose owner is not built yet are `null`: `block_hours`, `list_price_minor`, `discount_bps`,
  `billing_mode` (Feature 037); `pool_id`, `pool_minutes`, `settlement: pool` (Feature 039); `risk`, `trial_application_id`,
  `sale_type: trial` (Feature 040). Trial events have schemas only.
- `scheduled_start` = `slot.start`; `starts_kind` = `operator_slot` when the sale came through a Feature 034
  operator window, `auction_slot` otherwise (`instant` reserved).
- OP-033-2: refund seller copies for every seller, never for outbid refunds.
