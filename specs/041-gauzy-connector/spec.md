# Feature 041: The Gauzy connector — one time feed per seller

**Gauzy baseline**: Gauzy facts were read from `ever-co/gauzy` at `a6788952a0`.

**Status**: Approved. **Enabling the connector against a production Gauzy stays a MAINTAINER ACTION** (Gauzy is a production system); builds and tests use a fake Gauzy or a test tenant only.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D125** — time reaches Gauzy only via Ever Now or Ever Ops, never from Northwind Studio; the
**Gauzy connector lives in Ever Now** as a seller-level integration: sold slots and delivered hours become Gauzy
time logs, one feed per seller; Ever Ops reports its metered minutes to Ever Now for its profiles; the connector
crate is reusable by Ever Ops. At launch only Ever Now's connector writes to Gauzy; an Ever Ops → Gauzy connector
for direct engagements is a later option, off by default. Time logs carry `reason` per hour bucket; `source` per
Gauzy's vocabulary. A seller's week of hours appears once in Gauzy, re-runs create no duplicates, and no
northwind.example ↔ Gauzy path exists.

## Evidence labels

**CONFIRMED** (in the code, or in Gauzy at the commit above) · **PRODUCT LAW** (a
filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

Northwind Studio keeps its books in Gauzy. Every hour its agents, teams and people sell on Ever Now — and every
minute Ever Ops meters for them — must appear once in Northwind Studio's Gauzy as a time log, and change when a late
correction changes it. Any other seller who runs Gauzy wants the same. Today:

- **Nothing in Ever Now talks to Gauzy** (no client, no plugin, no configuration). CONFIRMED.
- **Ever Now has the facts**: sold slots with their windows (`p_auction.slot`, `time.slot_ended` at
  `slot.end`) for every seller; for pool listings, accepted usage-report versions per engagement and day
  (Feature 039). Imported.
- **Ever Now has a pattern for third-party secrets at rest**: TOTP seeds are encrypted with
  XChaCha20-Poly1305 under a key outside the database (`crates/auth/src/totp.rs`, `EVER_NOW_TOTP_KEY`, D97 §1),
  and refused when the key is absent. CONFIRMED.
- **Gauzy's manual time API** (`packages/core/src/lib/time-tracking/time-log/time-log.controller.ts`):
  `POST /api/timesheet/time-log` (permission `ALLOW_MANUAL_TIME`) and `PUT /api/timesheet/time-log/{id}`
  (`ALLOW_MODIFY_TIME`), both behind a **user JWT** and the organisation permission guard. The create input
  (`ITimeLogCreateInput`) has `employeeId`, `projectId`, `startedAt`, `stoppedAt`, `logType`, `description`,
  `reason`, `isBillable` — and **no external id**, so Gauzy cannot deduplicate a create. CONFIRMED (Gauzy).
- **Gauzy resolves overlaps destructively**: `addManualTime` looks up conflicting logs for the employee and
  "resolve[s] conflicts by deleting conflicting time slots" (`time-log.service.ts`). Two records of one
  employee written over the same minutes would erase each other. CONFIRMED (Gauzy).
- **The time-log source**: `TimeLogSourceEnum` (`packages/contracts/src/lib/timesheet.model.ts` in Gauzy) has
  `WEB_TIMER = 'BROWSER'`, which every Gauzy version accepts; a sale made on the web is web time (FR-010).
  CONFIRMED (Gauzy). `source` is the system the time came from; an AI-agent **employee type** is a separate
  Gauzy change.
- **Gauzy's tenant API keys** (`X-APP-ID` / `X-API-KEY`, `ApiKeyAuthGuard`) guard only a few routes today
  (e.g. email-check), not time logs. CONFIRMED (Gauzy).

## Scope and ownership

### Owned by Feature 041

- A **`gauzy` plugin**: the per-seller connection (per workspace, or per account without one), the employee
  and project mapping, the encrypted credential, the record builder, the idempotent writer, the console screen.
- The **time-record contract** between Ever Now and Gauzy.
- A **Gauzy client crate** with no Ever Now dependency, shareable with Ever Ops later (off by default there, D125).

### Imported ownership

- **Feature 039** owns accepted report versions and publishes the event this feature consumes (FR-005);
  **Feature 034** owns workspaces and their console; **Feature 030** owns team members.
- **Gauzy** owns its API; the Gauzy CRs (AI-agent employee type; idempotent create by external key; tenant
  API keys on time-log routes) are tracked there, and this feature works without them.

### Out of scope

- Gauzy invoices (built in Gauzy from its timesheets; OP-041-5), Gauzy → Ever Now sync, an Ever Ops → Gauzy
  connector (D125), any northwind.example ↔ Gauzy path (D125: there is none, and nothing here creates one).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D70 | Plugin-owned migrations, no cross-schema foreign keys | `p_gauzy.*` references slots, reports and handles by value | Cites |
| D13 | An event exists only if its change committed | The connector consumes committed outbox rows only | Cites |
| D97 §1 | Second-factor seeds encrypted at rest with a key outside the database | The same scheme for the Gauzy credential, under its own key | Cites |
| D86 | Buyer contact only after the capture | No buyer data is written to Gauzy (only the seller's own time) | Cites |
| D89 | The block is the unit | A block sale is one time log of its window; no minute is invented | Cites |
| Constitution I, VIII | Everything is a plugin; optional services are additive | Disabled plugin = zero bytes, no routes, boot unaffected | Cites |
| D125 | See header | Implemented here | PRODUCT LAW (D125) |

## The time-record contract

One **time record** per seller, slot, billing day and worker:

```
{record_key, seller_handle, workspace_id | null, slot_id, billing_day, billing_tz,
 worker: {kind: account | member | instance, ref},       -- the handle, member handle/position, or instance_ref
 minutes, source: ever_now_usage | ever_now_slot,
 report_id | null, version, started_at, stopped_at, reason, billable: true}
```

- `record_key = ever-now:{workspace or seller}:{slot_id}:{billing_day}:{worker.kind}:{worker.ref}`.
- **Usage source** (pool sales, Feature 039): one record per accepted version's `by_member[]` entry (teams
  billed per member, human engagements) or `by_instance[]` entry (agents, teams billed as a team); `minutes` as
  reported; `version` = the report's version; `reason` = the report's `work_summary`.
- **Slot source** (block sales, every seller): one record per settled slot at `time.slot_ended`, `started_at` /
  `stopped_at` = the slot's window (split at midnight of the seller's time zone into one record per day),
  `version` = 1, `reason` = "Ever Now sale". The days' `minutes` add up to the slot's, and a piece shorter
  than a minute is kept as one minute; only a piece under a second, which Gauzy counts as nothing, is left out.
- Gauzy fields: `employeeId` from the mapping; `projectId` from the mapping (per account, else the connection's
  default); `logType = MANUAL`; `source = BROWSER` (FR-010); `isBillable = true`; `description = "Ever Now · @{handle} · slot
  {slot_id}"`; `reason` as above. No buyer identity is written.

## User scenarios and acceptance

### User Story 1 — A seller connects Gauzy (Priority: P1)

**Acceptance scenarios**:

1. **Given** a workspace owner in the console, **When** they enter the Gauzy API URL, tenant and organisation
   ids, a default project and the connector user's refresh token, and map each account (and each team member)
   to a Gauzy employee, **Then** the connection is stored with the token encrypted at rest, a test call reads
   the organisation's employees, and the connection is `active`.
2. **Given** an account with no employee mapping, **Then** its records wait in `needs_mapping`, listed in the
   console, and are written once mapped — never dropped.
3. **Given** the instance has no `EVER_NOW_GAUZY_SECRET_KEY`, **Then** connecting is refused with a sentence naming
   the key (fail closed).

### User Story 2 — A week appears once, and stays once (Priority: P1)

**Independent test**: a stage Gauzy, a workspace with an operated agent on a pool listing, a team billed per
member and a human block seller, seven days of reports and sales.

**Acceptance scenarios**:

1. **Given** a week of accepted reports and settled slots, **When** the connector runs, **Then** each record
   appears exactly once in Gauzy with the mapped employee, project, minutes, `source = BROWSER` and the reason.
2. **Given** the connector is re-run, restarted mid-batch, or receives the same event twice, **Then** Gauzy
   gains no duplicate (the connector's `record_key → time-log id` map; a create is only issued for a key with
   no map entry, under a row lock).
3. **Given** version 2 of a day (120 → 138 minutes), **Then** the existing Gauzy log is **updated** to 138, not
   a second one created; **Given** a correction to 0, **Then** the log is soft-deleted in Gauzy (Gauzy's
   default delete keeps the row) and the map marks it `corrected_to_zero`; nothing is hard-deleted.

### User Story 3 — Logs never overwrite each other (Priority: P1)

1. **Given** one Gauzy employee with three records on one day (two engagements of one agent and a slot),
   **Then** usage records are laid back to back from 00:00 of the billing day in `billing_tz`, ordered by
   `record_key`, after any slot-sourced interval of that day, so no two intervals of one employee overlap and
   Gauzy's conflict resolution deletes nothing (control: an overlapping fixture makes Gauzy drop a log, which
   the test detects).
2. **Given** an employee-day whose records exceed 1,440 minutes (concurrent instances), **Then** the excess
   records go to `needs_mapping` with "map the parallel instances to more Gauzy employees", and nothing partial
   is written for them.

### User Story 4 — Failures are visible and retried (Priority: P2)

1. **Given** Gauzy is down or answers `5xx`, **Then** writes retry with backoff and the console shows the
   backlog; **Given** `401`, the connection becomes `needs_credentials` and the owner is mailed; **Given** a
   `400` on a record, it is parked with Gauzy's message, and later records continue.

### Edge cases

- **A slot cancelled before its start or refunded in full**: no record (nothing was delivered); a record already
  written for a refunded pool's drawn minutes stays (those minutes were worked).
- **A seller with no workspace**: the connection is per account, in that seller's own console.
- **Time zones**: usage records use the report's `billing_tz`; slot records the seller's profile time zone, else
  UTC.
- **Disconnecting**: stops new writes; the map is kept so a reconnect continues without duplicates.

## Functional requirements

### A. The plugin and its connection

- **FR-001** (PROPOSED) A new `gauzy` plugin MUST own `p_gauzy.connection (id, workspace_id NULL, account_id
  NULL, api_url, tenant_id, organization_id, default_project_id, credential_ciphertext, credential_nonce,
  status CHECK (status IN ('active','needs_credentials','disabled')), created_by, created_at, updated_at)` with
  exactly one of `workspace_id` / `account_id`, and `p_gauzy.employee_map (connection_id, worker_kind CHECK
  (worker_kind IN ('account','member','instance')), worker_ref, employee_id, project_id NULL, PRIMARY KEY
  (connection_id, worker_kind, worker_ref))`. Ids are Gauzy UUIDs carried by value.
- **FR-002** The credential (the connector user's Gauzy refresh token) MUST be encrypted at rest with
  XChaCha20-Poly1305 under `EVER_NOW_GAUZY_SECRET_KEY` (the `crates/auth/src/totp.rs` scheme), never logged, never
  returned after entry; without the key the plugin refuses to store or use one.
- **FR-003** Connecting, mapping and disconnecting are owner / admin console actions (Feature 034 FR-004) or the
  seller's own console; no workspace-credential scope reaches them (a credential never handles a secret of the
  seller's other systems).
- **FR-004** A disabled plugin MUST ship zero bytes to the browser, register no routes and not affect boot
  (constitution I's standing test).

### B. Inputs

- **FR-005** The connector MUST consume committed outbox rows only: `time.slot_ended` (block sales) and
  `usage.accepted` (pool sales — an event Feature 039 publishes in the acceptance transaction of each final
  version; requested from Feature 039, registered in Feature 033's catalogue with an empty public allowlist).
  Its cursor is the outbox id; replay from any cursor is safe.
- **FR-006** For each input the record builder MUST produce the records of *The time-record contract*; a slot
  that was cancelled before its start or fully refunded produces none.

### C. Writing to Gauzy

- **FR-007** (PROPOSED) `p_gauzy.record (record_key PK, connection_id, slot_id, billing_day, worker_kind,
  worker_ref, minutes, version, started_at, stopped_at, state CHECK (state IN ('pending','written',
  'needs_mapping','parked','corrected_to_zero')), gauzy_time_log_id NULL, last_error NULL, updated_at)` MUST
  be the idempotency map: a create is issued only for a key with no `gauzy_time_log_id`, under a row lock, and
  the returned id is stored in the same transaction as the state change.
- **FR-008** A higher `version` for a key MUST be written as `PUT /api/timesheet/time-log/{id}` with the new
  interval and minutes; a lower or equal version is ignored; a correction to 0 minutes is a soft delete in Gauzy
  and the state `corrected_to_zero`.
- **FR-009** Intervals of one Gauzy employee on one day MUST never overlap: slot records keep their real
  windows; usage records are laid back to back from 00:00 `billing_tz` after them, in `record_key` order; an
  employee-day over 1,440 minutes parks the overflowing records as `needs_mapping` (US3.2).
- **FR-010** Gauzy calls MUST use `logType = MANUAL`, `source = BROWSER` (Gauzy's `WEB_TIMER`, accepted by
  every Gauzy version), `isBillable = true`, the mapped
  employee and project, and the contract's description and reason; the connector's Gauzy user needs
  `ALLOW_MANUAL_TIME` and `ALLOW_MODIFY_TIME` and the right to log time for the mapped employees, which the
  connection test verifies.
- **FR-011** Errors: `5xx` / timeouts retry with backoff (at most 24 h, then `parked`); `401` refreshes the
  token once, then sets the connection `needs_credentials` and mails the owner; `4xx` parks the record with
  Gauzy's message; one parked record never blocks the others.

### D. Client crate, tests, production

- **FR-012** The Gauzy HTTP client MUST be a separate crate with no dependency on Ever Now's crates, so Ever Ops
  can reuse it later (D125: off by default there).
- **FR-013** Tests MUST run against a stage Gauzy (or a recorded fake in CI); no test writes to a production
  Gauzy. Enabling a production Gauzy connection for a seller is a **maintainer action**.
- **FR-014** The console MUST show per connection: state, last write, backlog, parked and `needs_mapping`
  records with their reasons, and a "retry parked" action.

## Key entities

| Entity | Home | Key fields |
|---|---|---|
| Gauzy connection | gauzy plugin | owner (workspace or account), URL, tenant, organisation, default project, encrypted credential, state |
| Employee map | gauzy plugin | worker (account / member / instance) → Gauzy employee, project |
| Time record | gauzy plugin | record key, minutes, version, interval, state, Gauzy time-log id |

## Success criteria

- **SC-001** A seller's week appears once in stage Gauzy; re-runs and duplicate events create no duplicates.
- **SC-002** Version 2 updates the Gauzy log in place; a correction to 0 soft-deletes it.
- **SC-003** No two Gauzy logs of one employee overlap in the test corpus (so Gauzy deletes nothing).
- **SC-004** The disabled plugin ships zero bytes and the boot test passes without it.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | A week of records written once | A second run writes nothing (Gauzy request log empty) |
| A2 | Duplicate `usage.accepted` delivery → one Gauzy log | Removing the map lookup makes the test create two |
| A3 | v2 → `PUT` with 138 minutes | v1 replayed after v2 is ignored |
| A4 | Correction to 0 → soft delete, state `corrected_to_zero` | A non-zero correction keeps the log |
| A5 | Three records of one employee-day do not overlap | An overlapping fixture loses a log in Gauzy |
| A6 | Unmapped worker → `needs_mapping`, written after mapping | A mapped worker is written at once |
| A7 | Missing `EVER_NOW_GAUZY_SECRET_KEY` → connect refused | With the key → connect succeeds |
| A8 | `401` → `needs_credentials`, owner mailed | `200` keeps `active` |
| A9 | Disabled plugin: zero bytes, no routes | Enabled: routes present |

## Plugin surface

- **Gauzy plugin** (new): connection, mapping, record builder, writer, worker job, console screen.
- **Gauzy client crate** (new, no Ever Now dependency).
- **Auction plugin** (Feature 039): the `usage.accepted` outbox row (requested here).
- **Web**: the console's Gauzy screen.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-041-1 | Gauzy credential | The refresh token of a dedicated connector user in the seller's Gauzy organisation; tenant API keys once Gauzy accepts them on time-log routes (a Gauzy change) |
| OP-041-2 | Interval synthesis for day totals | Back to back from 00:00 in `billing_tz`, after real slot windows |
| OP-041-3 | Employee-days over 24 h (concurrent instances) | Parked as `needs_mapping`; the seller maps instances to more employees |
| OP-041-4 | Correction to 0 | Soft delete in Gauzy, `corrected_to_zero` here |
| OP-041-5 | Invoices | Not written; Gauzy builds invoices from its timesheets |
| OP-041-6 | Who may configure | Workspace owners and admins (or the seller), never a workspace credential |

## Design choices

1. **`source`**: the connector sends `BROWSER` (FR-010). An AI-agent **employee type** is a separate Gauzy
   change, which this feature does not need.
2. **Overlaps**: Gauzy deletes conflicting time on manual create, so FR-009 rules out overlapping intervals.
3. **Correction to 0** is a soft delete: Gauzy's manual-time path refuses an empty start/stop interval ("Please
   select valid Date, start time and end time"), and nothing is deleted because Gauzy's default delete is
   soft.
4. **Credential**: Gauzy's time-log routes take a user JWT, not tenant API keys — API keys on
   time-log routes are a change Gauzy still needs.
5. **Invoices** are left to Gauzy (OP-041-5).
6. **The input event** is `usage.accepted`, requested from Feature 039, so report versions arrive on a named
   transport.

## Assumptions and dependencies

- Depends on Feature 039 for usage-sourced records; slot-sourced records for block
  sellers work without it. Uses Feature 034 for workspace consoles.
- Gauzy CRs tracked (not blocking): AI-agent employee type; idempotent create by external key; tenant API keys on
  time-log routes.
