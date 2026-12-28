# Implementation Plan: The Gauzy connector — one time feed per seller

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D125**; enabling a production
Gauzy stays a **maintainer action**); Feature 034 gives workspaces, owner / admin roles
and the console at `/dashboard/workspace`, and 030 gives team members. Nothing in Ever Now talks to Gauzy yet; the secret-at-rest scheme is `crates/auth/src/totp.rs`
(XChaCha20-Poly1305, `chacha20poly1305` already a workspace dependency). Two inputs are not on `develop` yet:
`time.slot_ended` carries `sale` but no `slot_id` until 033 phase A's v2 (`crates/plugins/auction/src/engine.rs`
`decide_slot_ended`), and `usage.accepted` is Feature 039's (FR-024a). Gauzy facts were read at `a6788952a0`;
re-verify the time-log routes, refresh and delete against the stage Gauzy before the build.

**Approval gate**: passed — every OP default applies (OP-041-1 … OP-041-6).

**Order**: after Feature 039 (the usage source) and 033 phase A (`slot_id`). Its crates are new, so it
can run beside Feature 040; the slot source alone could ship earlier, but one build after Feature 039 keeps A1's week whole.

## Summary

A new **`gauzy` plugin** keeps one connection per workspace (or per account without one): Gauzy URL, tenant,
organisation, default project and the connector user's refresh token, encrypted under `EVER_NOW_GAUZY_SECRET_KEY`. Owners
map accounts, team members and instances to Gauzy employees. A worker pass reads committed outbox rows —
`time.slot_ended` for block sales and `usage.accepted` for pool sales — builds **time records** keyed by
`record_key`, lays each employee-day out so no two intervals overlap, and writes them through a separate **Gauzy
client crate**: create once per key under a row lock, `PUT` a higher version, soft-delete a correction to zero.
Failures retry, park or ask for credentials; the console shows state, backlog and parked records.

## Technical Context

**Primary Dependencies**: new `crates/clients/gauzy` (`ever-now-gauzy-client`: `reqwest` + `serde`, no `ever-now-*`
dependency, FR-012); new `crates/plugins/gauzy` (migrations, connection and map store, record builder, layout,
writer); `crates/api` (`plugins.rs` composition and its standing test; console routes for the workspace
(`seller_workspace.rs`, session only) and for a seller without one (`my.rs`); `openapi.rs`); `crates/worker/src/lib.rs`
(the outbox pass and the writer loop, beside `notify_pass` and the webhooks `fan_out` / `due`); `crates/plugins/notify`
(the owner's mail on `needs_credentials`); `apps/web` (`routes/dashboard/workspace.tsx`, `routes/dashboard/settings.tsx`).

**Storage**: gauzy plugin migration (D70, ids by value): `p_gauzy.connection`, `p_gauzy.employee_map` (FR-001),
`p_gauzy.record` (FR-007), `p_gauzy.seen` (one row per consumed outbox id, the `p_notify.done` pattern). No other
schema changes.

**Testing**: real Postgres with an in-process **fake Gauzy** (axum) that implements create, update and soft delete,
the permission checks, and Gauzy's destructive overlap resolution — so A5's control really loses a log; recorded
fixtures in CI; an opt-in run against a stage Gauzy or test tenant. A1–A9 with controls; the disabled-plugin boot
test (A9, SC-004).

**Constraints**: FR-013 and the ruling — tests and the build use the fake Gauzy or a stage / test tenant
only, never a production Gauzy; a production connection is a maintainer action; D97 §1 — the
credential is sealed under its own key outside the database, never logged, never returned, and the plugin fails
closed without the key (A7); D86 — no buyer identity reaches Gauzy; D13 — committed outbox rows only; D70 — plugin
migrations, no cross-schema keys; D89 — a block sale is one log of its window, no minute invented; constitution I —
disabled = zero bytes, no routes, boot unaffected; VIII — `EVER_NOW_GAUZY_SECRET_KEY` optional, the plugin dormant
without it; FR-003 — no workspace-credential scope reaches a connection; `api_url` is `https` (loopback `http` for
the fake), the rule webhook endpoints follow (`crates/plugins/webhooks/src/store.rs`), stated in this plugin's own
code (no sibling edge). D125: no northwind.example ↔ Gauzy path is created.

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | A new plugin, consuming events only; the client crate depends on nothing of Ever Now | PASS |
| II. Permissive licences | `reqwest`, `serde`, `chacha20poly1305` already in the tree | PASS |
| III. Money path is privileged | Untouched: the connector reads committed facts and writes to Gauzy only | PASS |
| IV. Real-time | Not on the public stream; console reads state | PASS |
| V. Measured performance | Batched pass (one outbox page per tick); one Gauzy call per changed record | PASS |
| VI. Spec first | Approved, D125 filed | PASS |
| VII. Done = spec + docs + tests | A1–A9 with controls against the fake Gauzy; no production writes | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | client crate; plugin + migrations; sealed credential; connect (with the test call), map, disconnect routes; record builder for both sources; the layout; the idempotent writer; retries, parking, `needs_credentials` + mail; worker pass; OpenAPI + SDK | FR-001–FR-013 | A1–A9 on the fake Gauzy; SC-001–SC-004 |
| **B — console web** | the Gauzy screen in the workspace console and the seller's own settings: connect form, mapping table, state, last write, backlog, parked and `needs_mapping` with reasons, "retry parked" | FR-014, FR-003 (forms) | US1, US4 in the console; SSR tests JS off |

## Assumptions (recorded per "use defaults")

- **Consumed rows are marked, not watermarked**: outbox ids are ULIDs — time order, not commit order — so a bare
  `id > cursor` could skip a row that commits late (a read-back cursor follow-up). `p_gauzy.seen` marks
  each row; replay from any point is safe because `record_key` is the idempotency key.
- **Slot records wait for the refusal window**: `time.slot_ended` fires before `refusal_closes`, and a refusal or an
  upheld dispute later refunds the slot in full (FR-006: no record). A slot record is written once `refusal_closes`
  has passed with no dispute, or at `escrow.resolved` that is not `refunded`. A pool sale's `time.slot_ended` builds
  nothing (its minutes come as `usage.accepted`).
- **Time zone**: no profile time zone exists on `develop`, so slot records use UTC (the spec's fallback) and split at
  00:00 UTC; usage records use the report's `billing_tz`.
- The refresh exchange and the soft delete are Gauzy's own (verified on stage before the build); a `401` refreshes
  once, then `needs_credentials` and an outbox event the notify plugin mails to the workspace owners.
- `worker_ref`: the account handle, the member handle (or position when it has none), or the report's
  `instance_ref`.
- The client crate is listed under T1 in `Cargo.toml` (no `ever-now-*` dependency, below the plugin that uses it);
  `tools/check-crate-tiers.mjs` verifies the edge.
- The Gauzy CRs (AI-agent employee type, idempotent create by external key, tenant API keys on time-log routes) are
  tracked in Gauzy and block nothing here.
