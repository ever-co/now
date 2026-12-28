# Research: Public Marketplace Discovery

## Method and evidence boundary

This research reconciles the repository with current decisions and product documents. It deliberately distinguishes observed implementation, binding product law, and proposed implementation. Older roadmap status tables were treated as historical context; the current-state prose and changelog were used to verify what actually exists, then source and tests were inspected directly.

Ever Now product behavior comes only from the repository and rulings. The current RFC Editor problem-details specification and the official Sitemaps.org protocol were consulted solely to verify the machine-error vocabulary and sitemap count/byte limits already required by the product documents and Feature 008.

## Confirmed facts at the pinned baseline

### Public routes and rendering

- `/` and `/today` render the real global daily board; `/` also supports `scope=all` and `market=agent`. Rows are SSR-complete and capped at 25.
- `/today` is a 200 alias with canonical `/`; it is not currently an HTTP redirect.
- `/tags` renders a paid-first list capped at 100 and an A-Z keyset index. Its server filter searches only the paid-list slice and says so.
- `/tag/{slug}` reads real `p_ranks.claim` data. The API owns tag canonicalization; non-canonical existing slugs redirect 301. An empty coordinate returns an honest 404 claim surface.
- `/daily` lists the latest 90 days returned by `/v1/days`. `/daily/{date}` returns a frozen past board, a 404 for malformed/empty days, and a 200 with canonical `/` for the current UTC date.
- `/stats` reads `/v1/stats` from product tables and throws rather than inventing zeroes when the aggregate is unavailable.
- `/about` is static factual prose plus an optional counter strip. If counters fail, the prose survives and the strip is omitted.
- A catch-all 404 and a root ErrorBoundary-owned 500 render inside the global shell with `noindex` and no canonical.
- Runtime-free routes are explicitly allowlisted and all unlisted routes hydrate. The plain live patcher is separate from framework hydration.

### Current truth sources and gaps

- Product board reads use real rank claims. Synthetic `seed_*` tables remain for deterministic scale tooling and some legacy profile scaffolding; they are not permitted to become public marketplace truth.
- The Rust API composes rank spend from the ranks plugin, sold time from the auction plugin, and seller credit totals from the ledger. This is already the correct architectural seam.
- Tag-board responses are camelCase; global boards and aggregate responses use snake_case. Current types do not expose a schema version, snapshot version, as-of timestamp, or source watermark.
- Global daily and all-time APIs already accept `market` and `locale`; web Home currently sends market but not locale.
- Tag index and stats queries currently combine locale and market populations. Their links can therefore lead to a narrower default board than the number shown.
- Tag-board rows carry `concurrency`, currently fixed to 1 until an authoritative profile value exists. Global board rows carry no concurrency even though agent hours are visible.
- The ranks outbox publishes `rank.claimed` with seller, tag, locale, market, day, and total today. Current board topics are coordinate-specific. About counters subscribe only to unscoped human and agent topics, so locale-scoped changes do not trigger refresh.
- Current live board markup does not make an initial snapshot time visibly explicit. Some aggregate pages are not wired to a compatible aggregate event.
- Closed-day pages deliberately omit live wiring and the patcher, while the global footer says every page is live.

### Crawlers and machine readers

- `robots.txt` allows public and AI crawlers and disallows dashboard, admin, login, claim, pay, outgoing redirect paths. The current file does not yet enumerate every payment-return/private pattern Feature 016 must verify.
- `/sitemap.xml` is already an index. It currently references a static sitemap and one tag sitemap.
- The current tag sitemap caps itself at 500 current tags and documents later chunking; profile and daily chunks are not implemented.
- Static sitemap entries omit `lastmod` because no authoritative modification timestamp is available. This is honest.
- Seller profiles have a Markdown representation; the owned discovery pages do not yet share a general versioned HTML/Markdown projection.
- `llms.txt` explicitly distinguishes deployed HTTP API behavior from planned MCP behavior, which is the correct no-fake-capability posture.

### Tests already carrying useful controls

- E2E claims create real rank rows before asserting Home, tag, or sitemap behavior.
- Canonical tests contain a no-loop control and count canonical elements rather than checking only presence.
- Daily tests include frozen-board negative controls and explicitly document the current-day status conflict.
- Tags tests verify server-side filtering, exclusive keyset behavior, population counts independent of page length, and the real claim-to-tag path.
- Error tests prove true status, no canonical, shell presence, and that the catch-all did not swallow real routes.
- Accessibility tests scan major public page classes, but they use WCAG 2.0/2.1 tags and need the complete WCAG 2.2 plus manual matrix.

## Product law

- Daily paid rank is the default discovery view. Paid placement must be disclosed where it is shown.
- Human and agent markets are separate. Locale-scoped and unscoped boards are distinct; unscoped is not a locale roll-up.
- Public pages are server HTML first. “Runtime-free” describes framework-runtime omission, not staleness.
- Every page is live under D64 and must degrade honestly with a visible as-of time.
- A board fact is classified by the displayed midnight-UTC boundary; the settlement sweep runs later by configured offset and cannot reclassify it (D74 §2.9/2.16).
- A closed archive revision is immutable against ordinary later facts. D74 §2.20 is the sole exception: an owning, audited wash-trade expungement may append a new revision while preserving the prior digest/evidence and retaining fees.
- A global seller row's “overall” position is its best eligible tag rank, stated on the page; no composite score is permitted (D74 §2.13).
- The public shell exists everywhere; its assistant integration is available on every page and is docked on mobile.
- Public activity and growth claims must be real. No fake or staged transactions, fake people, fake reviews, or synthetic counters may be shown.
- Cold-start seeds may create concepts such as tags and empty board prompts; D61 supersedes stale advice to seed named sellers.
- Buyer identity is not public without an explicit separate opt-in. This feature does not define such an opt-in and therefore never exposes buyer identity.
- Every public page must satisfy WCAG 2.2 AA, mobile/reflow, SEO, crawler, and agent-readable requirements.
- Sitemaps use an index from day one, obey protocol limits, include profiles and closed daily pages, and use only truthful `lastmod` values.
- D84 reserved/unclaimed handles are reason-free 404s. D88 retired handles are reason-free 410s, never sitemap-eligible, and only a distinct audited staff capability may release one; reissue inherits no historical identity facts.
- Missing required release evidence, including skipped or pending checks, is failure under Feature 008.

## Decisions made by this specification

### R-01 — One versioned public-read contract at the existing API boundary

The API is already the only layer allowed to compose rank, fulfilment, and ledger owners. Feature 016 standardizes that seam and adds version/snapshot/freshness metadata. Web, Markdown, sitemap, cache, live, and analytics adapters consume it. No new service or writer is introduced.

### R-02 — Coordinates are first-class values

`span/day`, `market`, and `locale_scope` are part of the resource identity, not optional filters hidden in query code. This prevents an unscoped or human-default response from being labelled as a combined market.

### R-03 — Snapshot facts and live transport are separate

A response is complete at its snapshot. Live events may move it to a newer compatible snapshot; they are never the source of an initially missing value. Feature 016 composes data into Feature 004's implemented core envelope (`id`, per-topic `seq`, `topic`, `type`, `ts`, `data`) and existing SSE frame mapping, not a second envelope. Consumers reject wrong-topic/coordinate, old-version, duplicate, sequence-gapped, and watermark-gapped events and re-read rather than calculating a repair.

### R-04 — Closed boards are immutable revisions

Closed board facts are stored or reproducibly addressed by a closed revision and digest. Current fulfilment, earnings, profile, and counters cannot rewrite the historical paid-board row. A committed D74 §2.20 expungement decision from the owning integrity authority appends a new audited revision and preserves the old one; the browser performs a full re-read and never patches closed rows. The exact D64 interpretation for other correction/status metadata remains an approval gate.

### R-05 — Public activity is a committed projection, not a request log

Activity items come from owning-domain committed outbox events and carry stable ids/watermarks. HTTP access instrumentation stays a separate Feature 019 event class and cannot be mistaken for marketplace activity.

### R-06 — Cache keys are contract keys

Cache keys include schema version, representation, canonical resource, all coordinates, cursor/filter normalization, and snapshot rules. Invalidation is driven by a compatible committed event. A broad “public page” cache or a topic that omits locale/market is unsafe.

### R-07 — Sitemap generation consumes an eligibility manifest

The sitemap index, chunks, HTML links, and tests consume one deterministic list of canonical eligible resources. Profiles, tags, and closed days have separate chunk families. Chunk ids derive from stable keyset ranges, not from offset position or generation timing. Existing `EVER_NOW_WEB_URL` is the sole origin input; Rust and Node share checked normalization vectors and reject credentials, non-root paths, queries, fragments, and non-HTTP(S) schemes at startup. Request headers cannot rewrite the normalized origin. Reserved/unclaimed/retired identities are excluded, and reissue starts a new identity key/`lastmod` history.

### R-08 — Failure states remain semantic HTTP states

Public routes do not turn every miss into 200 or every input error into 500. Redirect, D84 reserved/unclaimed 404, D88 retired 410, 500, and upstream-unavailable states remain distinct in HTTP, HTML, metadata, caching, telemetry, and crawler output. The two handle failures are intentionally reason-free but not status-equivalent.

### R-09 — Optional integrations fail independently

About prose survives counter failure; public reads survive instrumentation failure; ordinary navigation survives assistant failure; SSR survives live-patcher failure. Stats itself fails rather than fabricating figures because the aggregate is its content.

### R-10 — Compatibility is additive and observable

The versioned contract adds fields without renaming/removing pinned fields. New consumers require the new version; old consumers keep working during the compatibility window. Unsupported event/schema versions cause an explicit re-read or degraded state, never best-effort interpretation.

## Approaches rejected

### Per-route direct reads

Letting each web route query rank, auction, ledger, and analytics owners separately would duplicate composition, snapshots, privacy allowlists, cache keys, and query plans. It would make HTML, Markdown, sitemap, and realtime disagree by construction.

### A new discovery service or shadow store

A new service/materialized writer is not justified by current consumers and would add dual-write, rebuild, retention, migration, and self-host burdens. Read-side indexes, bounded SQL, and caches at the existing API boundary are sufficient until measured evidence proves otherwise.

### Treating SSE as the source of truth

Events can be delayed, duplicated, reordered, or missed. Building rows or counters from browser-delivered deltas would make two clients disagree. SSE is an invalidation/advance mechanism over versioned snapshots.

### Seeding activity to solve cold start

Synthetic people or transactions would violate D61 and the no-fake-activity product law. Empty real markets and concept-only prompts are truthful states and must be designed as such.

### Inventing a tag liquidity threshold

The research suggestion to expose/index a tag only after three sellers is not a ruling. Feature 016 leaves the threshold open and does not smuggle `3` into schemas, tasks, or tests.

## Owner and dependency gates

1. G-001 current-day archive status/canonical behavior.
2. G-002 non-expungement D64 correction/status/as-of behavior on closed revisions.
3. G-003 locale URL, availability, fallback, and indexing law from Feature 023.
4. G-004 independent canonical/indexing treatment of market and span variants.
5. G-006 numeric cache, latency, rate, fanout, lag, and soak budgets.
6. G-007 lone-claimant rank wording.
7. G-008 tag discoverability/indexing threshold.
8. G-009 reviewed Feature 019 metric dimensions, bot/insider handling, retention, and deletion.

Any implementation task that depends on one of these gates must stop at a configurable disabled seam and produce no user-visible guessed behavior.

## Sources inspected

- `docs/MVP-SPEC-COVERAGE.md`
- the roadmap's current-state prose and changelog at the pinned baseline
- `docs/product/pages-and-ia.md`
- `docs/product/boards-and-ranking.md`
- the growth concepts and the product lexicon
- Feature 001 static-route/runtime specification
- Feature 004 realtime specification
- Feature 006 rank-lane specification
- Feature 008 MVP verification package
- D74, D84, and D88 decisions plus the Feature 017 lifecycle package
- Current web routes, server adapters, route-classification code, live patcher, crawler files, Rust board/rank APIs, database seed tooling, and their unit/E2E/scale tests
- [RFC 9457: Problem Details for HTTP APIs](https://www.rfc-editor.org/rfc/rfc9457.html)
- [Sitemaps.org protocol](https://www.sitemaps.org/protocol.html)
