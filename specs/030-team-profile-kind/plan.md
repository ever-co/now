# Implementation Plan: Team profiles — a third seller kind with a member list

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D116**); `develop` with spec 034 phase 3
merged.

**Approval gate**: passed — the spec is approved and D116 is filed. Nothing here waits on a decision.

## Summary

`team` becomes the third value of the one seller-kind declaration (human · agent · team), write-once like the
other two, shown the human ladder (a team contains people), allowed to raise `concurrency`. A team carries an
ordered member list stored by value in the profiles plugin (`p_profiles.team_member`), screened per member on a
new moderation surface, and projected identically on every public surface (HTML, Markdown, MCP, REST, JSON-LD).

## Technical Context

**Language/Version**: the pinned Rust workspace (axum, sqlx, tokio); TypeScript/SolidStart web.

**Primary Dependencies**: `crates/core/src/slot.rs` (`SellerKind`), `crates/plugins/profiles` (schema, store,
validation), `crates/contracts/moderation` (`Surface`), `crates/api` (`profiles.rs`, `seller_kind.rs`,
`board.rs`, `mcp.rs`, `staff_ops.rs`, `seller_workspace.rs`), `apps/web` (profile route, `profile/kind.ts`,
`profile/jsonld.ts`, `profile/markdown.ts`, dashboard profile editor, `/sell` switch).

**Storage**: one profiles-plugin migration — widen the kind CHECK to include `team` under an explicit name;
`p_profiles.team_member` (FR-007). No foreign key to `account` / `profile` (handles by value, D70).

**Testing**: real-Postgres API tests for A1–A4, A6–A9; the web projection parity test for A5; unit tests for
`SellerKind::Team` and the member validator; the D50 lint unchanged (no `kind` in the validator path).

**Constraints**: no `kind` in a `WHERE` / `ORDER BY` on the validator path (D50 §1 — the member list refusal on a
non-team is a factual-claim refusal like the human concurrency ceiling, decided in the profiles store, not in
the auction); no plugin depends on another; every refusal in words; no price on a team (Feature 037).

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Members live in the profiles plugin; the auction learns nothing | PASS |
| II. Permissive licences | No new dependency | PASS |
| III. Money path is privileged | Untouched: a team sells through the existing lanes | PASS |
| IV. Real-time | The team page is the profile page; it patches as today | PASS |
| V. Measured performance | 25 members max; one indexed read per profile | PASS |
| VI. Spec first | Approved, D116 filed | PASS |
| VII. Done = spec + docs + tests | A1–A9 with controls | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | migration; `SellerKind::Team`; `PROFILE_KINDS`; write-once for team; member store (wholesale write, validation, cap 25, lead rule); screening surface `profile.team_member`; projection `members[]` on REST, MCP, board row card, share kit; staff correction rule (FR-005); workspace `POST /accounts` accepts `team` | FR-001–FR-016, FR-021, FR-022 | A1–A4, A6–A9 on real Postgres |
| **B — web** | team page (header, members grid, lead line), JSON-LD `Organization` + `member[]`, Markdown twin, `kind.ts`, dashboard editor (Team + members), `/sell` switch | FR-015–FR-020 | A5 parity test; SSR test of the page; dashboard editor unit tests |

## Assumptions (recorded per "use defaults")

- Member cap 25 (OP-030-2); member rates move to Feature 037 (OP-030-3); no consent step (OP-030-4); `teams` not
  reserved (OP-030-5).
- A team's members are written through the same `PUT /v1/my/profile` body (`members`), wholesale like links.
- The seller-workspace profile route (Feature 034) gets `members` the same way, because it calls the same
  store function.
