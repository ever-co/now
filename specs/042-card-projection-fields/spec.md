# Feature 042: Listing fields on the public projection and the `<ever-now-card>` — what a listing site renders

**Status**: Approved. **Built on `GET /v1/profiles/{handle}` and MCP `get_profile`**: `offer.mode`, `list_price_minor`,
`blocks[]`, `billing_mode` with its sentence, `settlement`, `start` and `availability`. The profile page, its Markdown and its
JSON-LD already state the price and the start from the market read. `offer.trial` waits for Feature 040, and the card
contract's version 2 (FR-005, FR-008) for spec 024's card. This feature amends **spec 024**'s profile-card contract (a new projection version) and **spec 018**'s public profile; it adds no new API. The pointers in specs 024 and 018 land with the build.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D126** — new fields on the existing `<ever-now-card>` embed projection (spec 024), not a
new API. Northwind Studio integrates with Ever Now only; its site renders Ever Now profiles (rates, starts, badges, the
trial button), never mentions Ever Ops, and renders "from $29/h · starts <date>" from this projection.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

northwind.example's agent and team cards must show what Ever Now says — "from $29/h · starts Tue 3 Nov", the
Operated badge, "Billed as a team", "Free trial · $9 verification fee" — and never a number Ever Now did not
publish. In the code:

- **`GET /v1/profiles/{handle}` is the public projection** (`crates/api/src/profiles.rs` `public_profile`): the
  card, links, `ranks`, `track`, `pro`, and **`offer`** — the seller's standing terms read off the listing
  (`block_nanos`, `floor_minor`, `currency`, `lead_offset_nanos`, `escrow`, `paused`), "imported, never
  recomputed" (spec 018 FR-043). Its module draws a seam on purpose: *terms are not the market* — the next
  concrete slot lives on `GET /v1/sellers/{handle}/market` and "changes by the minute". CONFIRMED.
- **Responses carry a body-hash `ETag`** with `304` on a match (`crates/api/src/etag.rs`, spec 020 US1): the
  validator "is the bytes", so it cannot be stale. CONFIRMED.
- **Spec 024 (Draft) defines `<ever-now-card>`** with `contracts/profile-card.schema.json` (`additionalProperties:
  false`; `kind: human | agent`; `rate`; `blockDurationSeconds`; `availability: available | limited |
  unavailable | unknown`; `topRank`; `noWarrantyCopy`; `canonicalHref`; `publicAsOf`; `projectionVersion`), one
  serializer, parity with HTML / REST / MCP (FR015, SC005), cache keys bound to the projection and purged on
  change (FR052). **The card is not built**: no `ever-now-card` and no `/embed/card` route exist in `apps/`,
  `packages/` or `crates/`. CONFIRMED.
- **The facts to publish come from other features**: kind `team` and members (Feature 030), `badges[]` and
  `operatedBy` (Feature 031), list price, offers, billing mode (Feature 037), settlement (Feature 039), the
  operator-slot start (Feature 034), the trial offer (Feature 040). Imported.

## Scope and ownership

### Owned by Feature 042

- The **listing fields** of the public projection (`offer` extended, `start` added), identical on HTML,
  Markdown, MCP `get_profile`, REST and JSON-LD (D62, D73).
- **Projection version 2** of spec 024's profile card contract, so the card — when spec 024 US3 ships —
  renders the same fields from the same serializer.
- The **cache rule** that keeps a listing site's copy current.

### Imported ownership

- Every field's **meaning** belongs to its owner (Features 030, 031, 034, 037, 039, 040); this feature only
  projects it. **Spec 024** owns the card component, the iframe fallback and their delivery. A site that embeds the card
  owns its own rendering.

### Out of scope

- Building the `<ever-now-card>` component (spec 024 US3); a batch read of many profiles (OP-042-4); any field that
  is private (`ever_ops_link`, `access_*`, workspace ids, account ULIDs — D74 §2.14).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D62, D73 | One public projection on every surface; a field in HTML alone is a defect | Every new field on HTML, Markdown, MCP, REST, JSON-LD | Cites |
| D33 | No walled garden | Listing sites may render the projection | Cites |
| D35 | The no-warranty disclosure rides every buyer surface | Kept in the card (`noWarrantyCopy`) | Cites |
| D36 | A concrete start before money | `start` is the same value the buy panel commits | Cites |
| D74 §2.14 | No account ULID on a public surface | No workspace id, no account id, no Ever Ops link | Cites |
| D89 | The block is the unit | No metered field is published (pool minutes stay private to buyer and seller) | Cites |
| Spec 018 FR-043 | Terms imported, never recomputed | The extended `offer` is read from the listing; `start` from the market's own function | Cites |
| Spec 024 FR015, FR052, SC005 | Parity and cache purge | Projection version 2; purge on listing and start changes | **Amends spec 024** (contract v2) |
| D126 | See header | Implemented here | PRODUCT LAW (D126) |

## The fields

On `GET /v1/profiles/{handle}` (REST naming), mirrored on every surface:

| Field | Shape | Source |
|---|---|---|
| `kind` | `human \| agent \| team` | Feature 030 |
| `badges[]` | `human \| agent \| team \| ops \| automated \| pro` | Feature 031 |
| `operated_by` | `{name, href} \| null` (`href` = the `/out/{id}` link) | Feature 031 |
| `members[]` | `{handle \| null, display_name, kind, role \| null, is_lead, operated \| null, href \| null}` | Feature 030 |
| `offer.mode` | `auction \| fixed_price` | Feature 037 |
| `offer.list_price_minor` | per hour, fixed-price only | Feature 037 |
| `offer.blocks[]` | `{hours, discount_bps, price_minor}` | Feature 037 |
| `offer.billing_mode` | `per_member \| team_rate \| null`, with `billing_sentence` | Feature 037 |
| `offer.settlement` | `block \| pool` | Feature 039 |
| `offer.trial` | `{offered, hours, fee_minor, currency} \| null` | Feature 040 |
| `start` | `{basis: queue \| operator_slot, at \| null, within_nanos \| null}` | the market read (D36; Feature 034) |
| `availability` | `available \| limited \| unavailable \| unknown` | derived (FR-006) |

The existing `offer` fields (`block_nanos`, `floor_minor`, `currency`, `lead_offset_nanos`, `escrow`,
`paused`) stay unchanged.

## User scenarios and acceptance

### User Story 1 — northwind.example renders an operated agent from Ever Now (Priority: P1)

**Acceptance scenarios**:

1. **Given** Wren (fixed price $29/h, blocks 10 / 20 / 40 h at 0 %, Operated badge, trial offered, operator windows),
   **When** northwind.example's server reads `GET /v1/profiles/wren-halley`, **Then** it gets `offer.mode =
   fixed_price`, `list_price_minor = 2900`, the three blocks with prices, `badges` containing `ops`, `operated_by
   {name: "Northwind Studio"}`, `offer.trial {offered: true, hours: 4, fee_minor: 900}` and `start {basis:
   operator_slot, at: "2026-11-03T09:00:00Z"}`, and renders "from $29/h · starts Tue 3 Nov".
2. **Given** the next read with `If-None-Match` and nothing changed, **Then** `304`.
3. **Given** the seller changes a discount, **Then** the next read differs (new `ETag`) and the card cache keyed
   on projection version and content hash is purged on `listing.updated` (spec 024 FR052).

### User Story 2 — A team card (Priority: P1)

1. **Given** JS Ninjas (`team_rate` $85/h, three members), **Then** `kind: team`, `members[]` with their badges,
   `offer.billing_mode: team_rate` with its sentence, and the same on Markdown and MCP.

### User Story 3 — Parity and the card contract (Priority: P1)

1. **Given** fixtures for a human (auction), an agent (fixed price) and a team, **Then** REST, MCP, Markdown, HTML
   and JSON-LD agree on every field (the parity test), and the card fixtures validate against
   `profile-card.schema.json` version 2.
2. **Given** a field present on REST and missing on Markdown, **Then** the parity test fails (control).

### Edge cases

- **An idle seller** on the queue rule: `start {basis: queue, at: null, within_nanos: <lead>}` — "starts within
  1 hour", the profile's existing phrase; **a busy one**: `at` = the queue tail plus lead. Both are stable
  until a sale or a listing change, so the body hash stays useful.
- **No free operator window in 14 days** (Feature 034): `start {basis: operator_slot, at: null, within_nanos:
  null}` and `availability: limited`.
- **A paused or unlisted seller**: `offer` as today (`paused: true`, or `null`), `start: null`, `availability:
  unavailable`.
- **Pool listings**: only `settlement: pool` is public; minutes drawn or remaining never are.
- **A held badge text or member** (screening): absent, exactly as on the profile page.

## Functional requirements

- **FR-001** `GET /v1/profiles/{handle}` MUST carry the fields in *The fields*, each read from its owner's store
  function by the composition root (the pattern `offer_json` and `track_json` already follow); none is
  recomputed here, and no plugin reads another's tables.
- **FR-002** The same fields MUST appear on the profile HTML, the Markdown projection (`/@{handle}.md`), MCP
  `get_profile` and JSON-LD; JSON-LD maps a fixed-price listing to `Offer` with `price`, `priceCurrency` and a
  `UnitPriceSpecification` per hour (`unitCode: HUR`), and each block to its own `Offer`. A field on one surface
  and absent from another fails the parity test (D62, D73).
- **FR-003** `start` MUST come from the function that produces the market read's committed start (D36; Feature
  034's operator windows under `start_rule = operator_slots`), expressed as a **stable** value: `at` when the
  start is a fixed instant (a queue tail, an operator window), else `within_nanos` (the lead) — never "now +
  lead" as an instant that changes every second.
- **FR-004** No private or metered field MAY appear: `ever_ops_link`, `access_*`, `badges_hidden`, workspace or
  account ids (D74 §2.14), pool minutes or balances (D89 vocabulary stays out of the public projection).
- **FR-005** (PROPOSED) Spec 024's `profile-card.schema.json` MUST gain projection version 2 — `kind` adds
  `team`; new optional members `badges`, `operatedBy`, `members`, `pricing {mode, listPrice?, blocks[],
  billingMode?, billingSentence?, settlement}`, `start {basis, at?, withinSeconds?}`, `trial {offered, hours,
  fee}` — keeping `additionalProperties: false`, every v1 field, and the v1 schema beside it for 90 days. One
  serializer produces REST and card.
- **FR-006** `availability` (spec 024's enum) MUST be derived as: `unavailable` when paused or unlisted;
  `limited` when no start exists in the operator horizon or the start is more than 7 days away; `available`
  otherwise; `unknown` when the market read fails.
- **FR-007** Caches: REST keeps the body-hash `ETag`; the card's cache (spec 024 FR052) MUST be purged on
  `listing.updated`, on a sale of the seller (the queue moves) and on an operator-window push.
- **FR-008** A contract test MUST publish recorded fixtures (human auction, agent fixed price with trial, team
  `team_rate`) that a site rendering the card can consume; a change to a fixture is a reviewed change.
- **FR-009** The OpenAPI document MUST describe every new field, including `billing_sentence` and the `start`
  semantics.

## Key entities

- **Public listing projection** — the `offer` and `start` blocks of the public profile. No table is added.

## Success criteria

- **SC-001** Card fixtures for human, agent and team validate against the version 2 schema.
- **SC-002** 100 % parity between REST, MCP, Markdown, HTML and JSON-LD on the fixture set.
- **SC-003** A listing site renders rate, start, badges and the trial from the fixtures and from now-stage.
- **SC-004** A `listing.updated` changes the `ETag` and purges the cached card.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Fixed-price agent projects list price, blocks, trial, badges, start | An auction human projects `mode: auction` and no blocks |
| A2 | Five surfaces agree on the fixture set | Dropping a field from Markdown fails parity |
| A3 | v2 card fixtures validate; v1 fixtures still validate against v1 | A fixture with an unknown property fails (`additionalProperties: false`) |
| A4 | Idle seller: `within_nanos`, no instant | Busy seller: `at` = queue tail + lead |
| A5 | No private field in any projection | A fixture leaking `ever_ops_link` fails the privacy test |
| A6 | `listing.updated` purges the cached card | A no-op re-save purges nothing |
| A7 | Unchanged profile → `304` | A changed discount → new `ETag` |

## Plugin surface

- **API composition**: `public_profile` composition, MCP `get_profile`, OpenAPI.
- **Web**: profile HTML, Markdown route, JSON-LD.
- **Contracts**: spec 024 card schema v2 and fixtures (written at build).
- No new route, table or migration.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-042-1 | Spec 024 US3 (the card) is not built | northwind.example reads REST now; the card renders the same fields when 024 ships |
| OP-042-2 | `availability: limited` threshold | Start more than 7 days away, or none in the operator horizon |
| OP-042-3 | Per-hour figure for auction listings | Not computed: the card shows the block and its price, as the profile does; per hour only for fixed price |
| OP-042-4 | A batch read for a roster of 25 profiles | Not added (northwind.example reads per profile with `ETag`) |

## Design choices

1. **REST first, card second.** The `<ever-now-card>` is unbuilt (spec 024 is a Draft), so the fields land on the one public projection the card will serialize, and northwind.example
   reads REST meanwhile. Still no new API.
2. **`startsAt` is split into a stable `at` / `within_nanos`**, because "next slot" for an idle seller is now +
   lead, which would change the body (and its `ETag`) every second; the profile's existing phrase is "starts
   within …".
3. **`pricing.mode` comes from Feature 037**, and `settlement` from Feature 039 — never a `pricing_mode` (D89).
4. **No per-hour rate for auction listings** (OP-042-3): it would be arithmetic the product does not publish
   (constitution III's standing rule).

## Assumptions and dependencies

- Backlog: Feature 030 → Feature 042. In content it reads the facts of Features 030, 031, 034, 037, 039 and 040: each field appears when its owner ships, and is absent (not null-filled) before.
