# Implementation Plan: Public Marketplace Discovery

**Specification**: `specs/016-public-marketplace-discovery/spec.md`

**Approach**: Additive versioned composition at the existing Rust API boundary

## Outcome

Deliver one truthful public marketplace across HTML, Markdown, JSON, realtime, cache, counters, analytics, and crawler surfaces. Existing routes remain; current public fields remain compatible; new metadata and dimensions are additive. The implementation does not add a service, writer, shadow market, or duplicate mutation lifecycle.

## Confirmed technical context

- Rust/Axum API with SQLx/Postgres owns `/v1/boards/*`, `/v1/tags`, `/v1/days`, `/v1/stats`, and rank claim composition.
- SolidStart/SolidJS web routes SSR through server adapters; selected pages omit the framework runtime through `apps/web/src/routes-runtime.ts`.
- Rank claims live in `p_ranks.claim`; auction/slot facts and ledger credits are composed in `crates/api/src/board.rs` and `crates/api/src/boards.rs`.
- Feature 004 outbox/SSE is the only live-publication path. The plain patcher lives under `apps/web/src/live/` and is served as `/live.js`.
- Deterministic seed and measurement tooling already exists under `crates/db/src/seed.rs`, `crates/db/tests/scale.rs`, and `tools/measure.mjs`.
- The current sitemap is an index with static and one unchunked tag child. Profile and daily chunks remain open.

## Constitution and architecture checks

| Check | Plan response |
|---|---|
| One writer per domain | Keep rank, auction/fulfilment, ledger, legal, and analytics writers with their owners |
| No sibling-plugin edges | Compose only in `crates/api`; plugins do not query each other |
| Money integrity | Read integer minor units plus currency; no public client arithmetic |
| Real data only | Public reads query owning tables; `seed_*` remains a harness-only corpus |
| Realtime truth | Publish owning commit via outbox; SSE invalidates/advances snapshots |
| Privacy | Public serializer is allowlist-only and contains no buyer field |
| Self-host | Postgres, in-process API/web, owned cache/realtime abstractions; no proprietary dependency |
| Additive/no removal | Retain current routes, fields, seed tools, and compatibility version |
| Approval gates | Disabled/configurable seams; no guessed locale, analytics, threshold, or numeric SLO; D88's 410 is ruled and mandatory |

## Proposed component placement

```text
crates/api/src/
  config.rs                    startup-only Feature 016 gates and trusted public origin
  discovery.rs                 versioned envelope, coordinates, privacy allowlist
  board.rs                     tag-board compatibility adapter to discovery contract
  boards.rs                    Home/day/tag/stats compatibility adapters
  sitemap.rs                   deterministic eligibility/chunk stream, if API-owned after measurement

crates/plugins/ranks/src/
  lib.rs                       bounded coordinate-correct rank/tag/day reads only

crates/realtime/src/
  public.rs                    allowlisted projection of exact core Event envelope fields

apps/web/src/server/
  discovery.ts                strict server-only public contract client
  boards.ts / board.ts        compatibility wrappers migrated onto discovery client
  tags.ts / stats.ts          compatibility wrappers migrated onto discovery client

apps/web/src/routes/
  index.tsx, today.tsx, tags.tsx, tag/[slug].tsx
  tag/[slug]/today.tsx
  daily/index.tsx, daily/[date].tsx, stats.tsx, about.tsx
  sitemap.xml.ts and deterministic chunk route files
  [...notfound].tsx

apps/web/src/
  app.tsx                     global shell/error integration
  routes-runtime.ts           explicit runtime classification
  live.ts                     existing Feature 004 SSE consumer, extended for compatible re-read/degradation
  discovery-format.ts        pure display/URI helpers

apps/web/public/
  robots.txt                  crawler policy

apps/web/
  public-origin.mjs              Node half of one `EVER_NOW_WEB_URL` origin contract; cross-language golden vectors
  discovery-representation.mjs  discovery Markdown negotiation imported by the existing production wrapper
  serve.mjs                     one additive call site; preserve Feature 018 profile negotiation

packages/contract/
  public-origin-vectors.json    shared Rust/Node accept, reject, normalization, and digest vectors

tools/
  check-public-discovery.mjs  aggregate functional/privacy/parity checks
  measure.mjs                 extended real-market query/browser/fanout matrix
```

These are implementation targets, not changes made by this specification package.

## Contract-first design

### API contract

`contracts/openapi.yaml` describes the existing public endpoints with additive `contract_version`, `snapshot_version`, `as_of`, `source_watermark`, coordinates, and stable problems. It also describes the one new read FR-041a proposes, `GET /v1/boards/cards/{handle}`, whose body is `RowCard`; the matching web route `/api/row-details/{handle}` is the `row_details_card` entry in the route manifest. `contracts/public-discovery.schema.json` is the executable response schema. `contracts/discovery-event.schema.json` composes Feature 016 payload data into Feature 004's exact core envelope (`id`, per-topic `seq`, `topic`, `type`, `ts`, `data`) rather than defining a second realtime truth. The OpenAPI document references the same schema definitions to prevent prose/wire drift.

Compatibility rules:

1. Retain pinned endpoint paths and legacy fields during the compatibility window.
2. Add version and metadata fields; do not reinterpret a legacy field.
3. Require the new version for new coordinate-sensitive consumers.
4. Return a stable RFC 9457-style problem for unsupported versions/coordinates once the common problem contract is available; until then map to the existing error adapter without exposing internals.

### Page route manifest

`contracts/page-route-manifest.schema.json` makes route method, status, canonical, robots, cache, representation, runtime, and approval-gate state executable. Implementation generates or validates a manifest fixture against the actual router. This prevents a prose-only route matrix from drifting.

### Crawler manifest

`contracts/crawler-manifest.schema.json` describes deterministic sitemap families and entries. It makes protocol counts, byte counts, lastmod provenance, eligibility, and chunk keyset boundaries testable without parsing implementation internals.

## Read and render pipeline

1. Normalize and validate path/query values once at the API edge.
2. Construct `DiscoveryCoordinate`; disabled locale paths stop before querying.
3. Open one consistent read snapshot or mark independently sampled enrichment in projection metadata.
4. Query Feature 006 rank facts using bounded coordinate-correct plans.
5. Compose fulfilment/listing and ledger facts in the API composition root.
6. Apply the public allowlist, attach projection/version/watermark, and serialize.
7. Web server adapters validate the response version/shape and render complete SSR HTML or Markdown from the same object.
8. Public cache keys include every contract identity dimension; compare-and-set prevents stale overwrite.
9. After owning commits, Feature 004 transports a compatible watermark event; clients re-read on gaps or incompatibility.
10. Feature 019 instrumentation records the response/interaction outcome independently and cannot change the response.

## Route, liveness, and closure strategy

- Preserve existing route status/canonical behavior until the corresponding approval gate closes.
- D84 reserved/unclaimed handles remain indistinguishable 404s. D88 retired handles are mandatory reason-free 410s with no canonical, `noindex`, `no-store`, and sitemap eviction; Feature 016 consumes lifecycle truth and never releases a handle.
- Current boards and counters show visible as-of/current/degraded state in SSR and after reconnect.
- Closed-day rows point to a revisioned closed snapshot digest/version. They never re-enrich from current seller data; only an imported, committed D74 §2.20 expungement decision may produce a new audited revision, with the prior revision preserved.
- The proposed separation permits other live correction/status/as-of metadata without mutating archive facts, but that seam remains disabled until G-002.
- All-time, locale, stats, and About consumers receive aggregate/coordinate-appropriate invalidation. If no compatible topic exists, they use bounded revalidation and an honest as-of label; numeric staleness remains G-006.

## Crawler and representation strategy

- Keep `/sitemap.xml` as an index.
- Produce separate `static`, `tags`, `profiles`, and `daily` families, deterministic keyset chunks below both protocol limits.
- Generate eligibility from canonical public truth, not route discovery, analytics popularity, or cached HTML.
- Use existing `EVER_NOW_WEB_URL` as the sole public-origin input. Rust and Node apply the same checked golden vectors, accept only an absolute HTTP(S) origin with no credentials, non-root path, query, or fragment, and bind the same normalized configuration digest into release evidence. Build every absolute URL from that value; never trust request forwarding headers or stored external URLs as origin authority.
- Exclude D84 reserved/unclaimed and D88 retired handles. A later reissue is a new eligible identity and inherits no prior stable key or `lastmod`.
- Omit unknown `lastmod`; never use build/generation time as content time.
- Generate HTML and Markdown from the same `PublicDiscoverySnapshot`; validate parity over normalized semantic facts.
- Keep transactional/private routes out of sitemaps, robots-allowed destinations, and public cache.

## Data and migration strategy

1. Add read indexes only after real large-corpus plan evidence identifies them.
2. Add contract/version metadata without removing existing response fields.
3. Add revisioned closed snapshot metadata as a rebuildable projection; compute and compare digests before serving it, preserve prior revisions, and admit only the imported D74 §2.20 expungement authority as a revision trigger.
4. Add sitemap eligibility/chunk generation as a rebuildable read projection.
5. Do not migrate or copy `seed_*` data into product tables.
6. Do not backfill public activity from ambiguous logs. Backfill only from uniquely mapped committed domain evidence and identify it as backfilled under Feature 019 rules.

## Verification strategy

### Contract and negative fixtures

- Strict AJV draft 2020-12 compilation with formats enabled.
- Redocly OpenAPI 3.1 lint with zero warnings.
- Positive fixtures for board, event, route manifest, and crawler manifest.
- Negative fixtures for buyer identity, coordinate contradiction, mutable closed facts, unknown fields, invalid currency/date/timestamp, oversized chunk, missing lastmod provenance, and wrong canonical/status combinations.

### Unit and property tests

- Coordinate normalization and cache-key injectivity.
- Deterministic tie breaks and keyset cursor exclusivity.
- HTML/Markdown/money/time formatting parity.
- Public field allowlist and buyer-field absence.
- Event continuity, duplicate, gap, stale watermark, wrong coordinate/version.
- Sitemap stable-key partitioning with boundary counts and bytes.

### Real-Postgres integration

- Seed real rank/listing/slot/ledger/outbox entities alongside synthetic corpus tables.
- Prove public reads ignore synthetic tables.
- Exercise the full coordinate matrix and cross-coordinate leakage controls.
- Verify closed snapshots across later rank, fulfilment, ledger, profile, cache, and restart changes.
- Capture `EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)` for every FR-080 query.

### Browser, HTTP, and accessibility

- Raw-response status/canonical/SSR/as-of checks for every route state.
- JavaScript-off runtime-free and action-link tests.
- JavaScript-on SSE/reconnect/degradation/focus/order behavior.
- Axe WCAG 2.2 tags plus manual keyboard, 320px/400% reflow, reduced-motion, screen-reader announcement, and touch-target checks.
- Desktop/mobile performance runs using Feature 008's raw-run and median evidence rules.

### Scale, fault, restart, and soak

- Exact Feature 008 deterministic corpus plus real-domain rows for the owned query shapes.
- Cold/warm cache, stampede, stale-overwrite, and cross-coordinate isolation.
- SSE duplicate/reorder/gap, hub restart, API restart, DB failover/recovery, cache loss, and rolling restart.
- Sitemap chunk rollover at `limit-1`, `limit`, `limit+1`, multiple chunks, and byte-limit boundaries.
- Sustained mixed Home/tag/profile/daily/stats/crawler traffic with configured fanout. Numeric pass values are approval-gated and missing values fail release.

## Phased implementation

### Phase 0 — Close or isolate gates

- Record G-001/G-002/G-003/G-004/G-006/G-007/G-008/G-009 in the release configuration and route manifest, and record D84/D88 as closed mandatory lifecycle law rather than a gate.
- Keep locale, analytics-dependent activity, and unresolved canonical variants disabled; treat D88 reserved/retired behavior as closed product law, not a feature flag.
- Confirm Feature 012 action disclosures and Feature 019 metric contracts before enabling dependent UI.

### Phase 1 — Contract and red controls

- Implement shared Rust/TypeScript contract types and strict validators.
- Add known-bad fixtures and prove they fail before production code changes.
- Add route-manifest and public-field allowlist tests.

### Phase 2 — Coordinate-correct composed reads

- Extend board/tag/day/stats queries with explicit coordinate and projection metadata.
- Preserve pinned response fields through compatibility adapters.
- Add necessary indexes only from recorded query-plan evidence.

### Phase 3 — SSR pages and action integrations

- Migrate Home, tags, tag boards, daily, stats, and About to the shared server adapter.
- Add visible freshness/degradation and board details.
- Integrate claim/mint/purchase links into owning mutation routes without duplicating mutations.

### Phase 4 — Live/cache/counter integration

- Add coordinate/version-aware event consumption and cache invalidation.
- Close the aggregate/topic gaps; keep unsupported counters absent.
- Add Feature 019 instrumentation through non-blocking, deduplicated adapters.

### Phase 5 — Shell, errors, Markdown, and crawlers

- Complete global shell and Feature 021 integration seam.
- Verify reserved/unclaimed 404, retired 410, reissue isolation, and 500 states with exact status/header/canonical/crawler controls.
- Add shared Markdown representations and crawler-manifest-driven sitemap chunks.

### Phase 6 — Scale, rollout, and rollback evidence

- Run the deterministic large corpus, plan, browser, cache, fanout, fault, restart, and soak suites.
- Run additive compatibility and self-host checks.
- Rehearse rollback order and bind evidence to exact source/contract/corpus fingerprints.

## Delivery dependencies

| Dependency | Needed for | Blocking condition |
|---|---|---|
| Feature 006 | Canonical tags, rank truth, coordinate queries, claim handoff | Contract mismatch or synthetic public read |
| Feature 007 | Session/principal and private action posture | Public projection varies by credential or action admission bypasses exact principal/raw-header/Origin/Content-Type/private-no-store rules |
| Feature 004 | D64 publication/reconnect | No compatible coordinate/version event |
| Feature 008 | Corpus and release evidence | Feature evidence does not validate against its canonical schema or is wrong-SHA/digest/stale/skipped/pending |
| Feature 017 | D84/D88 handle lifecycle read truth | No committed reserved/unclaimed/retired/reissued read port; never infer or duplicate it |
| Feature 018 | Root-profile status/cache and sitemap-eligibility feed | Profile route or feed is not exact-D88; Feature 016 verifies and composes it but does not create a second route owner |
| Feature 011 plus Features 003/006/010/012 | Claim/mint/purchase handoff | Exact reviewed registry entry/manifest/surface/side-effect/owning-port or ActionRun/provider/application/ledger/consent composition is absent; keep UI unmounted and never dispatch locally |
| Feature 015 | Fulfilment/reputation facts | Unversioned or mutable historical enrichment |
| Feature 019 | Counters/activity/instrumentation | Exact reviewed metric/action/schema digest unavailable or incompatible; no local fallback |
| Feature 021 | Assistant shell | Must fail independently and preserve runtime-free behavior |
| Feature 023 | Locale public launch | No enabled-locale URL/canonical/fallback ruling |

## Rollout and rollback

- Roll out contract producers before consumers, retain the pinned response version, and compare new projections against direct reads in observe-only mode.
- Enable one public surface/coordinate at a time behind additive configuration; do not enable unresolved gates.
- Roll back by first stopping new contract/event production, then disabling new consumers/caches and returning traffic to the retained version.
- Preserve all domain data, closed snapshot evidence, migration history, and seed tooling. Cache/sitemap projections may be discarded and rebuilt through their supported mechanisms, never ad hoc deletion.
- A rollback is successful only when status/canonical behavior, public privacy, SSR truth, and pinned consumer compatibility are re-verified.
