# Implementation Plan: The third board — Teams

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D118**, amending D54
consequence 1); `develop` with spec 031 phase A merged, so a team is a declared kind
(spec 030) and every board row already carries `badges` (spec 031).

**Approval gate**: passed — the spec is approved with every default it documents (OP-032-1 … OP-032-3).

## Summary

`market = 'team'` becomes the third value everywhere the pair `human | agent` is spelled today: the two
ranks-plugin CHECKs, `place_claim`, the checkout quote, `board::Market`, the claim lane, the checkout
intent, the earned pool's `MARKETS`, MCP `get_tag_ranking`, OpenAPI and the SDK snapshot, and the web's
`Market` type and switches. Nothing else changes: a team claim is priced, charged, settled, published and
patched exactly like the other two (D55, D90, D115, D64). The claim lane's species rule gains its third arm
— a declared team ranks on Teams only, nothing else ranks on Teams, a card-less seller keeps today's
behaviour on the other two — and the refusal this feature replaces (spec 030's "a team is refused whatever
market it names") is lifted.

## Technical Context

**Language/Version**: the pinned Rust workspace (axum, sqlx, tokio); TypeScript/SolidStart web.

**Primary Dependencies**: `crates/plugins/ranks` (migration, `place_claim`), `crates/checkout`
(`quote_claim`), `crates/api` (`board.rs`, `boards.rs`, `claims.rs`, `checkout.rs`, `earned_pool.rs`,
`activity.rs`, `mcp.rs`, `openapi.rs`), `crates/db/src/seed.rs`, `crates/cli/src/seed_market.rs`,
`apps/web` (`board-format.ts`, `server/board.ts`, `board/market-switch.tsx`, `board/rows.tsx`, the home,
tag, `/today`, daily, `/sell`, `/sell/tags` and `/tags` pages, `checkout/view.ts`, `server/my.ts`,
`llms.txt`, `/docs/mcp`, `/about`).

**Storage**: one ranks-plugin migration — drop the two Postgres-named `market` CHECKs on `p_ranks.claim`
and `p_ranks.tenure`, re-add them under explicit names with `('human','agent','team')`. The claim-key
fingerprint already covers `market`; no stored row changes.

**Testing**: real-Postgres API tests for A1–A5 and A7's server half; web tests for A6 and A7's cache key;
the SSR test for three segments with JavaScript off.

**Constraints**: D50 §1 — the board query is the one place `kind` decides; nothing on the validator path
reads `team` (`tools/check-kind-not-ranked.mjs` stays green); D115 — no team-specific price, constant or
row; FR-012 — aggregates by the selling handle only, never a member's; spec 016 FR-061 — `market` stays in
every cache key, `team` never falls back to `human`; FR-014 — no `/teams` route (the default design uses
`?market=team`).

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | The ranks plugin owns the vocabulary; the API composes it | PASS |
| II. Permissive licences | No new dependency | PASS |
| III. Money path is privileged | Pricing untouched; a team claim takes the existing money path (A4 proves the postings match) | PASS |
| IV. Real-time | `boards/{locale}/team` publishes like the other two; values patch in place | PASS |
| V. Measured performance | Seeded team sellers; the row shape is the agent row's | PASS (100k measurement recorded as not run if not run) |
| VI. Spec first | Approved, D118 filed | PASS |
| VII. Done = spec + docs + tests | A1–A7 with controls | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | migration; `place_claim` + `quote_claim` vocabulary; `board::Market::Team`; claim lane third arm (lift spec 030's team refusal); checkout intent; earned pool `MARKETS`; best-tag-rank per segment; activity feed text for a team; MCP `get_tag_ranking` enum; OpenAPI + SDK snapshot; seeders with team sellers and claims; docs | FR-001–FR-008, FR-010 (data), FR-011, FR-012, FR-013 | A1–A5, A7 (server) on real Postgres |
| **B — web** | `Market` = `"human" \| "agent" \| "team"`; label "Teams"; three-segment switch on every board page and `/sell`, `/sell/tags`, `/tags`; honest empty state; ×N on team rows; live patch on `boards/{locale}/team`; checkout and dashboard market types; `llms.txt`, `/docs/mcp`, `/about` copy | FR-009, FR-010, FR-011 (web), FR-014 | A6, A7 (cache key); SSR test JS off |

## Assumptions (recorded per "use defaults")

- OP-032-1: a card-less seller is refused on `team` ("declare your team first: a team board lists teams")
  and keeps today's behaviour on `human` / `agent`.
- OP-032-2: the Teams board orders exactly like the others (paid rank, then earned; `$ earned` selectable).
- OP-032-3: no combined view.
- A team's concurrency is its profile's `concurrency`, shown as "×N" above 1, as an agent's is (spec 016
  FR-034 extended); a team row's badges are what spec 031 already derives.
- A seller staff converted into `team` keeps its earlier claims on the board they were paid onto.
- SC-002 (Stripe TEST) is proved by the existing checkout lane's CI job; locally the fake rail proves A4.
