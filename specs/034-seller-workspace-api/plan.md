# Implementation Plan: Seller workspaces and the full listing API

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D120**); `develop` with the
spec merged.

**Approval gate**: passed — the spec is approved and D120 is filed. Nothing in this plan waits on a decision.
Real money on a workspace waits for whatever gate real money waits for today (D81); every proof runs on the
fake rail or Stripe TEST.

## Summary

A provider gets a **workspace**: people (owner, admins, members) who sign in as themselves, any number of
**workspace-owned seller accounts** with no e-mail and no login, and a **workspace credential**
(`ever_now_ws_…`, closed scopes, no spend caps, no buy side) that Ever Ops uses against
`/v1/seller-workspace/*`. Profile and listing writes run through the same handlers' bodies as the console
routes (extracted, not copied). Payees become grants per workspace plus a per-account payout route, so one
connected account receives for many accounts. A listing may choose `start_rule = operator_slots`; then
pushed operator windows gate and book the start, and the sale commits a `scheduled_start`.

## Technical Context

**Language/Version**: the pinned Rust workspace (axum, sqlx, tokio); TypeScript/SolidStart web.

**Primary Dependencies**: `crates/auth` (identity, sessions, TOTP — D97 §1), `crates/api` (composition root,
`auth.rs` credential resolution, `profiles.rs::save_profile`, `market.rs::upsert_listing`, `payouts.rs`,
`webhook_desk.rs`, `openapi.rs`), `crates/db` (core migrations), `crates/plugins/payments-stripe` (payee
store), `crates/plugins/webhooks` (endpoints, topics), `crates/plugins/notify` (recipients),
`crates/plugins/auction` (listing, engine start computation), `crates/checkout` (buy-now intents),
`apps/web` (console).

**Storage**: one core migration (workspace, membership, credential, audit, account-creation requests,
`account.workspace_id`, nullable `account.email` with a CHECK, `account.deactivated_at`); plugin migrations
in `p_payments_stripe` (payee grants, account payout), `p_webhooks` (workspace endpoints), `p_auction`
(listing `start_rule`, operator windows and holds). Applied migrations are never edited (D70).

**Testing**: real-Postgres integration tests in `crates/api/tests/seller_workspace*.rs` (the acceptance table
A1–A11, each with its control), a tenancy suite with a deliberately dirty resolver that must fail, a
100-iteration capacity race on real Postgres (SC-005), unit tests for scopes and the start computation,
Playwright for the console smoke.

**Target Platform**: the existing api / worker / web images; self-host compose unchanged (no new service).

**Performance Goals**: no change on public pages; credential resolution is one indexed lookup by token hash;
`last_used_at` coalesced to once a minute (FR-015).

**Constraints**: no `unwrap()`; no `kind`/`managed_by` in a `WHERE`/`ORDER BY` (D50 §1 — `start_rule` is a
listing attribute); no plugin-to-plugin dependency (the auction plugin learns nothing about workspaces);
every refusal in words; no removal of any route or behaviour (personal sellers byte-for-byte unchanged).

**Scale/Scope**: ≤ 1,000 accounts per workspace; 60 creations a minute; 600 other writes a minute.

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Workspace/credential are core identity (T2, like sessions and keys); payees, endpoints and windows live in their plugins' schemas; the composition root (`crates/api`) wires them; no plugin imports another | PASS |
| II. Permissive licences | No new dependency | PASS |
| III. Money path is privileged | Only the payout **destination** changes; tier, guard and refusal window stay per selling account (FR-031); entity on every row (D66); holds and bookings in the sale's transaction | PASS |
| IV. Real-time | "Starts:" patches on `listing.updated`; the console reads live | PASS |
| V. Measured performance | No public-page change beyond one field | PASS |
| VI. Spec first | Approved, D120 filed | PASS |
| VII. Done = spec + docs + tests | A1–A11 with controls; docs in `docs/api/seller-workspace.md` | PASS |
| VIII. Self-hostable | No new service; `EVER_NOW_TOTP_KEY` absent → owner-only actions fail closed with a sentence | PASS |
| IX. One domain, one action layer | Every action once, exposed on the console (session) and the API (credential); no MCP write (OP-034-11) | PASS |
| X. Honesty | Refusals name the scope, the role or the console | PASS |

## Architecture

```text
Ever Ops ──Bearer ever_now_ws_…──► /v1/seller-workspace/* ─┐
owner/admin ──session (+Ever-Now-Workspace)──────────────┤ seller_workspace.rs (composition root)
                                                     │   ├─ resolve: credential → workspace + scopes
every other route ──request_actor()──► 403           │   │           session → member role
  workspace_credential_not_accepted (fail closed)    │   ├─ accounts: create (claim checks), pause, deactivate
                                                     │   ├─ profile/listing: profiles::save_for / market::upsert_for
                                                     │   ├─ payee route → p_payments_stripe.account_payout
                                                     │   ├─ availability → p_auction.operator_slot
                                                     │   └─ audit row in every write's transaction
```

### Decisions

1. **The credential is a third `Credential` variant** (`ever_now_ws_` prefix). `request_actor` — the resolver
   every existing route uses — refuses it with `403 workspace_credential_not_accepted`, so no existing route
   can be reached by it, by construction (FR-012). Only `seller_workspace.rs` resolves it.
2. **`Account.email` becomes `Option<String>`.** Every reader is fixed at compile time; the notify plugin
   addresses a workspace account's seller mail to the workspace's owner and admins (FR-046), and no
   `mail_outbox` row is ever written without an address (a sweep test).
3. **Workspace accounts never get a session**: `create_session`, `issue_login`, key issuance and the buy
   lanes refuse an account with `workspace_id` explicitly (FR-006), not by failing on a NULL.
4. **Profile and listing writes reuse the console's bodies**: `save_profile` and `upsert_listing` are split
   into a thin credential-resolving handler and a `…_for(account/handle, body, source)` core called by both
   surfaces (FR-023). The listing's `version` is a digest of its stored terms — no column, so every
   writer, a sale's ratchet included, moves it — and `If-Match` compares it (FR-020).
5. **Second factor on the public site** reuses `ever_now_auth::staff`'s account-level TOTP
   (`begin_enrolment`, `confirm_enrolment`, `verify_code`): `/v1/my/second-factor/enrol|confirm`, and
   owner-only actions carry the code in a `Ever-Now-Second-Factor` header (FR-049).
6. **Payee routing is one query change**: `payee_for_account` resolves `account_payout` first, then the
   account's own row; standing updates are already keyed by connected account (FR-029, FR-030).
7. **Operator windows live in the auction plugin**; the start computation is a pure function beside
   `slot_commitment` with property tests; holds are rows locked with the window (FR-037–FR-040).

## Phases (one PR each, merged into `develop` as each is coherent)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **1 — core** | migrations; `Account.email` optional; `ever_now_auth::workspace` (create, members, credential mint/resolve/revoke, audit, account creation); credential classification + global refusal; `/v1/seller-workspace` `GET /`, accounts (list, get, create idempotently, pause/deactivate), profile and listing (`GET`/`PUT`, `If-Match`); console session routes (create workspace, members, credentials with second factor); `/v1/my/second-factor/*`; OpenAPI | FR-001–FR-025, FR-049–FR-051 | A1–A5, A9 on real Postgres; tenancy suite with dirty control |
| **2 — webhooks, replay, mail** | `p_webhooks.endpoint.workspace_id`; `/webhooks`; `/events?after=` for the workspace; notify recipients for workspace accounts | FR-034–FR-036, FR-046 | A11; workspace endpoint receives a seller event; mail sweep |
| **3 — payees and read-back** | `payee_grant`, `account_payout`; routing; staff `payee.register`; console attach/detach; `PUT /accounts/{id}/payee`; `GET /slots`, `/slots/{id}`, `/payouts` | FR-026–FR-033, FR-044, FR-045 | A7, A8; 30 accounts → one connected account on the fake rail (Stripe TEST when keys are present) |
| **4 — operator slots** | `start_rule`, windows, holds, start computation in buy-now and rounds; `/availability`; "Starts:" on profile, buy panel, checkout | FR-037–FR-043 | A6, A10; 100-iteration race (SC-005) |
| **5 — console** | `apps/web` `/dashboard/workspace/*`: accounts, editors, credentials, payees, members, audit, sales | FR-048 | Playwright smoke on the dev stack |

## Assumptions (the documented defaults)

- `Ever-Now-Second-Factor` header carries the owner's TOTP code for owner-only actions (the spec names the factor,
  not its transport).
- `deactivated` is a new `account.deactivated_at`; a deactivated account's profile answers `404` on every
  public read and its listing refuses sales, exactly like a paused listing plus unpublication (reversible).
- A workspace account's handle is claimed through `ever_now_auth::claim_handle` plus the same retirement,
  confusable and screening checks `POST /v1/handles/claim` runs; the screen holding a handle answers `409
  handle_under_review` and creates nothing.
- Rate limits are counted from the workspace audit log (every write writes one row in its own transaction),
  so they hold across API replicas without a new store.
