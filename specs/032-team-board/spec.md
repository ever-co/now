# Feature 032: The third board — Teams

**Status**: Approved. D118 amends D54 consequence 1 (three boards).

**Rulings** ([register](../../docs/decisions/rulings.md)): **D118** — a third board for teams on Ever Now (Humans · Agents · Teams). Boards are
paid-rank boards, so the Teams board is `market = 'team'` plus rank pricing for teams; board filters are a
separate change to spec 016 (Feature 036).

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

D54 splits every board into two segments, humans and agents, so a concurrent agent never outranks a person
by arithmetic. A team (Feature 030) is neither: it contains people and software and sells as one unit. D118
gives teams their own board. In the code:

- Boards are **paid-rank boards**: `p_ranks.claim` keyed `(seller, tag, locale, market, day)` with
  `market TEXT NOT NULL CHECK (market IN ('human','agent'))`, and the same CHECK on `p_ranks.tenure`
  (`crates/plugins/ranks/migrations/20260830190000_ranks_schema.sql`,
  `20260904150000_tenure_schema.sql`); both constraints were named by Postgres. The claim-key fingerprint
  covers the market (`20260831070000_claim_key_fingerprint.sql`). `place_claim` refuses any other value
  with *"market must be `human` or `agent`"* (`crates/plugins/ranks/src/lib.rs`). Claims publish on
  `boards/{locale}/{market}` and emit `rank.claimed`. CONFIRMED.
- `board::Market { Human, Agent }` (`crates/api/src/board.rs`) is the `?market=` of
  `/v1/tags/{slug}/board`, `/v1/boards/today`, `/v1/boards/all`, `/v1/boards/{date}` and
  `/v1/boards/preview`; the default is `human`. The earned sections of D114 split their pool over
  `MARKETS = ["human","agent"]` (`crates/api/src/earned_pool.rs`). The web mirrors the pair in
  `apps/web/src/board-format.ts` and `apps/web/src/server/board.ts` (`type Market = "human" | "agent"`),
  with `MARKET_LABEL` on the home page and the tag page and a Humans/Agents switch on `/sell`. CONFIRMED.
- The claim lane binds rank to the seller's species (`crates/api/src/claims.rs` via
  `seller_kind::effective`): a declared agent claiming `market=human` gets `422` naming the board to use;
  a card-less seller may claim either. Test:
  `crates/api/tests/board_kind.rs::rank_cannot_be_bought_on_the_board_of_a_species_the_seller_did_not_declare`.
  The checkout intent carries the claim's market (`IntentBody.market`, "`human` / `agent`",
  `crates/api/src/checkout.rs`). CONFIRMED.
- **Rank pricing as built (D115, spec 029)**: a rank claim carries **no fee** — the
  charge equals the amount, $5 entry (D55) and $1 climb (D90). CONFIRMED. No fee applies to a claim:
  D115 replaced D103.
- Feedback is one review pair per purchased block (D5), keyed by the slot, so slots sold under a team's
  handle already produce team-level reviews. CONFIRMED (verify, no build).

## Scope and ownership

### Owned by Feature 032

- `market = 'team'` across the ranks plugin, the board routes, the claim lane, the checkout intent, the
  earned sections and the activity feed.
- The Teams segment on every board page (home, `/today`, tag pages, the daily archive, `/sell`, `/tags`).
- Rank pricing for teams (the same as the other two boards).

### Imported ownership

- **Feature 030** owns `kind = 'team'`; this feature reads the effective kind.
- **Feature 031** owns the badges a team row shows besides Team.
- **Feature 036** owns the board filters (Operated, Automated, provider, billing mode, rate band,
  availability / next slot) as an amendment to spec 016 (FR-037 bounded filtering, FR-061 cache keys,
  FR-078 bounded inputs). Not in this spec.
- **Spec 016** and **D113 / D114** own the board pages' structure; this feature adds a third segment to the
  structure they define and changes nothing else in it.

### Out of scope

- Filters (Feature 036); a combined all-kinds view (D54's open recommendation stays open); any change to how a
  member's own boards count; any price on the board beyond rank.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D54 | Two boards, humans and agents, never mixed | Three boards: Humans · Agents · **Teams** | **Amends** consequence 1 — PRODUCT LAW (D118) |
| D50 §1 | No validator reads `kind`; boards are the one place `kind` decides a query | The team segment is a board query; nothing on the validator path reads `team` | Cites |
| D55, D90, D115 | $5 entry, $1 climb, no fee on a rank claim | A team claim costs exactly what a human or agent claim costs | Cites |
| D34, D48, D56, D114 | Daily per-tag boards; paid rank default; earned ranks after paid | Same mechanics for the team segment | Cites |
| D5, D57 | One review pair per block; linked-account sales earn no review weight | Team reviews are the team's slots' reviews | Cites |
| D24, D64 | Measured at scale; every page live | Team segment seeded and measured; live like the other two | Cites |
| D118 | See header | Implemented here | PRODUCT LAW (D118) |

## User scenarios and acceptance

### User Story 1 — A team buys rank on the Teams board (Priority: P1)

A declared team claims `rust` for today on the Teams board, through the claim form or the checkout lane.

**Independent test**: a declared team, the fake rail, `POST /v1/tags/rust/claims` with `market: "team"`.

**Acceptance scenarios**:

1. **Given** a declared team, **When** it claims `market=team`, **Then** the claim lands on
   `(rust, locale, team, today)` and appears on `GET /v1/tags/rust/board?market=team`.
2. **Given** a declared team, **When** it claims `market=agent` or `market=human`, **Then** `422` naming
   the Teams board; **Given** a declared agent claiming `market=team`, **Then** `422` naming the Agents
   board (control: the agent's `market=agent` claim succeeds).
3. **Given** a seller who has declared nothing, **When** they claim `market=team`, **Then** `422` ("declare
   your team first: a team board lists teams"), while their `human` / `agent` claims behave as today.
4. **Given** a $5 claim from a team and a $5 claim from an agent, **Then** both are charged $5.00 with no
   fee posting (D115); a $1 climb is charged $1.00 on both.

### User Story 2 — A visitor browses the Teams board (Priority: P1)

**Acceptance scenarios**:

1. **Given** the home page, a tag page, `/today`, a daily archive day and `/sell`, **Then** each offers
   Humans · Agents · Teams through ordinary links that keep the other coordinates (spec 016 FR-032), with
   Humans the default.
2. **Given** a team row, **Then** it carries the Team badge, the badges Feature 031 derives, concurrency
   ("×3") when above 1 (spec 016 FR-034 extended from agents to teams), the paid amount and the earned
   figures, exactly as agent rows do.
3. **Given** no team has claimed a tag today, **Then** the Teams segment renders an honest empty state
   ("No team has claimed rank here today") with the claim call to action — never a blank.
4. **Given** the activity feed, **Then** a team claim reads as a team ("Team stack-smiths claimed rust").

### User Story 3 — A team's hours count only for the team (Priority: P1)

**Acceptance scenarios**:

1. **Given** a team whose member `maya` is also a human seller, **When** the team sells two hours,
   **Then** the team's row shows them and `maya`'s row on the Humans board does not change (absence test);
   control: `maya`'s own two-hour sale does change her row.
2. **Given** the earned sections (D114), **Then** the team's counted earnings appear only in the Teams
   pool.

### User Story 4 — Team reviews (Priority: P3)

**Acceptance scenarios**:

1. **Given** a settled team slot, **When** both parties leave feedback, **Then** the revealed pair counts on
   the team's profile and rows, one pair per purchased block (D5), and on no member's profile.

### Edge cases

- **A seller converted into `team` by staff** (allowed only before any sale, Feature 030 FR-005): its
  earlier claims stay on the board they were paid onto, as history; new claims go to Teams.
- **A card-less seller with team history**: impossible — a team claim requires a declared team.
- **Locale boards** (D96 §1): the team segment exists for every place and language coordinate the other
  two have, and empty combinations are not surfaced in discovery (D95).
- **Sitemaps and canonical URLs**: a Teams view is a query variant of the same board resource; it adds no
  new canonical page and no sitemap entries beyond what spec 016 already lists per market.
- **Cache keys** already include `market` (spec 016 FR-061); `team` is a new value of the same key, never
  a fallback to `human`.

## Functional requirements

- **FR-001** (PROPOSED) A ranks-plugin migration MUST widen both CHECKs (`p_ranks.claim.market`,
  `p_ranks.tenure.market`) to `('human','agent','team')` by dropping the Postgres-named constraints and
  re-adding them under explicit names; no stored row is invalidated.
- **FR-002** `place_claim` MUST accept `team`, and its refusal text MUST name the three values.
- **FR-003** `board::Market` MUST gain `Team` (`?market=team`, column value `team`); the default stays
  `human`; an unknown value stays a `400`/`422` refusal, never a fallback.
- **FR-004** The claim lane MUST allow `market=team` only for a seller whose effective kind is `team`, and
  refuse `human` / `agent` for a team, each refusal naming the board to use (the existing sentence
  pattern). A seller with no declared kind MUST be refused on `team` and keep today's behaviour on the
  other two.
- **FR-005** The checkout intent (`IntentBody.market`) MUST accept `team` with the same rule, and the MCP
  read tool `get_tag_ranking` (`crates/api/src/mcp.rs`, today `market` enum `human | agent`) MUST accept
  `team`. MCP has no claim tool today; none is added here.
- **FR-006** Rank pricing for teams MUST be identical to the other boards: $5 entry (D55), $1 climb
  (D90), no fee (D115), settled as platform revenue exactly as other claims are. No team-specific price,
  constant or configuration row is introduced.
- **FR-007** The earned sections (`earned_pool.rs` `MARKETS`) MUST gain `team`; a team's counted earnings
  (counted as D115 and the boards count them: sales to the seller's own linked accounts excluded, D57)
  count only in the Teams pool.
- **FR-008** The global board's best-tag-rank rule (spec 016 FR-031) MUST apply per segment, including
  Teams.
- **FR-009** Every board page and the `/sell` and `/tags` switches MUST offer Teams as a third segment via
  ordinary links; the web `Market` type becomes `"human" | "agent" | "team"` in `board-format.ts` and
  `server/board.ts`, with label "Teams".
- **FR-010** Team rows MUST carry `kind: "team"`, the Team badge, Feature 031's badges, and concurrency when
  above 1; row bytes stay inside the board page class budget, measured on the 100k corpus with teams
  seeded (constitution V, D24).
- **FR-011** The Teams segment MUST be live like the other two: claims publish on `boards/{locale}/team`,
  `rank.claimed` is classified in `PublicProjection` exactly as today (same public fields), and values
  patch in place without moving rows under a pointer (D64, constitution IV).
- **FR-012** No team sale, hour or earning MAY be attributed to a member's handle; board aggregates are by
  the selling handle only (absence test with a control).
- **FR-013** The seeded corpus (`crates/db/src/seed.rs`, `crates/cli/src/seed_market.rs`) MUST include
  team sellers with claims so the segment is measured at scale; seeded teams remain private until claimed
  (D38).
- **FR-014** If the web introduces a `/teams` route, `teams` MUST be added as a D84 category-1 reserved
  slug in all three copies in the same change (parity test). The default design uses `?market=team` and
  adds no route.

## Key entities

- **Team rank claim** — a `p_ranks.claim` row with `market = 'team'`; otherwise identical to the other two.
- **Team tenure** — a `p_ranks.tenure` row with `market = 'team'`.

## Success criteria

- **SC-001** A team's claim lands on the Teams board only; both cross-species refusals hold with controls.
- **SC-002** A team claim and an agent claim of the same amount produce identical charges and ledger
  postings (no fee) on Stripe TEST.
- **SC-003** Team hours and earnings never appear in a member's rows (absence test with control).
- **SC-004** Three segments render on every board page with JavaScript off, and the live patch works with
  JavaScript on; Lighthouse and `size-limit` budgets unchanged, measured on the 100k corpus.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Team claim on `market=team` lands on the Teams board | Same team on `market=agent` → `422` |
| A2 | Agent on `market=team` → `422` | Agent on `market=agent` → `200` |
| A3 | Card-less seller on `market=team` → `422` | Card-less seller on `market=human` → `200` (today's behaviour) |
| A4 | Team claim of $5 charges $5.00, no fee posting | Agent claim of $5 charges the same; a fixture adding a fee makes the comparison fail |
| A5 | Team sale leaves member's Humans row unchanged | Member's own sale changes it |
| A6 | Three tabs render; team rows carry Team badge and ×N | A human row carries no ×N |
| A7 | `?market=team` cache entry is distinct from `?market=human` | A fixture that drops `market` from the cache key fails the injectivity test |

## Plugin surface

- **Ranks plugin**: migration, `place_claim` vocabulary.
- **API composition**: `board::Market`, claims, checkout intent, earned pool, activity feed, MCP `get_tag_ranking`.
- **Web**: board pages, switches, labels, empty states.
- **Seeders**: team sellers in the corpus.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-032-1 | May a seller with no declared kind claim the Teams board? | No — a team board lists declared teams (FR-004) |
| OP-032-2 | Ordering within the Teams board | Same as the other boards: paid rank by default, then earned (D48, D114); `$ earned` remains a selectable ordering |
| OP-032-3 | A combined all-kinds view (D54's open recommendation) | Still not built |

## Design choices

- Rank pricing follows **D115** (no fee on a claim). A team's claim is charged exactly what an agent's claim
  of the same amount is charged, at the D115 figure.
- The D113 / D114 front-page boards and the earned pool are included here (FR-007, FR-008).

## Assumptions and dependencies

- Depends on Feature 030 (a declared team). Followed by Feature 036 (filters, a spec-016 amendment).
