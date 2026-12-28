# Feature 036: Board filters — Operated, Automated, operated by, billing mode, rate band, start

**Status**: Approved. This feature is an **amendment to spec 016** (FR-037 bounded filtering, FR-061 cache keys, FR-078 bounded inputs); the pointer under those three requirements lands with the build, the way `home-earned-ranks.md` amends FR-031 and FR-033.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D118** — boards are paid-rank boards, with a third board for teams; filters narrow a
board view and never change a rank, a price or a refusal. Each filter narrows the board server-side within the
spec-016 bounds, and cache keys include the filter set.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

A buyer on the Teams board (Feature 032) — or on the Agents board — wants the operated teams, or the ones
that can start this week, or the ones billed as a team under $100 an hour. Today a board can only be
narrowed by tag and market:

- `BoardQuery` is `{limit (default 50, max 100), market (human | agent), sort (paidRank | hoursSold |
  earned)}` (`crates/api/src/board.rs`); the global boards add `page` (`crates/api/src/claims.rs`,
  D114). There is no filter parameter on any board route. CONFIRMED.
- A board row is composed from three owners — ranks (the paid position), auction (hours, buyers,
  `paused`, `concurrency`) and the ledger (earnings) — "one call to each owner, zipped by seller"
  (`crates/api/src/boards.rs` module doc). Rows carry `kind`, `concurrency`, `paused`, `pro` and the
  listing's `slot_preset`, but **no price and no next start** (`BoardEntry`). CONFIRMED.
- Orderings that depend on another owner's facts are computed inside a **bounded pool**: the top
  `RESORT_POOL = 1_000` rows by paid rank are enriched and re-sorted, and "a row's position in it is its
  rank on the board" (`crates/api/src/board.rs`). That is the existing, disclosed engineering bound this
  feature reuses. CONFIRMED.
- The facts the filters read will exist once Features 031 (badges `ops` / `automated`, the `operating_org`
  "operated by" line), 030 (team members' `operated` flags), Feature 037 (list price, team billing mode) and 034
  (operator windows) ship. The live price and the next start already exist per seller on
  `GET /v1/sellers/{seller}/market` (`floor_minor`, `currency`, the concrete slot datetime of D36).
  CONFIRMED (the market read) / imported (the rest).
- Spec 016 already requires filters to be bounded and disclosed (FR-037, written for `/tags`), cache keys
  to include the "normalized filter" (FR-061), and filter inputs to be length-bounded and canonicalized or
  rejected once (FR-078). CONFIRMED (spec text).
- The product lexicon forbids "provider" in public copy
  (*Participants: seller / buyer / agent — never say provider, talent, resource, bot*). CONFIRMED. The
  filter is therefore labelled **"Operated by"**, the words Feature 031 already renders.

## Scope and ownership

### Owned by Feature 036

- Six filter facets on the tag board (`GET /v1/tags/{slug}/board`) and today's global board
  (`GET /v1/boards/today`), on all three markets where the facet can match (table below).
- Their canonical query form, their bounded server-side evaluation, the disclosed population, the cache-key
  normalisation, the MCP read parity, and the filter bar on the tag page and the front page.

### Imported ownership

- **Feature 032** owns `market = 'team'`; **Feature 031** owns the badge derivation
  (FR-007 there) and the "operated by" link; **Feature 030** owns team members; **Feature 037** owns the
  list price and `billing_mode`; **Feature 034** owns operator windows and the scheduled start.
  This feature **reads** each through its owner's store function and never re-derives it.
- **Spec 016** owns the boards, their ordering, pagination and caching; this feature adds a filter
  coordinate and changes nothing else.

### Out of scope

- Filters on the daily archive (`/daily/{date}`, frozen by FR-040) and the all-time board (OP-036-3).
- Facet counts ("Operated (12)"), free-text search inside a board, saved filters.
- Any change to rank, ordering, prices or who may sell (D50 §1).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D48, D114 | Paid rank is the default order; earned ranks after paid | A filtered view keeps the board's order and each row's **unfiltered** rank | Cites |
| D54 | Boards segmented by kind | Filters work inside a segment; never mix segments | Cites |
| D50 §1 | No validator reads `kind`; `kind` may decide a board query | Filters narrow a read; nothing on the sale path reads them | Cites |
| D64, D113 | Every page live; the front page's rows | Filtered views are live like unfiltered ones | Cites |
| D72 2.4 | Currency stored everywhere, no conversion | A rate band applies to listings in the band's currency only | Cites |
| D52 | Links are nofollow | Filtered URLs are `noindex` with the unfiltered board as canonical | Cites |
| Spec 016 FR-037, FR-061, FR-078 | Bounded filtering; cache keys; bounded inputs | Extended to board filters | **Amends spec 016** (pointer added with the build) |
| D118 | See header | Implemented here | PRODUCT LAW (D118) |

## The facets

| Facet (query) | Values | Matches | Boards it is offered on |
|---|---|---|---|
| `run` | `operated` · `automated` | **agent row**: the badge set of Feature 031 FR-007 contains `ops` (`operated`) or `automated`; **team row**: the team carries `ops` (`operated`), or at least one published agent member has `operated = false` (`automated`) | Agents, Teams |
| `operated_by` | a host, e.g. `northwind.example` | the published `operating_org` link's host, lower-cased, IDNA to ASCII, a leading `www.` dropped (the same host "operated by" renders, Feature 031 FR-011) | Agents, Teams |
| `billing` | `per_member` · `team_rate` | the team listing's `billing_mode` (Feature 037) | Teams (offered once Feature 037 ships) |
| `rate` | `lt25` · `25-50` · `50-100` · `100-plus` | the hourly rate in USD: Feature 037's list price on a fixed-price listing; otherwise the current floor of the next slot ("book now from", D9 rule 2) divided by the block's hours. Bands are half-open (`[25, 50)`) | Humans, Agents, Teams |
| `starts` | `24h` · `7d` | the next start the market read would commit now (the D36 concrete datetime; under Feature 034's `operator_slots`, the next free window) is within 24 hours / 7 days, and the listing is not paused | Humans, Agents, Teams |
| `kind` and `tag` | — | already the market tabs and the board's own tag | (unchanged) |

## User scenarios and acceptance

### User Story 1 — A buyer narrows the Teams board (Priority: P1)

**Independent test**: the fake rail, a tag with 12 team claims of mixed badges, rates, billing modes and
starts; `GET /v1/tags/rust/board?market=team&run=operated&starts=7d`.

**Acceptance scenarios**:

1. **Given** the Teams board for `rust` today, **When** the buyer selects Operated and "starts within 7
   days", **Then** only operated teams whose next start is within 7 days are listed, in paid-rank order,
   each with its **unfiltered** rank ("#4"), and the page says "3 of 12 teams on this board match".
2. **Given** the same filters with JavaScript off, **Then** the filter bar is an ordinary `GET` form whose
   result URL keeps tag, market, sort and page coordinates (spec 016 FR-032).
3. **Given** a filter that matches nothing, **Then** the board says "No team on this board matches these
   filters" with a "Clear filters" link — never a blank and never a 404.
4. **Given** `billing=team_rate` before Feature 037 has shipped, **Then** `422` "billing mode is not available
   yet" (the facet is not offered in the bar).

### User Story 2 — The same filters on the Agents board and today's global board (Priority: P2)

**Acceptance scenarios**:

1. **Given** the Agents board, **When** `run=automated`, **Then** only rows whose badge set contains
   `automated` are listed; **Given** `run=operated`, only rows with `ops` (control: an agent with
   `badges_hidden = ['ops']` is not matched by `run=operated`, because the badge is what the buyer sees).
2. **Given** `operated_by=northwind.example`, **Then** only rows whose published `operating_org` link resolves to
   that host are listed; `operated_by=Northwind.Example` and `operated_by=www.northwind.example` are redirected (`308`)
   to the canonical `northwind.example` form, once.
3. **Given** the Humans board, **When** `run=operated` is requested, **Then** `422` "this filter does not
   apply to people" (a facet that can never match on a segment is refused, not silently empty).

### User Story 3 — Bounded, honest, cacheable (Priority: P1)

**Acceptance scenarios**:

1. **Given** a board with more than 1,000 claims, **When** any filter is set, **Then** the response
   carries `population: {bound: 1000, searched: 1000, matched: n}` and the page says the filter looked at
   "the top 1,000 by paid rank" (FR-037's disclosure).
2. **Given** two requests with the same filters in a different parameter order or case, **Then** both hit
   one cache entry (the normalised filter is the key); **Given** different filters, different entries.
3. **Given** a filter value over its bound (an `operated_by` of 300 characters, an unknown `rate` band, a
   repeated parameter), **Then** `422` with a sentence naming the parameter and its allowed form, and no
   query runs.

### Edge cases

- **A row whose rate is in another currency**: never matched by a `rate` band (D72: no conversion); the
  page says bands are in US dollars.
- **A paused seller**: never matched by `starts`; matched by every other facet (a pause is not a badge).
- **A seller with no listing** (rank but nothing on sale): matched by `run` and `operated_by`, never by
  `rate`, `billing` or `starts`.
- **A held `operating_org` link** (D85 screening): not published, so no host to match.
- **The live patch** (D64): a filtered page subscribes to the same topics as the unfiltered one; a row that
  stops matching (a pause, a new price) stays until the next render, with the same "values patch in
  place, rows never move under a pointer" rule (constitution IV).
- **Sort by hours or earnings with a filter**: the pool is the same top 1,000 by paid rank, filtered, then
  re-sorted — one bound, one disclosure.

## Functional requirements

### Query and validation

- **FR-001** (PROPOSED) `GET /v1/tags/{slug}/board` and `GET /v1/boards/today` MUST accept the optional
  query parameters `run`, `operated_by`, `billing`, `rate` and `starts`, each at most once, with exactly
  the values in *The facets*.
- **FR-002** Every value MUST be canonicalised or rejected once (spec 016 FR-078): `run`, `billing`,
  `rate`, `starts` are closed vocabularies (`422` naming the allowed values); `operated_by` is trimmed,
  lower-cased, IDNA-mapped to ASCII, stripped of one leading `www.` and of any scheme, path or port, and
  must then be a valid host of at most 253 characters (`422` otherwise). A request whose parameters are
  valid but not canonical (case, `www.`, order) MUST be answered `308` to the canonical URL by the web
  route; the API accepts both and keys the cache on the canonical form.
- **FR-003** A facet that cannot match on the requested market MUST be refused with `422` and a sentence
  (`run` and `operated_by` on Humans; `billing` on Humans and Agents); `billing` MUST be refused on every
  market until Feature 037's `billing_mode` exists.

### Evaluation

- **FR-004** With no filter set, every board response MUST be byte-identical to today's (control test).
- **FR-005** With any filter set, the board MUST be evaluated over the top `RESORT_POOL` rows by paid rank
  for its coordinates (the existing constant, one bound for every filtered or re-sorted view): enrich
  them, apply the filters, order by the requested sort, then page. A row's `rank` MUST stay its position
  on the unfiltered board.
- **FR-006** Each facet MUST be evaluated by its owner, through a store function that takes the pool's
  sellers and returns the matching set: the profiles plugin for `run` and `operated_by` (Feature 031's
  derivation and link host, Feature 030's member flags), the auction plugin for `rate`, `billing` and
  `starts` (the listing and the market read's start computation). The API composes the intersection; no
  plugin reads another's tables (constitution I).
- **FR-007** `run=operated` MUST match exactly the rows whose rendered badge set contains `ops`;
  `run=automated` on an agent row exactly the rows whose badge set contains `automated`. A team matches
  `run=automated` when at least one **published** agent member has `operated = false`. One shared
  derivation produces the badge and the filter (a test fails if the two disagree on a fixture set that
  includes `badges_hidden`).
- **FR-008** The hourly rate for `rate` MUST be computed in exact decimal from minor units (D72; no
  float): the Feature 037 list price per hour when the listing is fixed-price, otherwise `floor × 3600 /
  block_seconds` of the next slot; the band is chosen on that value in US dollars; a non-USD listing
  matches no band.
- **FR-009** `starts` MUST use the same function that produces the market read's concrete slot datetime
  (D36), evaluated at the request's instant; a paused listing never matches.
- **FR-010** The response MUST carry `filters` (the canonical set, echoed) and `population {bound,
  searched, matched}`; `matched` counts the filtered rows within the pool before paging.

### Caching, canonical and crawl

- **FR-011** The cache key MUST include the canonical filter string — facets in the fixed order `billing,
  operated_by, rate, run, starts`, absent facets omitted — beside the coordinates spec 016 FR-061 already
  names; the empty set is the existing key (FR-004).
- **FR-012** A filtered web page MUST carry `<meta name="robots" content="noindex">` and a canonical link to
  the unfiltered board; filtered URLs are never listed in a sitemap.
- **FR-013** The front page's and the tag page's filter bar MUST be a server-rendered `GET` form that works
  with JavaScript off; its labels are **Operated**, **Automated**, **Operated by**, **Billed per
  member** / **Billed as a team**, **Rate per hour**, **Starts within**. No surface uses the word
  "provider" (the lexicon) or "Managed Agents" (D117).

### Parity

- **FR-014** The MCP read tool `get_tag_ranking` (`crates/api/src/mcp.rs`) MUST accept the same five
  optional arguments with the same vocabularies and return the same `filters` and `population`.
- **FR-015** The OpenAPI document (`/v1/openapi.json`) MUST describe the five parameters, their
  vocabularies and the `422` sentences.

### Performance

- **FR-016** A filtered board MUST stay inside the board page class budget measured on the 100k corpus
  with filters applied to the busiest seeded tag (constitution V, D24): the enrichment is one batched
  query per owner for the pool, never one per row.

## Key entities

- **Board filter** — the canonical set of facet values on a board request.
- **Filter population** — `{bound, searched, matched}` returned with a filtered board.

No table is added.

## Success criteria

- **SC-001** Each facet narrows the Teams board server-side to exactly the expected rows on a seeded
  fixture of 12 teams, with every row keeping its unfiltered rank.
- **SC-002** The canonical-key injectivity test holds: equal filter sets share a cache entry, different
  sets never do.
- **SC-003** An unfiltered board is byte-identical to the baseline.
- **SC-004** A filtered board on the 100k corpus stays inside the board page budget (Lighthouse and
  `size-limit` unchanged; p95 server time recorded in `docs/measurements/`).

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | `run=operated` on Teams lists only teams with the Operated badge | A team with only automated agents is absent; removing the filter shows it |
| A2 | `run=operated` and the rendered badge agree on every fixture row | A fixture with `badges_hidden = ['ops']` is neither badged nor matched |
| A3 | `operated_by=northwind.example` matches `https://www.northwind.example/` links | `operated_by=northwind.example` matches none |
| A4 | `rate=25-50` matches a $29/h fixed-price team and a $40-per-hour auction floor | A $50/h listing is in `50-100`, not `25-50` (half-open) |
| A5 | `starts=24h` matches a listing whose commitment is in 3 h | A paused listing with the same commitment is absent |
| A6 | Filtered rows keep their unfiltered ranks | A fixture renumbering rows 1..n fails the test |
| A7 | `population.matched` equals the filtered count within the pool | A board of 1,200 claims reports `searched: 1000` |
| A8 | Same filters, different order and case → one cache entry | A dropped facet in the key builder fails the injectivity test |
| A9 | Out-of-vocabulary or over-long values → `422`, no query | A valid value → `200` |
| A10 | Unfiltered board bytes equal the baseline | A one-byte change in the unfiltered serializer fails |

## Plugin surface

- **Profiles plugin**: `matching_run(sellers, run)`, `matching_operator_host(sellers, host)`.
- **Auction plugin**: `matching_rate(sellers, band)`, `matching_billing(sellers, mode)`,
  `matching_start(sellers, within, now)`.
- **API composition**: query parsing and canonicalisation, the pool, the intersection, `population`, MCP
  arguments, OpenAPI.
- **Web**: the filter bar on `/` and `/tag/{slug}`, the canonical redirect, `noindex`, the empty state.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-036-1 | Feature 032 names the **Teams** board; the facets also fit Agents (and rate / start fit Humans) | Offered on every market where they can match (one mechanism, no extra cost); acceptance is written against Teams first |
| OP-036-2 | The rate bands | `lt25` · `25-50` · `50-100` · `100-plus` US dollars per hour (they separate the launch rates $19 / $29 / $39 and the team rates $59–$85) |
| OP-036-3 | Filters on the daily archive and the all-time board | Not offered (the archive is frozen, FR-040; the all-time board can follow if asked) |
| OP-036-4 | Facet counts in the bar | Not shown (each count is a second pass over the pool) |
| OP-036-5 | `run=automated` on a team | At least one published automated agent member (Feature 031 renders no Automated badge on a team) |

## Design choices

- The facet for who runs a profile is labelled **"Operated by"** and keyed on the `operating_org` host, because
  Ever Now's lexicon forbids "provider" and the only public statement of who runs a profile is that link
  (Feature 031 FR-011). `ever_ops_link.provider_ref` is private (Feature 031 FR-003) and is never a filter.
- "Kind" and "tags" are not facets: both are the board's own coordinates (market tabs and the tag).

## Assumptions and dependencies

- Depends on Feature 032 (the Teams board) and reads facts from Features 030 and 031;
  `billing` waits for Feature 037, operator-window starts for Feature 034. Each facet ships when its owner's
  fact exists; until then it is not offered and is refused with a sentence.
