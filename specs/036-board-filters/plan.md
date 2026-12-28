# Implementation Plan: Board filters — Operated, Automated, operated by, billing mode, rate band, start

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed with D118); `develop` at the
merge of spec 032 (the Teams board), so `market = 'team'` exists, every row carries spec 031's `badges` and
`operated_by`, and spec 034's operator windows feed the market read's start.

**Approval gate**: passed — approved with every default it documents (OP-036-1 … OP-036-5).

## Summary

Five optional, closed-vocabulary query parameters (`run`, `operated_by`, `billing`, `rate`, `starts`) on
`GET /v1/tags/{slug}/board` and `GET /v1/boards/today`, parsed and canonicalised once into a `BoardFilter`.
With no filter the response is byte-identical to today's. With any filter the board is evaluated over the
existing bounded pool (`RESORT_POOL = 1_000` by paid rank): each owner returns the matching sellers for its
facets in one batched call, the API intersects, keeps each row's unfiltered rank, orders, pages, and echoes
`filters` and `population {bound, searched, matched}`. The cache key gains the canonical filter string. The
web adds a server-rendered `GET` filter bar on `/` and `/tag/{slug}`, a `308` to the canonical URL,
`noindex` + canonical on filtered pages, and an honest empty state.

## Technical Context

**Primary Dependencies**: `crates/api` (`board.rs` `BoardQuery`, the pool, the response; `boards.rs`
today's board; `mcp.rs` `get_tag_ranking`; `openapi.rs`), `crates/plugins/profiles` (`matching_run`,
`matching_operator_host` over spec 031's derivation and the published `operating_org` link host),
`crates/plugins/auction` (`matching_rate`, `matching_start` over the listing, the next slot's floor and
the market read's start function), `apps/web` (filter bar, canonical redirect, robots, empty state).

**Storage**: none (no table, no migration).

**Testing**: real-Postgres API tests A1–A10 on a seeded fixture of 12 teams; web SSR tests for the bar
with JavaScript off, the redirect, `noindex` and the empty state.

**Constraints**: D50 §1 — filters narrow a read; nothing on the sale path reads them; constitution I — no
plugin reads another's tables, the API composes the intersection; D72 — exact decimal from minor units,
no conversion (a non-USD listing matches no band); FR-007 — one derivation produces both the badge and
`run`; FR-016 — one batched query per owner for the pool, never one per row.

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Each facet is answered by its owner's store function | PASS |
| II. Permissive licences | IDNA mapping uses the `idna`/`url` crate already in the tree, if present; otherwise a recorded dependency check | PASS (verify) |
| III. Money path is privileged | Untouched | PASS |
| IV. Real-time | Filtered pages subscribe to the same topics; rows never move under a pointer | PASS |
| V. Measured performance | One bound, batched enrichment | PASS (100k measurement recorded as not run if not run) |
| VI. Spec first | Approved | PASS |
| VII. Done = spec + docs + tests | A1–A10 with controls; spec 016 pointer under FR-037/061/078 | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | `BoardFilter` parse + canonicalise; FR-003 refusals; pool evaluation; owner match functions; `filters` + `population`; cache key; MCP args; OpenAPI + SDK snapshot; spec 016 pointer | FR-001–FR-011, FR-014, FR-015 | A1–A10 on real Postgres |
| **B — web** | filter bar (`GET` form) on `/` and `/tag/{slug}`; `308` to canonical; `noindex` + canonical; empty state with "Clear filters"; population sentence; labels per FR-013 | FR-002 (web), FR-012, FR-013 | SSR tests, JS off |

## Assumptions (recorded per "use defaults")

- **Feature 037 is not built**: `billing` is refused on every market ("billing mode is not available yet") and not
  offered in the bar; `rate` uses the next slot's floor per hour only (no fixed-price list price yet). A4's
  fixed-price half waits for Feature 037 and is recorded as such.
- `starts` uses the market read's start computation, which already honours spec 034's operator windows.
- `run=automated` on a team: at least one published agent member with `operated = false` (OP-036-5).
- Facets offered on every market where they can match (OP-036-1); no facet counts (OP-036-4); no filters on
  the daily archive or the all-time board (OP-036-3).
- The canonical order of the filter string is `billing, operated_by, rate, run, starts` (FR-011).
