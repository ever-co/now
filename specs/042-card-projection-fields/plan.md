# Implementation Plan: Listing fields on the public projection and the `<ever-now-card>`

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D126**; amends spec 024's card
contract and spec 018's public profile). Beyond the spec's problem statement,
`GET /v1/profiles/{handle}` (`crates/api/src/profiles.rs` `public_profile`) already
carries `kind` with `team` (030), `badges` and `operated_by` (031, `crates/api/src/operated.rs`) and a team's published
`members` (030, `crates/api/src/team_members.rs`); MCP `get_profile` is the same handler; the HTML, Markdown and
JSON-LD renderings share one source with a parity test (`apps/web/src/profile-projection.test.ts`, with
`profile-team.test.ts`, `profile-operated.test.ts`, `profile-private-absence.ssr.test.tsx`). The market read's
committed start, operator windows included, is `matching::next_starts` (`crates/plugins/auction/src/matching.rs`,
034 / 036). Still not built: the card (no `ever-now-card`, no `/embed/card`), `listing.updated` (033 phase B), and the
fields' owners Feature 037 (`mode`, list price, blocks, billing mode), Feature 039 (`settlement`) and Feature 040 (`trial`).

**Approval gate**: passed — every OP default applies (OP-042-1 … OP-042-4).

**Order**: last of Feature 037, Feature 039, Feature 040 and this — it projects their fields, and each field is absent until its owner
ships (spec §Assumptions). Built after them it lands in one pass with stable fixtures for the
northwind.example site; built earlier, phase A ships `start`, `availability` and the v2 card contract, and
each owner's change adds its own field to the projection and the fixtures.

## Summary

The public projection's `offer` gains `mode`, `list_price_minor`, `blocks[]`, `billing_mode` with
`billing_sentence`, `settlement` and `trial`, each read from its owner's store function by the composition root;
the profile gains a **stable** `start` (`{basis, at, within_nanos}` — never "now + lead" as an instant) and a derived
`availability`. Every field appears identically on REST, MCP, HTML, Markdown and JSON-LD (a fixed-price listing as an
`Offer` with an hourly `UnitPriceSpecification`, each block its own `Offer`). Spec 024's `profile-card.schema.json`
gains projection version 2 beside v1, with recorded fixtures (human auction, agent fixed price with trial, team
`team_rate`) that a listing site consumes. No route, table or migration is added.

## Technical Context

**Primary Dependencies**: `crates/api` (`profiles.rs` `public_profile` / `offer_json`, `mcp.rs` `get_profile`,
`openapi.rs`, `etag.rs`), `crates/plugins/auction` (`matching.rs` `NextStart` / `next_starts`, `store.rs`
`read_listing`, and the owners' reads that Feature 037, Feature 039 and Feature 040 add), `apps/web` (`profile/view.ts`,
`profile/markdown.ts`, `profile/jsonld.ts`, `routes/api/markdown/[handle].ts`, `server/profile.ts`, the parity and
absence tests), `specs/024-embeds-market-data-portable-surfaces/contracts/` (`profile-card.schema.json`,
`examples/`), `ajv` (already a root dev dependency) for the card validation test.

**Storage**: none.

**Testing**: real-Postgres API tests for A1, A4, A5 and A7; the web parity test extended to every new field with an
absence control per field (A2); ajv validation of the v2 and v1 card fixtures with an unknown-property negative (A3);
A6 recorded as not run until a card cache exists.

**Constraints**: D62 / D73 — one projection on every surface, a field on one surface and not another fails parity;
spec 018 FR-043 — terms imported, never recomputed, so each field comes from its owner's store function and no plugin
reads another's tables; D36 — `start` is the same value the buy panel commits; D74 §2.14 — no workspace id, account
id or `ever_ops_link` (the owner-only facts stay in `operated::attach_owner`); D89 — `settlement` is the only pool
fact made public, never minutes or balances, and no `pricing_mode`; D35 — `noWarrantyCopy` stays on the card; D33 —
listing sites may render the projection; no per-hour figure for an auction listing (OP-042-3).

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | The API composes owners' reads, as `offer_json` and `track_json` do | PASS |
| II. Permissive licences | No new dependency (`ajv` is in the tree) | PASS |
| III. Money path is privileged | Read-only; no price computed beyond what the owners publish | PASS |
| IV. Real-time | Unchanged; the body-hash `ETag` keeps polling cheap | PASS |
| V. Measured performance | One batched start read per profile; the body hash stays stable for an idle seller | PASS |
| VI. Spec first | Approved, D126 filed | PASS |
| VII. Done = spec + docs + tests | A1–A5, A7 with controls; A6 recorded until spec 024 US3 | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | `offer` extended from the owners' reads; `start` from an extended `NextStart`; `availability`; privacy allow-list; card schema v2 + v1 kept + fixtures + validation; OpenAPI | FR-001, FR-003–FR-006, FR-008, FR-009 | A1, A3, A4, A5, A7 |
| **B — web** | the fields on the profile HTML, Markdown twin and JSON-LD; parity and absence tests; the cache rule documented for spec 024 US3; spec 024 and 018 pointers | FR-002, FR-007 | A2; A6 recorded; SSR tests JS off |

## Assumptions (recorded per "use defaults")

- `NextStart` gains a `basis` (`queue` | `operator_slot`) and whether the start is now-relative; an idle queue seller
  projects `within_nanos` = the lead, a busy one `at` = the queue tail + lead, an operator window `at`; no window in
  the horizon → both null and `availability: limited` (FR-003, FR-006, OP-042-2).
- `availability` is `unknown` when the start read fails; the profile still answers `200`.
- Fields whose owner has not shipped are absent, never null; their fixtures land with the owner's PR.
- `billing_sentence` is Feature 037's text (its OP-037-6 under block settlement; the D122 sentence only with pool
  settlement); `offer.trial` is `{offered, hours, fee_minor, currency}` — Feature 040 writes its terms in this shape.
- No card cache exists, so FR-007's purge on `listing.updated`, a sale and an operator-window push is specified for
  spec 024 US3 and A6 is recorded as not run; the REST body-hash `ETag` is the cache rule today (A7).
- The v2 schema keeps `additionalProperties: false` and every v1 field; v1 stays beside it for 90 days (FR-005); the
  fixtures live in `contracts/examples/` beside v1's, which the D89 gate scans like any schema.
- No batch read of many profiles (OP-042-4); northwind.example reads per profile with `If-None-Match`.
