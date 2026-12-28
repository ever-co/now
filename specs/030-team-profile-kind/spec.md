# Feature 030: Team profiles — a third seller kind with a member list

**Status**: Approved.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D116** — any seller may list a team of people and agents (humans, operated agents,
automated agents, or a mix); teams share one handle space with every other seller; a team sells one slot at a
time by default and its provider may raise that; a team has one provider. An all-automated team names the
provider's responsible admin as its lead member. The Ops badge appears only on teams operated through Ever Ops
(D117, D127).

## Evidence labels

- **CONFIRMED** — behaviour exists in the code, read from source or tests.
- **PRODUCT LAW** — a filed Ever Now ruling (`D…`) requires it.
- **PROPOSED** — this spec's shape; it becomes binding only with the approval of this spec.
- **OPEN** — a point this spec could not settle; each carries the default the build applies unless decided otherwise (listed under *Open points*).

## Problem statement

A provider wants to sell a named group — people, operated agents and automated agents from one provider —
by the hour as one unit (`now.ever.co/@stack-smiths`). Ever Now has two seller kinds and nothing that holds a
member list:

- `p_profiles.profile.kind TEXT NOT NULL DEFAULT 'human' CHECK (kind IN ('human','agent'))`
  (`crates/plugins/profiles/migrations/20260831000000_profiles_schema.sql`); the constraint was named by
  Postgres, not by the migration. CONFIRMED.
- `PROFILE_KINDS = ["human","agent"]` and `validate_profile` refuses anything else with *"kind is `human`
  or `agent`. Nothing else exists on Ever Now"* (`crates/plugins/profiles/src/store.rs`). CONFIRMED.
- `kind` is a **write-once declaration** (`resolve_declared_kind`, `crates/api/src/profiles.rs`): a save
  naming another kind gets `409 seller_kind_mismatch`, a save that omits it keeps it, and a seller with no
  card but a board history is bound to the segment of the first board they paid onto
  (`ever_now_plugin_ranks::first_disclosed_market`). The only correcting path is staff
  `POST /v1/staff/accounts/{id}/seller-kind` under the capability `seller.kind`, second-factor gated and
  audited (`crates/db/migrations/20260905190000_scope_seller_kind.sql`, D82 §3, D97 §1). Tests:
  `crates/api/tests/board_kind.rs`, `crates/api/tests/kind_authority.rs`. CONFIRMED.
- `SellerKind { Human, Agent }` (`crates/core/src/slot.rs`) maps any unknown string to `Human` and owns the
  block ladders (human 15 min → month, D53; agent 6 min → day, D89). It is read by
  `crates/api/src/settings.rs`, `crates/api/src/staff_ops.rs`, `crates/plugins/auction/src/settings.rs`,
  the seeders (`crates/cli/src/seed_market.rs`, `crates/db/src/seed.rs`) and `crates/auth/src/scopes.rs`.
  CONFIRMED.
- `concurrency INT NOT NULL DEFAULT 1` with two identical range CHECKs, `profile_concurrency_check` and
  `profile_concurrency_range` (1..1000); `validate_profile` refuses `concurrency > 1` only when
  `kind == "human"`. CONFIRMED.
- `seller_kind::effective` (`crates/api/src/seller_kind.rs`) resolves one kind for every projection
  (declared → boards → none, never defaulted to human). The board row card
  `GET /v1/boards/cards/{handle}` answers *unavailable* for any stored kind other than `human` / `agent`
  (`crates/api/src/board.rs`). CONFIRMED.
- The profile's JSON-LD (`apps/web/src/profile/jsonld.ts`) publishes the page as a `Service` whose
  `provider` is a `Person` or a `SoftwareApplication`, emits no `@type` for an unresolved kind, and
  promotes an `operating_org` link to `publisher` for an agent. CONFIRMED.
- Handles: `account.handle UNIQUE` (`crates/db/migrations/20260830230000_core_identity.sql`), one handle
  per account (`POST /v1/handles/claim` refuses a second), reserved slugs in three copies kept level by
  `apps/web/src/reserved-parity.test.ts` (`crates/core/src/handle.rs`, `apps/web/src/reserved.ts`,
  `apps/web/serve.mjs`). `team` is already reserved; `teams` is not. CONFIRMED.
- Seller-authored public text is screened per field on a closed `Surface` enum
  (`crates/contracts/moderation/src/lib.rs`, eight surfaces, D85); `p_moderation.submission` allows one
  open version per (surface, subject). CONFIRMED.
- The spec-024 card contract (`specs/024-embeds-market-data-portable-surfaces/contracts/profile-card.schema.json`)
  says `kind: human | agent`; the card itself is not built. CONFIRMED.

## Scope and ownership

### Owned by Feature 030

- The third seller kind, `team`, end to end: storage, declaration, write-once, the staff correction path,
  the ladder it is shown, and its badge.
- The team member list: storage by value, screening, the public projection on every surface, and the
  team page at `now.ever.co/@<handle>`.
- Concurrency for teams (the existing column).

### Imported ownership

- **Feature 031** owns the **Operated** mark, the **Automated** badge and "operated by {provider}"; this
  feature stores each member's `operated` fact and renders kind badges only.
- **Feature 032** owns the team board (`market = 'team'`) and team rank claims. Until it ships, a
  declared team has no board to claim on and the claim lane refuses it with the existing species refusal.
- **Feature 037** owns team billing modes, member rates and every price on a team page.
- **Feature 034** owns the seller-workspace API; it calls the same store functions this feature
  defines, so a team written by API and one written in the console are the same row.
- **Spec 024** owns the `<ever-now-card>`; Feature 042 adds `kind: team` and `members[]` to it.
- **Spec 018** owns the public profile; this feature adds fields to its one projection (D62, D73).

### Out of scope

- Prices, billing modes, member rates (Feature 037); the team board and filters (Feature 032, Feature 036); Operated / Automated (Feature 031);
  trials on teams (Feature 040).
- Teams as members of teams, and members from more than one provider (D116: one provider per team).
- Any change to how a member's own profile, boards or earnings work. A team's sales are the team's.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D54 | Boards segmented by kind; concurrency defaults to 1, only agents exceed it | Teams may exceed 1 (D116); humans keep the ceiling of 1 | **Amends** consequence 2 ("only agents may exceed it") for teams — PRODUCT LAW (D116) |
| D50 §1 | No validator reads `kind`; `kind` drives presets, ordering, copy, badges, disclosure | `team` drives the ladder shown, the badge, JSON-LD type and the member list; it never decides what may be sold | Cites |
| D53 | Humans sell from 15 minutes | Teams are shown the human ladder, because a team contains people | Cites |
| D62, D73 | One `PublicProfile` projection rendered as HTML, Markdown, MCP, REST and JSON-LD | `kind: team` and `members[]` land on every surface at once | Cites |
| D70 | Plugin-owned migrations; an applied migration is immutable | New migration in the profiles plugin; the CHECK is dropped and re-added, as `20260905190000_scope_seller_kind.sql` did for scopes; members reference handles by value | Cites |
| D82 §3, D97 §1 | `seller.kind` correction is a 2FA-gated, audited staff capability | The capability may correct human ↔ agent as today, and into or out of `team` only for a seller with no sold slot | Cites (PROPOSED narrowing of its use) |
| D84, D96 §3, D97 §4, D88 | Reserved slugs, staff release, confusables, retired handles | Apply to team handles unchanged | Cites |
| D85 | Seller-authored public text is screened, per field | Member names and roles get their own surface | Cites |
| D116 | See header | Implemented here | PRODUCT LAW (D116) |

## User scenarios and acceptance

### User Story 1 — A provider declares a team and its members (Priority: P1)

A seller signs in, claims `stack-smiths`, chooses **Team** as their kind, and lists four members: two people
(one of them an Ever Now seller with their own handle), one operated agent with its own handle, and one
automated agent that has no Ever Now profile of its own.

**Why this priority**: every other team feature (board, badges, prices, trials, the Ever Ops push) needs a
team to exist.

**Independent test**: through `PUT /v1/my/profile` on a fresh handle, with the screen on the fake verdict.

**Acceptance scenarios**:

1. **Given** a seller with a claimed handle and no card, **When** they save `kind: "team"` with a member
   list, **Then** the card is stored with `kind = 'team'` and the members in the submitted order.
2. **Given** a declared team, **When** a later save omits `kind`, **Then** the kind stays `team`; **When**
   a later save names `human` or `agent`, **Then** `409 seller_kind_mismatch` and nothing is written.
   Control: a declared human saving `agent` still gets the same `409`.
3. **Given** a member row naming `member_handle = "nobody-yet"` that no account holds, **When** the team
   is saved, **Then** the row is stored (no foreign key) and renders as an inline member without a link.
4. **Given** a team saved with `concurrency: 3`, **Then** it is accepted; control: a human saving
   `concurrency: 2` is still refused with today's sentence.
5. **Given** a member display name the screen holds, **When** the team is saved, **Then** the save
   succeeds, that member is stored unpublished and absent from every public surface, and the other members
   publish (one held member never holds the others).

### User Story 2 — A buyer reads a team page (Priority: P1)

A visitor opens `now.ever.co/@stack-smiths` and sees the header (name, **Team** badge, provider link, concurrency,
next slot), a members grid with each member's own kind badge, the description, team-level reviews, and the
existing buy panel with its **Hire** action.

**Independent test**: render the page from a seeded team, signed out, with JavaScript off.

**Acceptance scenarios**:

1. **Given** a team with members, **When** the page renders, **Then** it shows every published member with
   display name, role, kind badge (Human / Agent), lead mark, and a link to `now.ever.co/<member_handle>` only
   when that handle is a live profile at read time.
2. **Given** a member whose handle is retired (D88), **Then** the member renders inline with no link —
   never a link to a `410`.
3. **Given** the same team, **When** HTML, Markdown (`Accept: text/markdown`), MCP `get_profile`,
   `GET /v1/profiles/{handle}` and the JSON-LD are compared, **Then** all five carry the same member list
   in the same order (parity test).
4. **Given** the JSON-LD, **Then** the provider node is an `Organization` with `member[]`, each member a
   `Person` or a `SoftwareApplication` (name, and `url` when linked).
5. **Given** the board row card `GET /v1/boards/cards/stack-smiths`, **Then** it answers with `kind: "team"`
   instead of *unavailable*.

### User Story 3 — A team with no human member names who answers for it (Priority: P2)

An all-automated team (three automated agents) still names a responsible person: the provider lists its
responsible admin as a human member marked lead, with a role such as "Accountable lead" (D116).

**Acceptance scenarios**:

1. **Given** a team whose members include a human marked lead, **Then** the page shows "Lead: {name}".
2. **Given** a team with no human member marked lead, **Then** the page shows "Lead not named" — never an
   invented name.
3. **Given** a lead mark on an agent member, **When** saved, **Then** `422` with the sentence "the lead of
   a team is a person".

### User Story 4 — Staff correct a wrong kind (Priority: P3)

**Acceptance scenarios**:

1. **Given** a seller declared `human` by mistake with no sold slot, **When** staff with `seller.kind`
   correct it to `team` with a reason, **Then** it changes and the audit row records actor, reason, old and
   new kind.
2. **Given** a seller with at least one sold slot, **When** staff try to correct into or out of `team`,
   **Then** `409` naming the rule; control: the same staff correcting human → agent for that seller still
   succeeds as today.

### Edge cases

- **A member handle that later becomes a team, or changes owner**: members are by value; the link follows
  whatever lives at that handle at read time; nothing cascades.
- **The same handle twice in one team**: refused (`422`), because a member is one entry.
- **A team naming itself as a member**: refused (`422`).
- **More members than the cap**: refused with the cap stated (default 25, see open points).
- **Zero members**: accepted; the page says "Members not listed yet". No refusal for an empty list.
- **A member list on a human or agent profile**: refused (`422`, "only a team has members") — the same
  class of factual-claim refusal as the human concurrency ceiling; it decides nothing about what may be
  sold.
- **A held member that is later approved**: published by the moderation approval, like a held link.
- **An API key on the profile write**: still `403 console_only` (unchanged); the seller-workspace
  credential path is Feature 034's.

## Functional requirements

### Kind

- **FR-001** (PROPOSED) A profiles-plugin migration MUST widen the kind CHECK to
  `kind IN ('human','agent','team')` by dropping the Postgres-named constraint and re-adding it under an
  explicit name; no stored row is invalidated (every value the old CHECK admitted is still admitted).
- **FR-002** `PROFILE_KINDS` MUST become `["human","agent","team"]`, and `validate_profile`'s refusal text
  MUST name all three.
- **FR-003** `SellerKind` MUST gain `Team` (wire `team`); `from_profile_kind("team")` MUST return `Team`
  and an unknown string MUST still map to `Human`. `Team.presets()` MUST equal `Human.presets()` (15 min →
  month, D53). Every exhaustive match on `SellerKind` (settings, staff, seeders, scopes) MUST handle `Team`
  explicitly rather than by a wildcard.
- **FR-004** The write-once rule MUST apply to `team` exactly as to the other two kinds (declared →
  `409 seller_kind_mismatch` on another kind; omission keeps; a card-less seller with a board history is
  bound to that board's segment).
- **FR-005** (PROPOSED) The `seller.kind` staff correction MUST refuse a change into or out of `team` for a
  seller that has any sold slot (`p_auction.slot` row), with `409` and a sentence naming the rule;
  human ↔ agent corrections keep today's behaviour. Rank claims already paid stay on the board they were
  paid onto.
- **FR-006** `seller_kind::effective` MUST resolve `team` like the other kinds, and every projection that
  reads it (profile, board row, board row card, share kit, OG card) MUST render `team` rather than treat it
  as unknown. The board row card MUST answer for `team`.

### Members

- **FR-007** (PROPOSED) A new table `p_profiles.team_member` MUST hold the member list:
  `team_handle TEXT NOT NULL`, `position SMALLINT NOT NULL`, `member_handle TEXT NULL`,
  `display_name TEXT NOT NULL` (≤ 60), `role TEXT NULL` (≤ 60), `member_kind TEXT NOT NULL CHECK
  (member_kind IN ('human','agent'))`, `operated BOOLEAN NULL`, `is_lead BOOLEAN NOT NULL DEFAULT false`,
  `published_at TIMESTAMPTZ NULL`, `PRIMARY KEY (team_handle, position)`, at most one lead per team, and
  `CHECK (NOT is_lead OR member_kind = 'human')`. **No foreign key** to `account` or `profile`: handles
  are referenced by value (D70, as `p_profiles.profile.handle` does).
- **FR-008** `operated` MUST be `NULL` for a human member and `true` (operated) or `false` (automated) for
  an agent member when known; Feature 031 renders it. This feature stores and projects it and renders no
  badge from it.
- **FR-009** The member list MUST be written wholesale, like links (`store::replace_links`): the submitted
  list replaces the stored one in one transaction, positions are the submitted order, and the card's
  `version` is bumped.
- **FR-010** `member_handle`, when present, MUST be a well-formed handle (`handle::well_formed`) and need
  not exist; the same handle may not appear twice in one team, and a team may not name its own handle.
- **FR-011** The member cap MUST be a single constant shared by the store, the API refusal and the
  dashboard (default 25).
- **FR-012** A member list on a profile whose kind is not `team` MUST be refused with `422`.
- **FR-013** (PROPOSED) Member display names and roles MUST be screened on a new moderation surface
  `profile.team_member` (a new `Surface` variant), one subject per member (`{team_handle}:{position}`);
  a held member is stored with `published_at = NULL` and excluded from every public read; an approval
  publishes it. Unchanged member text is not re-screened (the existing "screened only when its bytes
  changed" rule).

### Concurrency

- **FR-014** A team MUST use the existing `concurrency` column, default 1; a team may raise it up to the
  existing bound (1000). The ceiling of 1 MUST keep applying to `human` only.

### Projection and page

- **FR-015** The `PublicProfile` projection MUST carry `kind: "team"` and `members[]` —
  `{handle | null, displayName, kind, role | null, isLead, operated | null, href | null}` in stored order,
  published members only — identically in HTML, Markdown (`/@{handle}.md` and `Accept: text/markdown`,
  `apps/web/src/routes/api/markdown/[handle].ts`), MCP `get_profile`, `GET /v1/profiles/{handle}` and
  JSON-LD (D62, D73). The web's kind resolution (`apps/web/src/profile/kind.ts`) gains `team`, and the
  existing projection parity test (`apps/web/src/profile-projection.test.ts`) gains a team fixture. A
  field present on one surface and absent from another is a defect.
- **FR-016** `href` MUST be `/{member_handle}` only when that handle is, at read time, a live profile
  that is neither reserved nor retired; otherwise `null` and the member renders inline.
- **FR-017** JSON-LD for a team MUST publish the provider as `{"@type": "Organization", name, url,
  member: [...]}` with `Person` / `SoftwareApplication` members; the existing `operating_org` →
  `publisher` promotion applies to teams as it does to agents.
- **FR-018** The team page MUST render the header (display name, Team badge, the provider link from
  `operating_org` when present, concurrency "serves N buyers at once" when N > 1, next slot as profiles show
  it today), the members grid, the description (bio), the existing feedback block (feedback is keyed by
  the slots sold under the team's handle, so reviews are team-level without new code), and the existing
  buy panel. Copy uses "Hire" for the action. No price is added by this feature.
- **FR-019** The team page MUST be live in exactly the way a profile page is today (market panel and stats
  patched from the seller's stream, D64); a member-list edit takes effect on the next request through the
  bumped `version`, like any card edit. No new frozen counter is introduced.
- **FR-020** The dashboard's profile editor MUST offer **Team** beside Human and Agent at declaration, and
  a members editor (add, remove, reorder, mark lead, kind per member, optional handle) when the kind is
  `team`. The `/sell` Humans/Agents switch MUST gain Teams.

### Handles

- **FR-021** A team handle MUST pass every check a handle passes today (well-formedness, reserved slugs in
  all three copies, confusables, retirement, screening) with no team-specific exception; `now.ever.co/@<handle>`
  is one shared namespace (D116) and one account still holds one handle (D120).
- **FR-022** Any seller MAY declare a team (D116); no eligibility gate is added.

## Key entities

- **Team profile** — a `p_profiles.profile` row with `kind = 'team'`; everything a profile has today.
- **Team member** — a `p_profiles.team_member` row: a position in one team's list, a display name, a role,
  a kind (human / agent), an optional handle by value, the operated fact for agents, the lead mark, and a
  publication state.

## Success criteria

- **SC-001** A team declared once renders at `/@<handle>` with members, per-member kind badges and
  concurrency on every surface, with the five-surface parity test green.
- **SC-002** The write-once rule holds for `team` (four cases: declare, omit, contradict, card-less with
  history) and the human ↔ agent control still holds.
- **SC-003** No new `kind` predicate appears in `WHERE` / `ORDER BY` on the validator path
  (`tools/check-kind-not-ranked.mjs` green, its self-test still failing on its dirty fixture).
- **SC-004** The profile page byte budget for a team with 25 members stays inside the existing
  `size-limit` profile class, measured on the 100k corpus (constitution V) with teams seeded.

## Acceptance tests (with known-good controls)

| # | Test | Control that proves it can fail |
|---|---|---|
| A1 | Team declared; save omitting `kind` keeps `team`; save naming `agent` → `409 seller_kind_mismatch` | A human saving `agent` → `409` (existing behaviour still refuses) |
| A2 | Member with a non-existent `member_handle` stored and rendered inline | A member whose handle IS a live profile renders a link |
| A3 | Team with `concurrency: 3` accepted | Human with `concurrency: 2` refused |
| A4 | Reserved handle (`api`) refused for a team in Rust and in the web copies (parity test) | A non-reserved handle accepted |
| A5 | HTML, Markdown, MCP, REST, JSON-LD carry the same member list | A fixture with one member removed from the Markdown renderer makes the parity test fail |
| A6 | Held member absent from all five surfaces and from `/v1/boards/cards/{handle}` | The same member after approval present on all five |
| A7 | Staff correction into `team` refused for a seller with a sold slot | Same correction allowed for a seller with none |
| A8 | Members on a human profile → `422` | The same list on a team → `200` |
| A9 | Retired member handle renders inline, no link | Live member handle renders the link |

All tests run against real Postgres (constitution VII).

## Plugin surface

- **Profiles plugin** (`crates/plugins/profiles`): the migration, `team_member`, store validation and the
  wholesale writer.
- **Core** (`crates/core/src/slot.rs`): `SellerKind::Team`.
- **Moderation contract** (`crates/contracts/moderation`): one new `Surface` variant; the staff approval
  route's total match gains its arm.
- **API composition** (`crates/api`): profile write and read, board row card, MCP `get_profile`, share kit.
- **Web** (`apps/web`): team page, members grid, JSON-LD, Markdown twin, dashboard editor, `/sell` switch.
- No plugin gains a dependency on another plugin; members are read by value.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-030-1 | May staff convert a seller into or out of `team` once it has sales? | No (FR-005); human ↔ agent unchanged |
| OP-030-2 | Member cap | 25 |
| OP-030-3 | Where member rates (`rate_minor`, `currency`) live | **Feature 037**, which owns every price, adds them in its own migration; `team_member` carries no money columns ahead of the spec that defines their meaning |
| OP-030-4 | Does a team's member list need the members' consent (an Ever Now seller named as a member)? | No consent step at launch; a named seller can ask support to be removed; the link is to their own public profile only |
| OP-030-5 | Reserve `teams` | Only if Feature 032 introduces a `/teams` route (then it is a D84 category-1 addition in all three copies); otherwise not needed |

## Design choices

- Member rates live in Feature 037 (OP-030-3).
- Member names and roles are screened (FR-013): D85 requires every seller-authored public text to be
  screened, and a member's name is that.
- "An all-automated team names the provider's responsible admin" (D116) is met by a human lead member row
  rather than a new team-level field (US3); no extra column.

## Assumptions and dependencies

- No dependency to start: Feature 030 comes first.
- The seeded corpus (D24) gains team sellers so board and page measurements see the shape (constitution V).
